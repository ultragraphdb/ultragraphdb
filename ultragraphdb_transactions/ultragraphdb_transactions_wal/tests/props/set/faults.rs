// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Faults placed on one operation: a making or an opening that fails
//! leaves nothing in flight and can be tried again at once; an opening
//! that heals through a short write leaves a pool that opens, and one
//! whose write fails says so rather than calling it short; a held log's
//! repair walk, after a sync failed, leaves every entry it vouched for
//! durable.

use super::entries::opened_logs;
use super::rig::{release, Rig, Shape, BLOCK};
use super::{cases, flag, ignore, int, pick};
use hegel::TestCase;
use longshore_common::io::Io;
use longshore_common::sim::PlacedFault;
use longshore_file::check::{must, Kind};
use longshore_file::Span;
use longshore_wal::{Event, Format, Log, LogClass, Plain, Policy, WalError};

const FAULTS: [PlacedFault; 9] = [
    PlacedFault::Fail,
    PlacedFault::FailAfter,
    PlacedFault::ShortWrite,
    PlacedFault::TornReported,
    PlacedFault::TornSilent,
    PlacedFault::LostReported,
    PlacedFault::LostSilent,
    PlacedFault::MisdirectedWrite,
    PlacedFault::MisdirectedRead,
];

fn rig_of(seed: u64, chunk_blocks: u32, sector: u32) -> Rig {
    let class = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK))
        .with_chunks(3)
        .with_entries(32);
    Rig::with_shape(&Shape {
        seed,
        classes: &[class],
        chunk_blocks,
        chunks: 6,
        sector,
        writes: 4,
        reads: 2,
        durable_writes: false,
    })
}

/// Turn until the set is ready or has failed; the failure, if it did.
fn outcome(rig: &mut Rig) -> Option<WalError> {
    for _ in 0..5000 {
        let _: bool = rig.step_once(true);
        for e in core::mem::take(&mut rig.events) {
            match e {
                Event::Failed(err) => return Some(err),
                Event::Ready => return None,
                Event::Closed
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
                | Event::Opened { .. }
                | Event::Unreadable { .. } => {}
            }
        }
    }
    None
}

/// A failed making or opening has nothing left in flight, and the set
/// takes the same call again at once and gets to `Ready`.
fn retried(rig: &mut Rig, again: impl FnOnce(&mut Rig) -> Vec<Event>) {
    assert_eq!(
        rig.io.outstanding(),
        0,
        "a failure left operations in flight"
    );
    let events = again(rig);
    assert!(events.contains(&Event::Ready), "a retry: {events:?}");
}

/// A pool with three entries and a bit of its table flipped, closed, then
/// opened with `fault` on the `ahead`-th operation of the opening.
fn failed_open(rig: &mut Rig, ahead: u64, fault: PlacedFault, policy: Policy) {
    assert!(rig.create("/pool").contains(&Event::Ready));
    let log = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 1), "add");
    let _: Vec<Event> = rig.settle();
    for tag in 1u8..=3 {
        let _: Option<u64> = rig.append(log, 200, tag);
    }
    let _: Vec<Event> = rig.settle();
    ignore(rig.corrupt_bit("/pool", u64::from(BLOCK) + 64, 0));
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    let _: Vec<Event> = rig.settle();
    rig.place_fault(rig.submitted() + ahead, fault);
    must(
        rig.logs.open(&mut rig.io, &mut rig.x, "/pool", policy),
        "open",
    );
    if outcome(rig).is_some() {
        retried(rig, |r| r.open("/pool", policy));
    }
}

/// A pool made with `fault` on the `ahead`-th operation of the making.
fn failed_create(rig: &mut Rig, ahead: u64, fault: PlacedFault) {
    rig.place_fault(rig.submitted() + ahead, fault);
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    if outcome(rig).is_some() {
        retried(rig, |r| r.create("/pool2"));
    }
}

/// Any fault of the disk's, on any of the first operations of a making
/// or of an opening under either policy.
#[hegel::test(cases(200), derandomize = true, database = None::<String>)]
fn failed_create_or_open_drains_cleanly_for_immediate_retry(tc: TestCase) {
    let mut rig = rig_of(int(&tc, 1, 1000), 6, 512);
    let ahead = int(&tc, 1, 48);
    let fault = pick(&tc, &FAULTS);
    if flag(&tc) {
        let policy = if flag(&tc) {
            Policy::Alone
        } else {
            Policy::Report
        };
        failed_open(&mut rig, ahead, fault, policy);
    } else {
        failed_create(&mut rig, ahead, fault);
    }
}

