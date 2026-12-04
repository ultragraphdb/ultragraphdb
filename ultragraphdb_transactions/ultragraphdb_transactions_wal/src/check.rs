// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The contract suite of `Logs`, shipped in the library so that every
//! backend runs the same checks: the simulator and the portable backend
//! from this crate's tests, the ring from `longshore-bench`'s `wal_uring`
//! on a real kernel.
//!
//! [`run_all`] checks what needs no fault: a pool created, logs added,
//! entries appended in one span and in two, flushed, read back, truncated,
//! trimmed and reset, a record set, a log removed, the pool closed and
//! opened again with everything in place, the refusals, and two sets on
//! one backend. Crashes and faults of the disk need the simulator: the
//! unit tests and the model test check them.
//!
//! # Panics
//!
//! This module is test code shipped in the library, and the only part of
//! the crate that panics: a check that fails unwinds through
//! `longshore_file::check::fail`, as a failed assertion does. Nothing in
//! [`Logs`] or the rest of the crate calls into it.

use crate::{Event, Format, Log, LogClass, Logs, Plain, PlainBody, Policy, Refused};
use crate::{WalConfig, WalSizes};
use longshore_common::io::extents::{Extent, Extents};
use longshore_common::io::{Completions, Io, Limits};
use longshore_file::check::{fail, must, some, Spy};
use longshore_file::Span;

/// Bytes of a block in the checks.
pub const BLOCK: u32 = 4096;
/// Bytes of a block-aligned buffer in the checks.
pub const EXTENT: u32 = 16 * BLOCK;
const TURNS: u32 = 200_000;

/// The backend's limits before a set's plan.
pub fn limits() -> Limits {
    Limits::BASE
        .with_buffers(1)
        .with_buffer_size(EXTENT)
        .with_small_buffer_size(1024)
        .with_aligned_buffers(8)
        .with_aligned_buffer_size(EXTENT)
        .with_block_size(BLOCK)
}

/// Two logs of entries up to two blocks, four chunks each, in a pool of
/// eight chunks of eight blocks; tokens from `base`.
pub fn sizes(base: u64) -> WalSizes {
    let class = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK)).with_chunks(4);
    WalSizes::new(8 * u64::from(BLOCK), 8)
        .with_class(class)
        .with_token_base(base)
}

/// One or two sets on a backend, with the caller's loop around them.
pub struct Rig<IO: Io> {
    io: Spy<IO>,
    sets: Vec<Logs<Plain>>,
    x: Extents,
    out: Completions,
}

impl<IO: Io> Rig<IO> {
    /// `sets` sets (one or two) on a backend `make` builds for their plan.
    pub fn new(make: &mut impl FnMut(Limits) -> IO, sets: u32) -> Rig<IO> {
        let mut limits = limits();
        let mut configs = Vec::new();
        let mut base = 0;
        for _ in 0..sets {
            let (next, config): (Limits, WalConfig) =
                must(WalConfig::plan(limits, sizes(base)), "the plan");
            base = config.token_base() + config.tokens();
            limits = next;
            configs.push(config);
        }
        let io = Spy::new(make(limits), 4096);
        let mut x = Extents::new(limits.aligned(0), limits.aligned_buffers());
        let built = configs
            .into_iter()
            .map(|config| must(Logs::new(config, &limits, &mut x), "the set"))
            .collect();
        Rig {
            io,
            sets: built,
            x,
            out: Completions::new(64),
        }
    }

    /// Call set `n` with the backend and the buffers.
    pub fn call<V>(
        &mut self,
        n: usize,
        f: impl FnOnce(&mut Logs<Plain>, &mut Spy<IO>, &mut Extents) -> V,
    ) -> V {
        f(&mut self.sets[n], &mut self.io, &mut self.x)
    }

