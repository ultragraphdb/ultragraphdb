// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The review's findings on repairs: a close right after a repair was
//! taken, repairs above `F`, a repair under a failed sync, and the mark
//! `repairing` found by an opening.

use super::super::rig::{BLOCK, Rig, opened};
use super::close;
use longshore_common::io::Io;
use longshore_common::sim::DiskFaults;
use longshore_file::check::{Kind, must};
use ultragraphdb_transactions_wal::{Event, Log, Policy};

fn damaged(lost: u64) -> (Rig, Log) {
    let (mut rig, log) = Rig::with_log();
    for fill in 1..=5 {
        let _: u64 = rig.append(log, 100, fill);
    }
    let _: Vec<Event> = rig.settle();
    let _ = close(&mut rig);
    let at = (4 + lost - 1) * u64::from(BLOCK) + 90;
    must(
        rig.io.inner_mut().corrupt_medium_bit("/pool", at, 2),
        "a bit",
    );
    (rig, log)
}

fn sum_of(rig: &mut Rig, log: Log, op: u64) -> u128 {
    use ultragraphdb_transactions_wal::{Format, Plain};
    let extent = rig.x.take().unwrap();
    must(
        rig.logs
            .read(&mut rig.io, &mut rig.x, log, op, (extent, 0, BLOCK)),
        "read",
    );
    let events = rig.settle();
    assert!(
        matches!(events[..], [Event::Read { result: Ok(_), .. }]),
        "{events:?}"
    );
    let sum = Plain::sum(&rig.io.buf(extent.buf())[..64]);
    let _ = rig.x.release(extent);
    sum
}

/// R6a: close right after a held log's repair was accepted.
#[test]
fn r6a_a_close_after_a_held_logs_repair() {
    let (mut rig, log) = damaged(3);
    let events = rig.open(Policy::Report);
    let (held, _) = opened(&events, log.slot());
    let parent = sum_of(&mut rig, held, 2);
    let (extent, same) = rig.sealed(100, 3, 3, parent);
    assert_eq!(
        rig.logs.repair(&mut rig.io, &mut rig.x, held, &same),
        Ok(())
    );
    let _ = rig.x.release(extent);
    let n = rig.io.submitted();
    let events = close(&mut rig);
    let kinds: Vec<_> = rig
        .io
        .since(n.saturating_sub(1))
        .map(|s| s.describe().0)
        .collect();
    eprintln!("R6a events after close: {events:?}; ops from the repair's write on: {kinds:?}");
    // An accepted repair reports exactly once (W7): the close's barrier
    // covers it, and ops 4 and 5 lie intact beyond it, so the prefix is
    // the target; then the close.
    let repaired = Event::Repaired {
        log: held,
        prefix: 5,
    };
    assert_eq!(events, [repaired, Event::Closed], "{events:?}");
}

/// R6b: close right after an open log's repair was accepted.
#[test]
fn r6b_a_close_after_an_open_logs_repair() {
    let (mut rig, log) = Rig::with_log();
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 100, fill);
    }
    let _ = rig.settle();
    let parent = sum_of(&mut rig, log, 1);
    let (copy, same) = rig.sealed(100, 2, 2, parent);
    assert_eq!(rig.logs.repair(&mut rig.io, &mut rig.x, log, &same), Ok(()));
    let _ = rig.x.release(copy);
    eprintln!(
        "R6b holds after the user's release: {:?}",
        rig.x.holds(copy)
    );
    let n = rig.io.submitted();
    let events = close(&mut rig);
    let kinds: Vec<_> = rig.io.since(n).map(|s| s.describe().0).collect();
    eprintln!(
        "R6b events after close: {events:?}; ops: {kinds:?}; holds on the entry's extent: {:?}, free extents {}",
        rig.x.holds(copy),
        rig.x.free_count()
    );
    let next = rig.open(Policy::Report);
    eprintln!("R6b next open: {next:?}; holds: {:?}", rig.x.holds(copy));
    // Exactly once (W7): the repair of an open log reports its op.
    let repaired = Event::Repaired { log, prefix: 2 };
    assert_eq!(events, [repaired, Event::Closed], "{events:?}");
}

fn tail_of_three() -> (Rig, Log) {
    let (mut rig, log) = Rig::with_log();
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 100, fill);
    }
    rig.land_together();
    rig.logs.poll(&mut rig.io, &mut rig.x);
    rig.land_together();
    rig.land_together();
    assert_eq!(rig.logs.flushed(log), Ok(3));
    (rig, log)
}

