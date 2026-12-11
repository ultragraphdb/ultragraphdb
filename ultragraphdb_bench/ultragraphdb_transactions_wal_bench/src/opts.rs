// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What a run of `ultragraphdb_transactions_wal_bench` is asked to be, and the plan of its sets.

use crate::die::{OrDie, die};
use longshore_common::io::Limits;
use ultragraphdb_transactions_wal::{LogClass, WalConfig, WalSizes};

pub(crate) const BLOCK: u32 = 4096;

/// When a log is trimmed through what it has flushed.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Trim {
    /// As soon as it holds more than half of what its quota has room for.
    Ahead,
    /// Only once an append was refused because it is full.
    Full,
}

impl Trim {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Trim::Ahead => "ahead",
            Trim::Full => "full",
        }
    }
}

/// What a run is asked to be.
pub(crate) struct Opts {
    pub(crate) backend: String,
    pub(crate) logs: u32,
    pub(crate) entry: u32,
    pub(crate) depth: u32,
    pub(crate) window: u32,
    /// Entries a barrier is to cover; 0 for as many as there are.
    pub(crate) batch: u32,
    pub(crate) chunk: u64,
    pub(crate) quota: u32,
    pub(crate) reads: u32,
    pub(crate) dsync: bool,
    pub(crate) per_log: bool,
    pub(crate) trim: Trim,
    pub(crate) warm: u64,
    pub(crate) secs: u64,
    pub(crate) runs: u32,
    pub(crate) dir: String,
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

fn trim(value: &str) -> Trim {
    match value {
        "ahead" => Trim::Ahead,
        "full" => Trim::Full,
        other => die(format_args!("--trim takes ahead or full, not {other}")),
    }
}

impl Opts {
    fn defaults() -> Opts {
        let backend = if cfg!(target_os = "linux") {
            "uring"
        } else {
            "posix"
        };
        Opts {
            backend: backend.to_owned(),
            logs: 1,
            entry: 4096,
            depth: 16,
            window: 64,
            batch: 0,
            chunk: 1 << 20,
            quota: 4,
            reads: 4,
            dsync: false,
            per_log: false,
            trim: Trim::Ahead,
            warm: 1,
            secs: 3,
            runs: 3,
            dir: std::env::temp_dir().to_string_lossy().into_owned(),
        }
    }

    pub(crate) fn parse(mut args: impl Iterator<Item = String>) -> Opts {
        let mut o = Opts::defaults();
        while let Some(flag) = args.next() {
            let mut value = || args.next().or_die(&format!("{flag} takes a value"));
            let small = |v: String| u32::try_from(bytes(&flag, &v)).ok().or_die("too large");
            match flag.as_str() {
                "--backend" => o.backend = value(),
                "--logs" => o.logs = small(value()),
                "--entry" => o.entry = small(value()),
                "--depth" => o.depth = small(value()),
                "--window" => o.window = small(value()),
                "--batch" => o.batch = small(value()),
                "--chunk" => o.chunk = bytes(&flag, &value()),
                "--quota" => o.quota = small(value()),
                "--reads" => o.reads = small(value()),
                "--trim" => o.trim = trim(&value()),
                "--warm" => o.warm = bytes(&flag, &value()),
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
        if o.window < 2 || o.reads == 0 {
            die("--window is at least 2 entries, --reads at least 1");
        }
        // A batch is appended whole before any of it is flushed.
        let share = o.batch.div_ceil(o.logs);
        if share > o.window {
            die(format_args!("--batch {} needs --window {share}", o.batch));
        }
        o
    }

    /// Bytes an entry takes in the pool: whole blocks.
    pub(crate) fn entry_bytes(&self) -> u32 {
        self.entry.div_ceil(BLOCK) * BLOCK
    }

    pub(crate) fn sets(&self) -> u32 {
        if self.per_log { self.logs } else { 1 }
    }

    /// Logs a set.
    pub(crate) fn per_set(&self) -> u32 {
        self.logs / self.sets()
    }

    /// Entry writes one set may have in flight: its share of `--depth`, so
    /// that what every set asks of the one backend is the depth and not the
    /// depth a set.
    pub(crate) fn set_depth(&self) -> u32 {
        (self.depth / self.sets()).max(1)
    }

    /// Entries a log's quota has room for: whole entries a chunk.
    pub(crate) fn room(&self) -> u64 {
        u64::from(self.quota) * (self.chunk / u64::from(self.entry_bytes()))
    }
}

/// The backend's `Limits` with every set planned on top, and the sets'
/// plans.
pub(crate) fn limits(o: &Opts) -> (Limits, Vec<WalConfig>) {
    let rounded = o.entry_bytes();
    let per_set = o.per_set();
    let entries = u32::try_from(o.chunk * u64::from(o.quota) / u64::from(rounded) + 1).ok();
    let window = u64::from(o.window) * u64::from(rounded);
    let class = LogClass::new(per_set, rounded, window)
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
            .with_writes(o.set_depth())
            .with_reads(o.reads)
            .with_durable_writes(o.dsync)
            .with_token_base(base);
        let (next, config) = WalConfig::plan(limits, sizes).or_die("the plan");
        base = config.token_base() + config.tokens();
        limits = next;
        configs.push(config);
    }
    (limits, configs)
}