    /// Turn until nothing is in flight and nothing is left to report; the
    /// events of each set, in order, with the set's number.
    pub fn settle(&mut self) -> Vec<(usize, Event)> {
        let mut events = Vec::new();
        for _ in 0..TURNS {
            let wait = self.io.outstanding() > 0;
            must(self.io.tick(wait, &mut self.out), "tick");
            while let Some(c) = self.out.pop() {
                let taken = self
                    .sets
                    .iter_mut()
                    .any(|set| set.on_completion(&mut self.io, &mut self.x, c));
                if !taken {
                    fail(format_args!("a completion that is no set's"));
                }
            }
            let before = events.len();
            for (n, set) in self.sets.iter_mut().enumerate() {
                set.poll(&mut self.io, &mut self.x);
                while let Some(event) = set.next_event() {
                    events.push((n, event));
                }
            }
            if self.io.outstanding() == 0 && events.len() == before {
                return events;
            }
        }
        fail(format_args!("the sets did not come to rest"))
    }

    /// Settle, and give the events of set `n` alone.
    pub fn events(&mut self, n: usize) -> Vec<Event> {
        let all = self.settle();
        all.into_iter().filter(|e| e.0 == n).map(|e| e.1).collect()
    }

    /// An extent with an entry of `size` bytes, its body `fill`, unsealed.
    fn entry(&mut self, size: u32, fill: u8) -> Extent {
        let extent = some(self.x.take(), "an extent for an entry");
        let len = (size.div_ceil(BLOCK) * BLOCK) as usize;
        let bytes = &mut self.io.buf(extent.buf())[..len];
        bytes.fill(0);
        bytes[64..size as usize].fill(fill);
        bytes[40..44].copy_from_slice(&size.to_le_bytes());
        extent
    }

    /// Append an entry of `size` bytes filled with `fill` to `log` of set
    /// `n`, in as many spans as it has blocks; what the set answers.
    pub fn append(&mut self, n: usize, log: Log, size: u32, fill: u8) -> Result<u64, Refused> {
        let extent = self.entry(size, fill);
        let blocks = size.div_ceil(BLOCK);
        let spans: Vec<Span> = (0..blocks)
            .map(|b| Span::Extent {
                extent,
                at: b * BLOCK,
                len: BLOCK,
            })
            .collect();
        let taken = self.sets[n].append(&mut self.io, &mut self.x, log, &spans);
        let _: bool = must(self.x.release(extent), "release");
        taken
    }

    /// Read op `op` of `log` of set `n`: its size and the first byte of
    /// its body, verified by the set.
    pub fn read(&mut self, n: usize, log: Log, op: u64) -> (u32, u8) {
        let extent = some(self.x.take(), "an extent to read into");
        let into = (extent, 0, 2 * BLOCK);
        must(
            self.sets[n].read(&mut self.io, &mut self.x, log, op, into),
            "read",
        );
        let events = self.events(n);
        let size = events.iter().find_map(|e| match *e {
            Event::Read {
                op: o,
                result: Ok(size),
                ..
            } if o == op => Some(size),
            Event::Read { .. }
            | Event::Ready
            | Event::Failed(_)
            | Event::Closed
            | Event::Poisoned(_)
            | Event::Added { .. }
            | Event::Removed { .. }
            | Event::Landed { .. }
            | Event::Flushed { .. }
            | Event::Truncated { .. }
            | Event::Trimmed { .. }
            | Event::Reset { .. }
            | Event::RecordSet { .. }
            | Event::Dropped { .. }
            | Event::Repaired { .. }
            | Event::Opened { .. }
            | Event::Unreadable { .. } => None,
        });
        let size = some(size, "the entry read and verified");
        let bytes = self.io.buf(extent.buf());
        // The body is verified by the set; the header by the format here.
        let mut body = PlainBody::default();
        Plain::body_add(&mut body, &bytes[64..size as usize]);
        if !Plain::header_holds(&bytes[..64]) || !Plain::body_holds(&bytes[..64], &body) {
            fail(format_args!(
                "op {op} was reported read and does not verify"
            ));
        }
        let first = bytes[64];
        let _: bool = must(self.x.release(extent), "release");
        (size, first)
    }
}

/// Expect `events` to hold `event`.
#[track_caller]
fn expect(events: &[Event], event: &Event) {
    if !events.contains(event) {
        fail(format_args!("{event:?} is not among {events:?}"));
    }
}

