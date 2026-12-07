// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! One run of `wal_bench`: the plan, the appends, and what it prints.

use crate::die::{die, OrDie};
use longshore::io::extents::{Extent, Extents};
use longshore::io::{Completions, Io, Limits};
use longshore_wal::{Event, Log, LogClass, Logs, Plain, Policy, Refused, WalConfig, WalSizes};
use std::time::{Duration, Instant};

const BLOCK: u32 = 4096;

/// What a run is asked to be.
pub(crate) struct Opts {
    pub(crate) backend: String,
    logs: u32,
    entry: u32,
    depth: u32,
    chunk: u64,
    quota: u32,
    dsync: bool,
    per_log: bool,
    secs: u64,
    pub(crate) runs: u32,
    dir: String,
}

fn bytes(flag: &str, value: &str) -> u64 {
    let (digits, shift) = match value.as_bytes().last() {
        Some(b'k' | b'K') => (&value[..value.len() - 1], 10),
        Some(b'm' | b'M') => (&value[..value.len() - 1], 20),
        Some(b'g' | b'G') => (&value[..value.len() - 1], 30),
        Some(_) | None => (value, 0),
    };
    let n: u64 = digits
        .parse()
        .ok()
        .or_die(&format!("{flag} takes a number"));
    n.checked_mul(1 << shift)
        .or_die(&format!("{flag} is too large"))
}

impl Opts {
    pub(crate) fn parse(mut args: impl Iterator<Item = String>) -> Opts {
        let mut o = Opts {
            backend: if cfg!(target_os = "linux") {
                "uring"
            } else {
                "posix"
            }
            .to_owned(),
            logs: 1,
            entry: 4096,
            depth: 16,
            chunk: 1 << 20,
            quota: 4,
            dsync: false,
            per_log: false,
            secs: 3,
            runs: 3,
            dir: std::env::temp_dir().to_string_lossy().into_owned(),
        };
        while let Some(flag) = args.next() {
            let mut value = || args.next().or_die(&format!("{flag} takes a value"));
            let small = |v: String| u32::try_from(bytes(&flag, &v)).ok().or_die("too large");
            match flag.as_str() {
                "--backend" => o.backend = value(),
                "--logs" => o.logs = small(value()),
                "--entry" => o.entry = small(value()),
                "--depth" => o.depth = small(value()),
                "--chunk" => o.chunk = bytes(&flag, &value()),
                "--quota" => o.quota = small(value()),
                "--secs" => o.secs = bytes(&flag, &value()),
                "--runs" => o.runs = small(value()),
                "--dir" => o.dir = value(),
                "--dsync" => o.dsync = true,
                "--per-log" => o.per_log = true,
                other => die(format_args!("unknown flag {other}")),
            }
        }
        if o.logs == 0 || o.entry < 64 || o.depth == 0 {
            die("--logs and --depth are at least 1, --entry at least 64");
        }
        o
    }

    fn entry_bytes(&self) -> u32 {
        self.entry.div_ceil(BLOCK) * BLOCK
    }

    fn sets(&self) -> u32 {
        if self.per_log {
            self.logs
        } else {
            1
        }
    }
}

/// The backend's `Limits` with every set planned on top, and the sets'
/// plans.
pub(crate) fn limits(o: &Opts) -> (Limits, Vec<WalConfig>) {
    let rounded = o.entry_bytes();
    let per_set = o.logs / o.sets();
    let entries = u32::try_from(o.chunk * u64::from(o.quota) / u64::from(rounded) + 1).ok();
    let class = LogClass::new(per_set, rounded, 64 * u64::from(rounded))
        .with_chunks(o.quota)
        .with_entries(entries.or_die("entries a log"));
    let mut limits = Limits::BASE
        .with_small_buffers(1)
        .with_small_buffer_size(4096)
        .with_aligned_buffers(o.depth)
        .with_aligned_buffer_size(rounded.max(16 * BLOCK))
        .with_block_size(BLOCK);
    let mut configs = Vec::new();
    let mut base = 0;
    for _ in 0..o.sets() {
        let sizes = WalSizes::new(o.chunk, per_set * o.quota)
            .with_class(class)
            .with_writes(o.depth)
            .with_durable_writes(o.dsync)
            .with_token_base(base);
        let (next, config) = WalConfig::plan(limits, sizes).or_die("the plan");
        base = config.token_base() + config.tokens();
        limits = next;
        configs.push(config);
    }
    (limits, configs)
}