/// A pool whose last append was cut off by a power loss and whose header
/// has a bit flipped, not yet opened.
fn cut_off(seed: u64) -> Rig {
    let mut rig = rig_of(seed, 8, 512);
    let _: Vec<Event> = rig.create("/pool");
    let log = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 7), "add");
    let _: Vec<Event> = rig.settle();
    for tag in 1u8..=3 {
        let _: Option<u64> = rig.append(log, 200, tag);
    }
    let _: Vec<Event> = rig.settle();
    let _: Option<u64> = rig.append(log, 200, 4);
    rig.step_no_drain(4);
    rig.power_loss();
    ignore(rig.corrupt_bit("/pool", 64, 0));
    rig
}

/// Which operation of the opening of [`cut_off`]`(seed)` to fault,
/// counted from 1: any of the first 28, or, as often, one of the writes
/// and syncs that an opening without a fault submits (the simulator
/// follows its seed, so the opening submits them again in that order).
fn opening_op(tc: &TestCase, seed: u64) -> u64 {
    if flag(tc) {
        return int(tc, 1, 28);
    }
    let mut dry = cut_off(seed);
    let from = dry.submitted();
    let _: Vec<Event> = dry.open("/pool", Policy::Report);
    let writes: Vec<u64> = dry
        .io
        .since(from)
        .filter(|s| matches!(s.describe().0, Kind::Write | Kind::WriteSpans | Kind::Sync))
        .map(|s| s.number() - from + 1)
        .collect();
    if writes.is_empty() {
        int(tc, 1, 28)
    } else {
        pick(tc, &writes)
    }
}

/// The pool of [`cut_off`], opened with a short write or a failed one on
/// one of its operations: after a short write the pool still opens, and
/// a failed write is not reported as a short one.
#[hegel::test(cases(150), derandomize = true, database = None::<String>)]
fn open_faults_resume_short_writes_and_preserve_file_errors(tc: TestCase) {
    let seed = int(&tc, 1, 300);
    let ahead = opening_op(&tc, seed);
    let short_write = flag(&tc);
    let mut rig = cut_off(seed);
    let fault = if short_write {
        PlacedFault::ShortWrite
    } else {
        PlacedFault::Fail
    };
    rig.place_fault(rig.submitted() + ahead, fault);
    let before = rig.io.inner().disk_fault_counters();
    let events = rig.open("/pool", Policy::Report);
    let after = rig.io.inner().disk_fault_counters();
    if short_write && after.short_write() > before.short_write() && events.contains(&Event::Ready) {
        // `Files` resumes a short write: the pool opens again cleanly.
        must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
        let _: Vec<Event> = rig.settle();
        let again = rig.open("/pool", Policy::Report);
        assert!(
            again.contains(&Event::Ready),
            "after a short write: {again:?}"
        );
    }
    if !short_write && after.placed_fail() > before.placed_fail() {
        assert!(
            !events.contains(&Event::Failed(WalError::Short)),
            "a failed write reported as a short one: {events:?}"
        );
    }
}

/// A log of six entries, appended one at a time, with their sums.
fn six_entries(seed: u64) -> (Rig, Log, Vec<u128>) {
    let mut rig = rig_of(seed, 8, 4096);
    assert!(rig.create("/pool").contains(&Event::Ready));
    let log = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 42), "add");
    let _: Vec<Event> = rig.settle();
    let mut sums = vec![0u128];
    for op in 1u64..=6 {
        let tag = u8::try_from(op).unwrap_or(0);
        let (ext, len) = rig.entry(200, tag);
        let spans = [Span::Extent {
            extent: ext,
            at: 0,
            len,
        }];
        let got = must(
            rig.logs.append(&mut rig.io, &mut rig.x, log, &spans),
            "append",
        );
        assert_eq!(got, op);
        sums.push(Plain::sum(&rig.io.buf(ext.buf())[..Plain::HEADER]));
        release(&mut rig.x, ext);
        let _: Vec<Event> = rig.settle();
    }
    (rig, log, sums)
}