fn repair_same(
    rig: &mut Rig,
    held: Log,
    op: u64,
    parent: u128,
) -> Result<(), ultragraphdb_transactions_wal::RefusedError> {
    let (extent, same) = rig.sealed(100, u8::try_from(op).unwrap(), op, parent);
    let r = rig.logs.repair(&mut rig.io, &mut rig.x, held, &same);
    let _ = rig.x.release(extent);
    r
}

fn sum_in_buf(rig: &mut Rig, op: u64, parent: u128) -> u128 {
    use ultragraphdb_transactions_wal::{Format, Plain};
    let (extent, _) = rig.sealed(100, u8::try_from(op).unwrap(), op, parent);
    let sum = Plain::sum(&rig.io.buf(extent.buf())[..64]);
    let _ = rig.x.release(extent);
    sum
}

/// TA: repairs above F in an unjudged tail.
#[test]
fn ta_repairs_above_flushed() {
    let (mut rig, log) = tail_of_three();
    must(
        rig.io
            .inner_mut()
            .corrupt_medium_bit("/pool", 5 * u64::from(BLOCK) + 90, 2),
        "a bit",
    );
    rig.power_loss();
    let events = rig.open(Policy::Report);
    let (held, report) = opened(&events, log.slot());
    eprintln!("TA report {report:?} unjudged {:?}", report.unjudged());
    let first_flushed = report.flushed();
    let s1 = sum_in_buf(&mut rig, 1, 0);
    let n = rig.io.submitted();
    assert_eq!(repair_same(&mut rig, held, 1, 0), Ok(()));
    let ev = rig.settle();
    let kinds: Vec<_> = rig
        .io
        .since(n)
        .map(|s| (s.describe().0, s.describe().2.map(|o| o / u64::from(BLOCK))))
        .collect();
    eprintln!(
        "TA repair 1: {ev:?} ops {kinds:?} last {:?} flushed {:?}",
        rig.logs.last(held),
        rig.logs.flushed(held)
    );
    // a restart finds the prefix at F again
    rig.power_loss();
    let events = rig.open(Policy::Report);
    let (held, report) = opened(&events, log.slot());
    eprintln!("TA after a power loss: {report:?}");
    assert_eq!(
        (report.prefix(), report.held()),
        (first_flushed, true),
        "{report:?}"
    );
    assert_eq!(repair_same(&mut rig, held, 1, 0), Ok(()));
    let ev = rig.settle();
    eprintln!("TA repair 1 again: {ev:?}");
    let n = rig.io.submitted();
    assert_eq!(repair_same(&mut rig, held, 2, s1), Ok(()));
    let ev = rig.settle();
    let kinds: Vec<_> = rig
        .io
        .since(n)
        .map(|s| (s.describe().0, s.describe().2.map(|o| o / u64::from(BLOCK))))
        .collect();
    eprintln!(
        "TA repair 2: {ev:?} ops {kinds:?} last {:?} flushed {:?}",
        rig.logs.last(held),
        rig.logs.flushed(held)
    );
    assert_eq!(rig.append(held, 100, 4), 4);
    let ev = rig.settle();
    eprintln!("TA append: {ev:?}");
    rig.power_loss();
    let events = rig.open(Policy::Report);
    let (_, report) = opened(&events, log.slot());
    eprintln!("TA end: {report:?}");
    assert_eq!(
        (report.prefix(), report.held(), report.flushed()),
        (4, false, 4)
    );
}