struct Bench<IO: Io> {
    io: IO,
    sets: Vec<Logs<Plain>>,
    x: Extents,
    out: Completions,
    /// Each log: its set, its handle, and when each of its ops was appended.
    logs: Vec<(usize, Log, Vec<Instant>)>,
    free: Vec<Extent>,
    latencies: Vec<u32>,
    appended: u64,
    trims: u64,
}

impl<IO: Io> Bench<IO> {
    /// Give every completion to its set, poll, and take the events.
    fn turn(&mut self, wait: bool, mut on: impl FnMut(&mut Self, usize, Event)) {
        self.io.tick(wait, &mut self.out).or_die("tick");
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
            self.sets[n].poll(&mut self.io, &mut self.x);
            while let Some(event) = self.sets[n].next_event() {
                on(self, n, event);
            }
        }
    }

    /// Turn until `done` says so.
    fn until(&mut self, mut done: impl FnMut(&Event) -> bool) {
        let mut left = self.sets.len();
        while left > 0 {
            self.turn(false, |_, _, event| {
                if matches!(event, Event::Failed(_) | Event::Poisoned(_)) {
                    die(format_args!("{event:?}"));
                }
                left -= usize::from(done(&event));
            });
        }
    }

    /// Append to log `l` if an extent is free and the log takes it.
    fn append(&mut self, l: usize, size: u32) -> bool {
        let Some(extent) = self.free.pop() else {
            return false;
        };
        let len = size.div_ceil(BLOCK) * BLOCK;
        let (set, log, times) = &mut self.logs[l];
        self.io.buf(extent.buf())[40..44].copy_from_slice(&size.to_le_bytes());
        let spans = [longshore::file::Span::Extent { extent, at: 0, len }];
        let s = &mut self.sets[*set];
        match s.append(&mut self.io, &mut self.x, *log, &spans) {
            Ok(op) => {
                let cap = times.len() as u64;
                times[(op % cap) as usize] = Instant::now();
                self.appended += 1;
                // The write holds the extent until it completes; then it
                // is free to take again.
                let _: bool = self.x.release(extent).or_die("release");
                true
            }
            Err(refused) => {
                if refused == Refused::Full {
                    if let Ok(flushed) = s.flushed(*log) {
                        // Refused while another trim is under way: the
                        // log stays full a turn longer.
                        let trimmed = s.trim(&mut self.io, &mut self.x, *log, flushed);
                        self.trims += u64::from(trimmed.is_ok());
                    }
                }
                self.free.push(extent);
                false
            }
        }
    }
}

/// The sets made, their pools created, and every log added.
fn build<IO: Io>(io: IO, o: &Opts, plan: (Limits, Vec<WalConfig>)) -> (Bench<IO>, Vec<String>) {
    let (limits, configs) = plan;
    let mut x = Extents::new(limits.aligned(0), limits.aligned_buffers());
    let sets: Vec<Logs<Plain>> = configs
        .iter()
        .map(|c| Logs::new(*c, &limits, &mut x).or_die("the set"))
        .collect();
    let mut b = Bench {
        io,
        sets,
        x,
        out: Completions::new(256),
        logs: Vec::new(),
        free: Vec::new(),
        latencies: Vec::with_capacity(4 << 20),
        appended: 0,
        trims: 0,
    };
    let paths: Vec<String> = (0..o.sets())
        .map(|s| format!("{}/wal_bench-{}-{s}.pool", o.dir, std::process::id()))
        .collect();
    for (s, path) in paths.iter().enumerate() {
        b.sets[s].create(&mut b.io, &mut b.x, path).or_die("create");
    }
    b.until(|e| *e == Event::Ready);
    let per_set = o.logs / o.sets();
    let ops =
        usize::try_from(o.chunk * u64::from(o.quota) / u64::from(BLOCK)).or_die("ops a log") + 2;
    for s in 0..b.sets.len() {
        for i in 0..per_set {
            let identity = (s as u64) << 32 | u64::from(i) | 1 << 62;
            let log = b.sets[s]
                .add(&mut b.io, &mut b.x, 0, identity)
                .or_die("add");
            b.logs.push((s, log, vec![Instant::now(); ops]));
        }
    }
    let mut added = 0;
    while added < b.logs.len() {
        b.turn(false, |_, _, e| {
            added += usize::from(matches!(e, Event::Added { .. }))
        });
    }
    // The extents left after the sets took theirs carry the entries.
    while let Some(extent) = b.x.take() {
        b.free.push(extent);
    }
    (b, paths)
}