/// The log opening reported in `slot`.
#[track_caller]
fn opened(events: &[Event], slot: u32) -> Log {
    let found = events.iter().find_map(|e| match *e {
        Event::Opened { log, report } if log.slot() == slot && !report.held() => Some(log),
        Event::Opened { .. }
        | Event::Ready
        | Event::Failed(_)
        | Event::Closed
        | Event::Poisoned(_)
        | Event::Added { .. }
        | Event::Removed { .. }
        | Event::Landed { .. }
        | Event::Flushed { .. }
        | Event::Truncated { .. }
        | Event::Trimmed { .. }
        | Event::Reset { .. }
        | Event::RecordSet { .. }
        | Event::Read { .. }
        | Event::Dropped { .. }
        | Event::Repaired { .. }
        | Event::Unreadable { .. } => None,
    });
    some(found, "a log opened whole in its slot")
}

/// A pool at `path`, made by set `n`, with a log of identity `identity`.
fn pool<IO: Io>(rig: &mut Rig<IO>, n: usize, path: &str, identity: u64) -> Log {
    must(rig.call(n, |s, io, x| s.create(io, x, path)), "create");
    expect(&rig.events(n), &Event::Ready);
    let log = must(rig.call(n, |s, io, x| s.add(io, x, 0, identity)), "add");
    expect(&rig.events(n), &Event::Added { log });
    log
}

/// Entries appended, flushed, read back, cut and continued, a record, and
/// everything in place after the pool is closed and opened again.
fn a_log_keeps_what_it_is_given<IO: Io>(rig: &mut Rig<IO>, root: &str) {
    let path = format!("{root}pool-keeps");
    let log = pool(rig, 0, &path, 7);
    for (op, size) in (1u64..).zip([100, 5000, BLOCK, 2 * BLOCK, 300]) {
        let fill = u8::try_from(op).unwrap_or(0);
        if rig.append(0, log, size, fill) != Ok(op) {
            fail(format_args!("op {op} was not appended"));
        }
        // Six blocks are the window: the first three entries are flushed
        // before the others are appended.
        if op == 3 {
            expect(&rig.events(0), &Event::Flushed { log, op: 3 });
        }
    }
    expect(&rig.events(0), &Event::Flushed { log, op: 5 });
    for (op, size) in (1u64..).zip([100, 5000, BLOCK, 2 * BLOCK, 300]) {
        if rig.read(0, log, op) != (size, u8::try_from(op).unwrap_or(0)) {
            fail(format_args!("op {op} reads back otherwise"));
        }
    }
    must(
        rig.call(0, |s, io, x| s.truncate(io, x, log, 3)),
        "truncate",
    );
    expect(&rig.events(0), &Event::Truncated { log });
    if rig.append(0, log, 700, 40) != Ok(4) {
        fail(format_args!("the log does not go on after its truncation"));
    }
    must(
        rig.call(0, |s, io, x| s.set_record(io, x, log, b"view 3")),
        "record",
    );
    let events = rig.events(0);
    expect(&events, &Event::RecordSet { log });
    expect(&events, &Event::Flushed { log, op: 4 });
    must(rig.call(0, |s, io, x| s.trim(io, x, log, 2)), "trim");
    expect(&rig.events(0), &Event::Trimmed { log });
    must(rig.call(0, |s, io, x| s.close(io, x)), "close");
    expect(&rig.events(0), &Event::Closed);
    must(
        rig.call(0, |s, io, x| s.open(io, x, &path, Policy::Report)),
        "open",
    );
    let reopened = rig.events(0);
    expect(&reopened, &Event::Ready);
    let again = opened(&reopened, log.slot());
    let whole = rig.call(0, |s, _, _| {
        (s.beginning(again), s.last(again), s.flushed(again))
    });
    if whole != (Ok(3), Ok(4), Ok(4)) {
        fail(format_args!("the log opened as {whole:?}"));
    }
    if rig.call(0, |s, _, _| s.record(again).map(<[u8]>::to_vec)) != Ok(b"view 3".to_vec()) {
        fail(format_args!("the record reads back otherwise"));
    }
    if rig.read(0, again, 4) != (700, 40) || rig.read(0, again, 3) != (BLOCK, 3) {
        fail(format_args!(
            "the entries read back otherwise after opening"
        ));
    }
    must(
        rig.call(0, |s, io, x| s.reset(io, x, again, 90, 5)),
        "reset",
    );
    expect(&rig.events(0), &Event::Reset { log: again });
    if rig.append(0, again, 100, 9) != Ok(91) {
        fail(format_args!("the log does not go on after its reset"));
    }
    must(rig.call(0, |s, io, x| s.remove(io, x, again)), "remove");
    expect(&rig.events(0), &Event::Removed { log: again });
    must(rig.call(0, |s, io, x| s.close(io, x)), "close");
    expect(&rig.events(0), &Event::Closed);
}