/// Repair op `op` of `log` with the entry it was, of sum parent `parent`.
fn repair(rig: &mut Rig, log: Log, op: u64, parent: u128) {
    let tag = u8::try_from(op).unwrap_or(0);
    let (ext, len) = rig.sealed(200, tag, op, parent, 42);
    let spans = [Span::Extent {
        extent: ext,
        at: 0,
        len,
    }];
    must(
        rig.logs.repair(&mut rig.io, &mut rig.x, log, &spans),
        "repair",
    );
    release(&mut rig.x, ext);
}

/// Settle turn by turn: the events, and whether the set was poisoned and
/// then wrote anything in a later turn.
fn settle_watching(rig: &mut Rig) -> (Vec<Event>, bool) {
    let mut events = Vec::new();
    let mut poisoned_at = None;
    let mut idle = 0;
    while idle <= 6 {
        let moved = rig.step_once(true);
        let turn = core::mem::take(&mut rig.events);
        if poisoned_at.is_none() && turn.iter().any(|e| matches!(e, Event::Poisoned(_))) {
            poisoned_at = Some(rig.submitted());
        }
        events.extend(turn);
        idle = if moved || rig.io.outstanding() > 0 {
            0
        } else {
            idle + 1
        };
        assert!(events.len() < 10_000, "the set did not settle");
    }
    let wrote = poisoned_at.is_some_and(|at| rig.writes_since(at) > 0);
    (events, wrote)
}

/// A poisoned set closes writing nothing.
fn close_poisoned(rig: &mut Rig) {
    let before_close = rig.submitted();
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close poisoned");
    let _: Vec<Event> = rig.settle();
    assert_eq!(rig.writes_since(before_close), 0, "a poisoned close wrote");
}

/// Op 5 damaged and repaired, the repair's sync failed: the set is
/// poisoned, writes nothing after, and closes writing nothing. Op 4
/// damaged too, the log opens held at 3. Op 4 repaired: the walk rewrites
/// 5 and 6 and reports the log whole at 6, and a power loss after it
/// keeps all six; or, half the time, an operation of the walk fails, and
/// the set poisoned writes nothing more.
#[hegel::test(cases(60), derandomize = true, database = None::<String>)]
fn held_log_repair_walk_rewrites_nondurable_entries_above_hold_prefix(tc: TestCase) {
    let (mut rig, log, sums) = six_entries(int(&tc, 1, 100));
    let walk_fault = flag(&tc).then(|| int(&tc, 1, 10));
    must(
        rig.corrupt_bit("/pool", 8 * u64::from(BLOCK) + 100, 1),
        "op 5",
    );
    repair(&mut rig, log, 5, sums[4]);
    rig.place_fault(rig.submitted() + 4, PlacedFault::Fail);
    let (events, wrote) = settle_watching(&mut rig);
    if !events.iter().any(|e| matches!(e, Event::Poisoned(_))) {
        return;
    }
    assert!(!wrote, "a poisoned set wrote: {events:?}");
    close_poisoned(&mut rig);
    must(
        rig.corrupt_bit("/pool", 7 * u64::from(BLOCK) + 100, 2),
        "op 4",
    );
    let opened = rig.open("/pool", Policy::Report);
    let (log2, rep) = opened_logs(&opened)[0];
    assert!(rep.held() && rep.prefix() == 3, "{rep:?}");
    if let Some(k) = walk_fault {
        rig.place_fault(rig.submitted() + k, PlacedFault::Fail);
    }
    repair(&mut rig, log2, 4, sums[3]);
    let (repaired, walk_wrote) = settle_watching(&mut rig);
    if repaired.iter().any(|e| matches!(e, Event::Poisoned(_))) {
        assert!(!walk_wrote, "a poisoned walk wrote on: {repaired:?}");
        return close_poisoned(&mut rig);
    }
    if walk_fault.is_some() {
        // The fault fell where it poisons nothing, or waits beyond the
        // walk: what follows is held only without one.
        return;
    }
    let whole = Event::Repaired {
        log: log2,
        prefix: 6,
    };
    assert!(repaired.contains(&whole), "{repaired:?}");
    rig.power_loss();
    let again = rig.open("/pool", Policy::Report);
    let (_, rep_after) = opened_logs(&again)[0];
    assert!(
        rep_after.prefix() >= 6 && !rep_after.held(),
        "op 5 lost after Repaired(6): {rep_after:?}"
    );
}