/// TB: a held log's repair whose covering sync fails; reopen; power loss; reopen.
#[test]
fn tb_a_repair_and_a_failed_sync() {
    let (mut rig, log) = damaged(3);
    let events = rig.open(Policy::Report);
    let (held, _) = opened(&events, log.slot());
    let parent = sum_of(&mut rig, held, 2);
    rig.io
        .inner_mut()
        .set_disk_faults(DiskFaults::NONE.with_sync_fail(1_000_000));
    let (extent, same) = rig.sealed(100, 3, 3, parent);
    assert_eq!(
        rig.logs.repair(&mut rig.io, &mut rig.x, held, &same),
        Ok(())
    );
    let _ = rig.x.release(extent);
    let ev = rig.settle();
    eprintln!("TB repair under a failing sync: {ev:?}");
    rig.io.inner_mut().set_disk_faults(DiskFaults::NONE);
    let ev = close(&mut rig);
    eprintln!("TB close: {ev:?}");
    let n = rig.io.submitted();
    let events = rig.open(Policy::Report);
    let (_, report) = opened(&events, log.slot());
    let kinds: Vec<_> = rig
        .io
        .since(n)
        .filter(|s| s.describe().0 == Kind::Write)
        .map(|s| s.describe().2.map(|o| o / u64::from(BLOCK)))
        .collect();
    eprintln!("TB reopened: {report:?}; writes at blocks {kinds:?}");
    // Ops 1 to 5 were flushed and op 3 damaged; the repair of op 3 was
    // written under a sync that failed, so it may or may not be on the
    // disk. Each flushed op is in the prefix, or the log is held with the
    // ops from 3 missing (W3, W12): whole to 5, or held at 2.
    assert_eq!((report.first(), report.flushed()), (1, 5), "{report:?}");
    let expected = if report.held() { 2 } else { 5 };
    assert_eq!(report.prefix(), expected, "{report:?}");
    rig.power_loss();
    let events = rig.open(Policy::Report);
    let (_, after) = opened(&events, log.slot());
    eprintln!("TB after a power loss: {after:?}");
    assert_eq!(
        (after.prefix(), after.held()),
        (report.prefix(), report.held())
    );
}

/// TC: the mark `repairing` found by an opening.
#[test]
fn tc_the_repairing_mark_found_at_opening() {
    let (mut rig, log) = Rig::with_log();
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 100, fill);
    }
    let _ = rig.settle();
    let parent = sum_of(&mut rig, log, 1);
    let (copy, same) = rig.sealed(100, 2, 2, parent);
    assert_eq!(rig.logs.repair(&mut rig.io, &mut rig.x, log, &same), Ok(()));
    let _ = rig.x.release(copy);
    // the mark's barrier: table write, then sync; the entry's write is then submitted
    let n = rig.io.submitted();
    for _ in 0..3 {
        rig.turn();
    }
    let kinds: Vec<_> = rig
        .io
        .since(n)
        .map(|s| (s.describe().0, s.describe().2.map(|o| o / u64::from(BLOCK))))
        .collect();
    eprintln!("TC ops before the loss: {kinds:?} events {:?}", rig.events);
    // The mark's barrier, a write of the table's block (copy 0, block 1)
    // and its sync, and only then op 2's entry written in place (block 5).
    let at = |kind: Kind, block: Option<u64>| kinds.iter().position(|&k| k == (kind, block));
    let mark = at(Kind::Write, Some(1)).expect("the mark's table write");
    let synced = at(Kind::Sync, None).expect("the mark's sync");
    let entry = at(Kind::WriteSpans, Some(5)).expect("op 2 written in place");
    assert!(mark < synced && synced < entry, "{kinds:?}");
    rig.power_loss();
    let n = rig.io.submitted();
    let events = rig.open(Policy::Report);
    let (again, report) = opened(&events, log.slot());
    let kinds: Vec<_> = rig
        .io
        .since(n)
        .filter(|s| matches!(s.describe().0, Kind::Write | Kind::Sync))
        .map(|s| (s.describe().0, s.describe().2.map(|o| o / u64::from(BLOCK))))
        .collect();
    eprintln!("TC reopened: {report:?}; writes {kinds:?}");
    // The opening found the mark and wrote op 2's block again, then synced
    // it and unmarked the log: whole to its target, not held.
    let rewrite = kinds.iter().position(|&k| k == (Kind::Write, Some(5)));
    let rewrite = rewrite.expect("op 2's block written again");
    assert!(
        kinds[rewrite..].iter().any(|&(k, _)| k == Kind::Sync),
        "{kinds:?}"
    );
    assert_eq!(
        (report.prefix(), report.flushed(), report.target()),
        (3, 3, 3),
        "{report:?}"
    );
    assert!(!report.held());
    // trim is taken again: the mark is gone
    assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, again, 1), Ok(()));
    let ev = rig.settle();
    eprintln!("TC trim {ev:?}");
    let events = rig.reopen(Policy::Report);
    let (_, report) = opened(&events, log.slot());
    eprintln!("TC end: {report:?}");
    assert_eq!(
        (report.first(), report.prefix(), report.held()),
        (2, 3, false)
    );
}
