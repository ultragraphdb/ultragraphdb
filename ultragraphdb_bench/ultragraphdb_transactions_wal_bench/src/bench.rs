// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The sets of a run and their logs: how they are built, one turn of
//! them, an append, and the trims.

#![expect(
    clippy::disallowed_methods,
    reason = "a benchmark reads the wall clock: it measures the log, not a simulation"
)]

use crate::die::{OrDie, die};
use crate::opts::{Opts, Trim};
use crate::sample::{Latencies, Pending};
use longshore_common::io::extents::{Extent, Extents};
use longshore_common::io::{Completions, Io, Limits};
use longshore_file::Span;
use longshore_file::check::Spy;
use std::time::Instant;
use ultragraphdb_transactions_wal::{Event, Format, Log, Logs, Plain, RefusedError, WalConfig};

/// Where the generator of the entries' bodies starts.
const SEED: u64 = 0x9e37_79b9_7f4a_7c15;

/// A log of the run.
pub(crate) struct Lane {
    pub(crate) set: usize,
    pub(crate) log: Log,
    pub(crate) pending: Pending,
    /// Whether a trim of it is under way: asked for, `Trimmed` not taken.
    trimming: bool,
}

/// What a window of the run counted.
#[derive(Clone, Copy, Default)]
pub(crate) struct Counts {
    pub(crate) appended: u64,
    pub(crate) trims: u64,
    /// Appends refused, by why: the log full, its window full, the set's
    /// writes in flight at their bound.
    pub(crate) full: u64,
    pub(crate) window: u64,
    pub(crate) busy: u64,
}

pub(crate) struct Bench<IO: Io> {
    /// The backend, behind a count of what it is given: the table blocks a
    /// barrier writes are what is neither an entry nor a sync.
    pub(crate) io: Spy<IO>,
    pub(crate) sets: Vec<Logs<Plain>>,
    pub(crate) x: Extents,
    out: Completions,
    /// The logs, set by set and in each by slot.
    pub(crate) logs: Vec<Lane>,
    per_set: usize,
    pub(crate) free: Vec<Extent>,
    pub(crate) latencies: Latencies,
    pub(crate) counts: Counts,
    /// Entries started so far: each carries its number.
    stamp: u64,
    /// An entry's size, and the whole blocks it takes.
    size: u32,
    len: u32,
    /// Entries above which a log is trimmed ahead; none with `--trim full`.
    ahead: Option<u64>,
    /// The buffers entries are appended from: with all of them free, no
    /// entry's write is in flight.
    pub(crate) extents: usize,
    /// Entries appended and not yet reported flushed, over every log.
    pub(crate) unflushed: u64,
}

impl<IO: Io> Bench<IO> {
    /// Give every completion to its set, poll if `poll`, and take the
    /// events. A set that is not polled starts no barrier; what waited
    /// for room at the backend goes with the completions all the same.
    pub(crate) fn turn(&mut self, poll: bool, mut on: impl FnMut(&mut Self, usize, Event)) {
        self.io.tick(false, &mut self.out).or_die("tick");
        while let Some(c) = self.out.pop() {
            let taken = self
                .sets
                .iter_mut()
                .any(|s| s.on_completion(&mut self.io, &mut self.x, c));
            if !taken {
                die("a completion that is no set's");
            }
        }
        for n in 0..self.sets.len() {
            if poll {
                self.sets[n].poll(&mut self.io, &mut self.x);
            }
            while let Some(event) = self.sets[n].next_event() {
                on(self, n, event);
            }
        }
    }

    /// Turn until `done` says so.
    pub(crate) fn until(&mut self, mut done: impl FnMut(&Event) -> bool) {
        let mut left = self.sets.len();
        while left > 0 {
            self.turn(true, |_, _, event| {
                if matches!(event, Event::Failed(_) | Event::Poisoned(_)) {
                    die(format_args!("{event:?}"));
                }
                left -= usize::from(done(&event));
            });
        }
    }

