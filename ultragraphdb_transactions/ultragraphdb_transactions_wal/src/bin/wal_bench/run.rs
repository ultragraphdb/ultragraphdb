// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! One run of `wal_bench`: the warm-up, the measured window, the opening,
//! and what it prints.

use crate::bench::{build, Bench};
use crate::die::OrDie;
use crate::opts::Opts;
use longshore::io::alloc_guard::sealed;
use longshore::io::{Io, Limits};
use longshore_wal::{Event, Policy, WalConfig};
use std::time::{Duration, Instant};

/// What the measured window took, beside what the bench counted.
#[derive(Clone, Copy)]
struct Measured {
    secs: f64,
    barriers: u64,
    /// Blocks of the table the barriers wrote.
    table_blocks: u64,
    /// Entries appended in the window that its end found not flushed.
    unflushed: u64,
}

/// Append for `secs` seconds, round the logs; the seconds it took.
fn spin<IO: Io>(b: &mut Bench<IO>, secs: u64) -> f64 {
    let start = Instant::now();
    let mut next = 0;
    while start.elapsed() < Duration::from_secs(secs) {
        // As many appends as there are free extents, round the logs.
        let mut refused = 0;
        while refused < b.logs.len() && !b.free.is_empty() {
            let l = next % b.logs.len();
            next += 1;
            refused = if b.append(l) { 0 } else { refused + 1 };
        }
        b.turn(false, Bench::on_event);
        // Extents the writes gave back.
        while let Some(extent) = b.x.take() {
            b.free.push(extent);
        }
    }
    start.elapsed().as_secs_f64()
}

/// The warm-up, its samples and counts thrown away, and then the measured
/// window.
fn measure<IO: Io>(b: &mut Bench<IO>, o: &Opts) -> Measured {
    let _: f64 = spin(b, o.warm);
    b.restart();
    let (barriers, given) = (b.barriers(), b.io.submitted());
    let secs = spin(b, o.secs);
    let barriers = b.barriers() - barriers;
    // What the backend was given is an entry's write, a block of the
    // table, or a barrier's sync; durable writes have no sync.
    let syncs = if o.dsync { 0 } else { barriers };
    let given = b.io.submitted() - given;
    Measured {
        secs,
        barriers,
        table_blocks: given.saturating_sub(b.counts.appended + syncs),
        unflushed: b.logs.iter().map(|l| l.pending.unflushed()).sum(),
    }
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
    // Nothing allocates from the warm-up's first append to the window's
    // end: the process is aborted if something does.
    let m = sealed(|| measure(&mut b, o));
    let held = b.held();
    let open_ms = reopen(&mut b, &paths);
    let (appended, secs) = (b.counts.appended, m.secs);
    let barriers = m.barriers.max(1) as f64;
    // The fields the first results have, in their order; then the rest.
    print!(
        "{{\"bench\":\"wal\",\"backend\":\"{}\",\"run\":{n},\"logs\":{},\"sets\":{},\"entry\":{},\"depth\":{},\"chunk\":{},\"quota\":{},\"dsync\":{},\"secs\":{secs:.2},\"appends_s\":{:.0},\"mb_s\":{:.1},\"flush_p50_us\":{},\"flush_p99_us\":{},\"flush_max_us\":{},\"barriers_s\":{:.0},\"entries_per_barrier\":{:.1},\"trims\":{},\"open_ms\":{open_ms:.1}",
        o.backend,
        o.logs,
        o.sets(),
        o.entry,
        o.depth,
        o.chunk,
        o.quota,
        o.dsync,
        appended as f64 / secs,
        appended as f64 * f64::from(o.entry_bytes()) / secs / 1e6,
        b.latencies.at(50),
        b.latencies.at(99),
        b.latencies.max(),
        m.barriers as f64 / secs,
        appended as f64 / barriers,
        b.counts.trims,
    );
    println!(
        ",\"window\":{},\"reads\":{},\"trim\":\"{}\",\"warm\":{},\"set_depth\":{},\"appends\":{appended},\"samples\":{},\"unflushed\":{},\"refused_full\":{},\"refused_window\":{},\"refused_busy\":{},\"held_entries\":{held},\"held_bytes\":{},\"blocks_per_barrier\":{:.2}}}",
        o.window,
        o.reads,
        o.trim.name(),
        o.warm,
        o.set_depth(),
        b.latencies.count(),
        m.unflushed,
        b.counts.full,
        b.counts.window,
        b.counts.busy,
        held * u64::from(o.entry_bytes()),
        m.table_blocks as f64 / barriers,
    );
}
