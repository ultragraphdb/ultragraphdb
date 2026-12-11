// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! One run of `ultragraphdb_transactions_wal_bench`: the warm-up, the measured window, the opening,
//! and what it prints.

#![expect(
    clippy::disallowed_methods,
    reason = "a benchmark reads the wall clock: it measures the log, not a simulation"
)]

use crate::bench::{Bench, build};
use crate::die::OrDie;
use crate::opts::Opts;
use longshore_common::io::alloc_guard::sealed;
use longshore_common::io::{Io, Limits};
use std::time::{Duration, Instant};
use ultragraphdb_transactions_wal::{Event, Policy, WalConfig};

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

/// Up to `most` appends, round the logs from `next` on, as long as an
/// extent is free and a log takes one: how many, and whether every log
/// refused.
fn appends<IO: Io>(b: &mut Bench<IO>, next: &mut usize, most: u64) -> (u64, bool) {
    let (mut done, mut refused) = (0, 0);
    while done < most && refused < b.logs.len() && !b.free.is_empty() {
        let l = *next % b.logs.len();
        *next += 1;
        if b.append(l) {
            done += 1;
            refused = 0;
        } else {
            refused += 1;
        }
    }
    (done, refused >= b.logs.len())
}

/// One turn, and the extents the writes gave back.
fn turn<IO: Io>(b: &mut Bench<IO>, poll: bool) {
    b.turn(poll, Bench::on_event);
    while let Some(extent) = b.x.take() {
        b.free.push(extent);
    }
}

/// One batch of `entries`: appended with no set polled, so that no barrier
/// starts; one poll when every one has landed, so that one barrier covers
/// them all; then their `Flushed` waited for.
fn batch<IO: Io>(b: &mut Bench<IO>, next: &mut usize, entries: u64) {
    let mut left = entries;
    while left > 0 || b.free.len() < b.extents {
        let full = b.counts.full;
        let (done, refused) = appends(b, next, left);
        left -= done;
        // Every log refuses and only a barrier changes that: a full log
        // waits for its trim. The row has too little room for its batch.
        let stuck = refused && (b.counts.full > full || b.io.outstanding() == 0);
        turn(b, left > 0 && stuck);
    }
    let mut poll = true;
    while b.unflushed > 0 {
        turn(b, poll);
        // Nothing in flight and not all flushed: a barrier that began
        // before the batch had landed took the poll's place. One more.
        poll = b.io.outstanding() == 0;
    }
}

/// Append for `secs` seconds, round the logs; the seconds it took. With
/// `--batch`, whole batches; without, as many appends a turn as there are
/// free extents, and a poll every turn.
fn spin<IO: Io>(b: &mut Bench<IO>, o: &Opts, secs: u64) -> f64 {
    let start = Instant::now();
    let mut next = 0;
    while start.elapsed() < Duration::from_secs(secs) {
        if o.batch > 0 {
            batch(b, &mut next, u64::from(o.batch));
        } else {
            let _: (u64, bool) = appends(b, &mut next, u64::MAX);
            turn(b, true);
        }
    }
    start.elapsed().as_secs_f64()
}

/// The warm-up, its samples and counts thrown away, and then the measured
/// window.
fn measure<IO: Io>(b: &mut Bench<IO>, o: &Opts) -> Measured {
    let _: f64 = spin(b, o, o.warm);
    b.restart();
    let (barriers, given) = (b.barriers(), b.io.submitted());
    let secs = spin(b, o, o.secs);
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
        appended as f64 * f64::from(o.entry) / secs / 1e6,
        b.latencies.at(50),
        b.latencies.at(99),
        b.latencies.max(),
        m.barriers as f64 / secs,
        appended as f64 / barriers,
        b.counts.trims,
    );
    println!(
        ",\"window\":{},\"batch\":{},\"bytes_per_barrier\":{:.0},\"reads\":{},\"trim\":\"{}\",\"warm\":{},\"set_depth\":{},\"appends\":{appended},\"samples\":{},\"unflushed\":{},\"refused_full\":{},\"refused_window\":{},\"refused_busy\":{},\"held_entries\":{held},\"held_bytes\":{},\"blocks_per_barrier\":{:.2}}}",
        o.window,
        o.batch,
        appended as f64 * f64::from(o.entry) / barriers,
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