    /// Append to log `l` if an extent is free and the log takes it.
    pub(crate) fn append(&mut self, l: usize) -> bool {
        let Some(extent) = self.free.pop() else {
            return false;
        };
        // The entry's clock starts here: before its header is started and
        // the entry sealed.
        let at = Instant::now();
        self.stamp += 1;
        let stamp = self.stamp.to_le_bytes();
        let mut user = [0u8; 16];
        user[..8].copy_from_slice(&stamp);
        user[8..].copy_from_slice(&(l as u64).to_le_bytes());
        let entry = self.io.buf(extent.buf());
        Plain::start(entry, self.size, 0, user);
        // The body the extent was filled with, made this entry's alone.
        let body = &mut entry[Plain::HEADER..self.size as usize];
        if let Some(first) = body.get_mut(..8) {
            first.copy_from_slice(&stamp);
        }
        let spans = [Span::Extent {
            extent,
            at: 0,
            len: self.len,
        }];
        let lane = &mut self.logs[l];
        let s = &mut self.sets[lane.set];
        match s.append(&mut self.io, &mut self.x, lane.log, &spans) {
            Ok(op) => {
                lane.pending.appended(op, at);
                self.counts.appended += 1;
                self.unflushed += 1;
                // The write holds the extent until it completes; then it
                // is free to take again.
                let _: bool = self.x.release(extent).or_die("release");
                self.trim_ahead(l);
                true
            }
            Err(refused) => {
                self.free.push(extent);
                self.refused(l, refused);
                false
            }
        }
    }

    /// An append to log `l` was refused: counted, and a full log trimmed.
    fn refused(&mut self, l: usize, why: RefusedError) {
        if why == RefusedError::full() {
            self.counts.full += 1;
            self.trim(l);
        } else if why == RefusedError::window() {
            self.counts.window += 1;
        } else if why == RefusedError::busy() {
            self.counts.busy += 1;
        } else {
            die(format_args!("an append was refused: {why:?}"));
        }
    }

    /// Trim log `l` through what it has flushed, unless a trim of it is
    /// under way or it has flushed nothing of what it holds.
    fn trim(&mut self, l: usize) {
        let lane = &mut self.logs[l];
        if lane.trimming {
            return;
        }
        let s = &mut self.sets[lane.set];
        let flushed = s.flushed(lane.log).or_die("flushed");
        if flushed < s.beginning(lane.log).or_die("beginning") {
            return;
        }
        if s.trim(&mut self.io, &mut self.x, lane.log, flushed).is_ok() {
            lane.trimming = true;
            self.counts.trims += 1;
        }
    }

    /// With `--trim ahead`: trim log `l` if it holds more than half of
    /// what its quota has room for and no trim of it is under way.
    fn trim_ahead(&mut self, l: usize) {
        let Some(most) = self.ahead else {
            return;
        };
        let lane = &self.logs[l];
        if !lane.trimming && held(&self.sets[lane.set], lane.log) > most {
            self.trim(l);
        }
    }

    /// An event of set `s` in a window of appends: a flush is a sample for
    /// each entry it covers, and both it and a trim's end may let the log
    /// be trimmed ahead.
    pub(crate) fn on_event(&mut self, s: usize, event: Event) {
        if matches!(event, Event::Poisoned(_) | Event::Failed(_)) {
            die(format_args!("{event:?}"));
        }
        if let Event::Flushed { log, op } = event {
            let now = Instant::now();
            let l = s * self.per_set + log.slot() as usize;
            self.unflushed -= self.logs[l].pending.flushed(op, now, &mut self.latencies);
            self.trim_ahead(l);
        }
        if let Event::Trimmed { log } = event {
            let l = s * self.per_set + log.slot() as usize;
            self.logs[l].trimming = false;
            self.trim_ahead(l);
        }
    }

    /// Barriers started by every set.
    pub(crate) fn barriers(&self) -> u64 {
        self.sets.iter().map(|s| s.usage().barriers()).sum()
    }