/// What a set refuses, at once and with nothing submitted.
fn refusals<IO: Io>(rig: &mut Rig<IO>, root: &str) {
    let path = format!("{root}pool-refuses");
    let log = pool(rig, 0, &path, 7);
    let none = Log {
        slot: log.slot(),
        generation: log.generation().wrapping_add(1),
    };
    let checks = [
        (rig.append(0, none, 100, 1), Refused::Stale),
        (rig.append(0, log, 3 * BLOCK, 1), Refused::TooLarge),
        (
            rig.call(0, |s, io, x| s.truncate(io, x, log, 1))
                .map(|()| 0),
            Refused::Range,
        ),
        (
            rig.call(0, |s, io, x| s.trim(io, x, log, 1)).map(|()| 0),
            Refused::Range,
        ),
        (
            rig.call(0, |s, io, x| s.add(io, x, 0, 7)).map(|_| 0),
            Refused::Range,
        ),
        (
            rig.call(0, |s, io, x| s.add(io, x, 9, 8)).map(|_| 0),
            Refused::Range,
        ),
    ];
    for (n, (got, want)) in checks.iter().enumerate() {
        if *got != Err(*want) {
            fail(format_args!("refusal {n}: {got:?}, not {want:?}"));
        }
    }
    // Three entries of two blocks fill the window of six.
    for op in 1..=3 {
        if rig.append(0, log, 2 * BLOCK, 1) != Ok(op) {
            fail(format_args!("op {op} within the window was refused"));
        }
    }
    if rig.append(0, log, 100, 1) != Err(Refused::Window) {
        fail(format_args!("an append beyond the window was taken"));
    }
    expect(&rig.events(0), &Event::Flushed { log, op: 3 });
    must(rig.call(0, |s, io, x| s.close(io, x)), "close");
    expect(&rig.events(0), &Event::Closed);
    if rig.append(0, log, 100, 1) != Err(Refused::NotOpen) {
        fail(format_args!("a closed set took an append"));
    }
}

/// Two sets on one backend and one thread, each with its own tokens and
/// its own pool: each completion reaches its owner.
fn two_sets_share_a_backend<IO: Io>(rig: &mut Rig<IO>, root: &str) {
    let a = pool(rig, 0, &format!("{root}pool-first"), 7);
    let b = pool(rig, 1, &format!("{root}pool-second"), 7);
    // Three entries of two blocks are a window.
    for op in 1..=3 {
        let fill = u8::try_from(op).unwrap_or(0);
        if rig.append(0, a, 100, fill) != Ok(op) || rig.append(1, b, 5000, fill) != Ok(op) {
            fail(format_args!("op {op} was not appended to both"));
        }
    }
    let events = rig.settle();
    for (n, log) in [(0, a), (1, b)] {
        let flushed = (n, Event::Flushed { log, op: 3 });
        if !events.contains(&flushed) {
            fail(format_args!("set {n} did not flush: {events:?}"));
        }
    }
    if rig.read(0, a, 3) != (100, 3) || rig.read(1, b, 3) != (5000, 3) {
        fail(format_args!("the sets read each other's entries"));
    }
    for n in 0..2 {
        must(rig.call(n, |s, io, x| s.close(io, x)), "close");
        expect(&rig.events(n), &Event::Closed);
    }
}

/// Every check, on backends `make` builds, with pools under `root`, a
/// directory path that ends in `/`.
pub fn run_all<IO: Io>(make: &mut impl FnMut(Limits) -> IO, root: &str) {
    a_log_keeps_what_it_is_given(&mut Rig::new(make, 1), root);
    refusals(&mut Rig::new(make, 1), root);
    two_sets_share_a_backend(&mut Rig::new(make, 2), root);
}