/// Barriers started by every set.
fn barriers<IO: Io>(b: &Bench<IO>) -> u64 {
    b.sets.iter().map(|s| s.usage().barriers()).sum()
}

/// Append for `o.secs` seconds; the seconds it took and the barriers run.
fn measure<IO: Io>(b: &mut Bench<IO>, o: &Opts) -> (f64, u64) {
    let start = Instant::now();
    let before = barriers(b);
    let mut next = 0;
    while start.elapsed() < Duration::from_secs(o.secs) {
        // As many appends as there are free extents, round the logs.
        let mut refused = 0;
        while refused < b.logs.len() && !b.free.is_empty() {
            let l = next % b.logs.len();
            next += 1;
            refused = if b.append(l, o.entry) { 0 } else { refused + 1 };
        }
        b.turn(false, |bench, s, event| {
            if matches!(event, Event::Poisoned(_) | Event::Failed(_)) {
                die(format_args!("{event:?}"));
            }
            if let Event::Flushed { log, op } = event {
                let now = Instant::now();
                let found = bench.logs.iter_mut().find(|l| l.0 == s && l.1 == log);
                let (_, _, times) = found.or_die("its log");
                let at = (op % times.len() as u64) as usize;
                let micros = now.duration_since(times[at]).as_micros();
                bench
                    .latencies
                    .push(u32::try_from(micros).unwrap_or(u32::MAX));
            }
        });
        // Extents the writes gave back.
        while let Some(extent) = b.x.take() {
            b.free.push(extent);
        }
    }
    (start.elapsed().as_secs_f64(), barriers(b) - before)
}

/// Close every pool, open it again, and close it: the milliseconds the
/// opening took.
fn reopen<IO: Io>(b: &mut Bench<IO>, paths: &[String]) -> f64 {
    for s in 0..b.sets.len() {
        b.sets[s].close(&mut b.io, &mut b.x).or_die("close");
    }
    b.until(|e| *e == Event::Closed);
    let opening = Instant::now();
    for (s, path) in paths.iter().enumerate() {
        b.sets[s]
            .open(&mut b.io, &mut b.x, path, Policy::Report)
            .or_die("open");
    }
    b.until(|e| *e == Event::Ready);
    let open_ms = opening.elapsed().as_secs_f64() * 1e3;
    for s in 0..b.sets.len() {
        b.sets[s].close(&mut b.io, &mut b.x).or_die("close");
    }
    b.until(|e| *e == Event::Closed);
    for path in paths {
        let _: Option<()> = std::fs::remove_file(path).ok();
    }
    open_ms
}

pub(crate) fn run<IO: Io>(io: IO, o: &Opts, plan: (Limits, Vec<WalConfig>), n: u32) {
    let (mut b, paths) = build(io, o, plan);
    let (secs, synced) = measure(&mut b, o);
    let open_ms = reopen(&mut b, &paths);
    b.latencies.sort_unstable();
    let at = |percent: usize| {
        let i = b.latencies.len() * percent / 100;
        b.latencies.get(i).copied().unwrap_or(0)
    };
    let last = b.latencies.last().copied().unwrap_or(0);
    println!(
        "{{\"bench\":\"wal\",\"backend\":\"{}\",\"run\":{n},\"logs\":{},\"sets\":{},\"entry\":{},\"depth\":{},\"chunk\":{},\"quota\":{},\"dsync\":{},\"secs\":{secs:.2},\"appends_s\":{:.0},\"mb_s\":{:.1},\"flush_p50_us\":{},\"flush_p99_us\":{},\"flush_max_us\":{last},\"barriers_s\":{:.0},\"entries_per_barrier\":{:.1},\"trims\":{},\"open_ms\":{open_ms:.1}}}",
        o.backend,
        o.logs,
        o.sets(),
        o.entry,
        o.depth,
        o.chunk,
        o.quota,
        o.dsync,
        b.appended as f64 / secs,
        b.appended as f64 * f64::from(o.entry_bytes()) / secs / 1e6,
        at(50),
        at(99),
        synced as f64 / secs,
        b.appended as f64 / (synced.max(1)) as f64,
        b.trims,
    );
}