    /// Entries every log holds, from its beginning to its last.
    pub(crate) fn held(&self) -> u64 {
        let of = |lane: &Lane| held(&self.sets[lane.set], lane.log);
        self.logs.iter().map(of).sum()
    }

    /// The measured window starts: samples and counts from here.
    pub(crate) fn restart(&mut self) {
        self.latencies.clear();
        self.counts = Counts::default();
        for lane in &mut self.logs {
            lane.pending.restart();
        }
    }
}

/// Entries `log` holds, from its beginning to its last.
fn held(set: &Logs<Plain>, log: Log) -> u64 {
    set.last(log).or_die("last") + 1 - set.beginning(log).or_die("beginning")
}

/// Every free extent's entry filled from a generator stepped a word at a
/// time, so that no two bodies are alike and none compresses; the blocks'
/// rest after the entry is zeros.
fn fill<IO: Io>(b: &mut Bench<IO>) {
    let mut word = SEED;
    for extent in &b.free {
        let (entry, rest) = b.io.buf(extent.buf())[..b.len as usize].split_at_mut(b.size as usize);
        for bytes in entry.chunks_mut(8) {
            word ^= word << 13;
            word ^= word >> 7;
            word ^= word << 17;
            bytes.copy_from_slice(&word.to_le_bytes()[..bytes.len()]);
        }
        rest.fill(0);
    }
}

/// Every log of class 0 added to every set, in the order of their slots.
fn add_logs<IO: Io>(b: &mut Bench<IO>, o: &Opts) {
    for s in 0..b.sets.len() {
        for i in 0..o.per_set() {
            let identity = (s as u64) << 32 | u64::from(i) | 1 << 62;
            let log = b.sets[s]
                .add(&mut b.io, &mut b.x, 0, identity)
                .or_die("add");
            if log.slot() != i {
                die("a log added out of its slot's turn");
            }
            let last = b.sets[s].last(log).or_die("last");
            b.logs.push(Lane {
                set: s,
                log,
                pending: Pending::new(o.window, last),
                trimming: false,
            });
        }
    }
    let mut added = 0;
    while added < b.logs.len() {
        b.turn(true, |_, _, e| {
            added += usize::from(matches!(e, Event::Added { .. }));
        });
    }
}

/// The sets made, their pools created, every log added and every entry's
/// body written.
pub(crate) fn build<IO: Io>(
    io: IO,
    o: &Opts,
    plan: (Limits, Vec<WalConfig>),
) -> (Bench<IO>, Vec<String>) {
    let (limits, configs) = plan;
    let mut x = Extents::new(limits.aligned(0), limits.aligned_buffers());
    let sets: Vec<Logs<Plain>> = configs
        .iter()
        .map(|c| Logs::new(*c, &limits, &mut x).or_die("the set"))
        .collect();
    let mut b = Bench {
        io: Spy::new(io, 1),
        sets,
        x,
        out: Completions::new(256),
        logs: Vec::new(),
        per_set: o.per_set() as usize,
        free: Vec::new(),
        latencies: Latencies::new(),
        counts: Counts::default(),
        stamp: 0,
        size: o.entry,
        len: o.entry_bytes(),
        ahead: (o.trim == Trim::Ahead).then_some(o.room() / 2),
        extents: 0,
        unflushed: 0,
    };
    let paths: Vec<String> = (0..o.sets())
        .map(|s| format!("{}/wal_bench-{}-{s}.pool", o.dir, std::process::id()))
        .collect();
    for (s, path) in paths.iter().enumerate() {
        b.sets[s].create(&mut b.io, &mut b.x, path).or_die("create");
    }
    b.until(|e| *e == Event::Ready);
    add_logs(&mut b, o);
    // The extents left after the sets took theirs carry the entries.
    while let Some(extent) = b.x.take() {
        b.free.push(extent);
    }
    b.extents = b.free.len();
    fill(&mut b);
    (b, paths)
}
