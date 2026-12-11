// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The tests of opening a pool (`src/types/logs/logs_open.rs`, contract C7): its header, its copies
//! read and read again, and what an opening that fails leaves.

use crate::utils_test::copies::damage;
use crate::utils_test::held::held_at_two;
use crate::utils_test::must::must;
use crate::utils_test::probe::{
    CHUNKS, close, closed, flip, place_of, repair_with, rewritten, sum_of, unconfirmed, written,
};
use crate::utils_test::review::{a_failed_sync_while_opening, close_settled};
use crate::utils_test::wide::Wide;
use longshore_common::io::{Completions, Io};
use longshore_common::sim::PlacedFault;
use longshore_file::FileError;
use longshore_file::check::Kind;
use ultragraphdb_tool_bdd::{TestError, TestResult};
use ultragraphdb_transactions_wal::{
    Copies, Event, Extents, Format, Limits, Log, LogClass, Logs, Part, Plain, Policy, RefusedError,
    TestRig, WalConfig, WalError, WalErrorEnum, WalSizes,
};

/// Bytes of a block of the rig's pool.
const BLOCK: u32 = TestRig::BLOCK;

// From `units/copies.rs`:
// Two copies of every block beside the chunks (contract C7, C8, W11):
// damage to one is outlasted, and the opening that finds it writes the
// damaged copy again from the other; damage to both is reported, never
// silent. The header lost in both copies refuses the pool as no pool; a
// table block lost in both makes its slots unreadable and leaves the
// other blocks' logs; a record lost in both is reported with the log, its
// area empty, until its user sets one again.

#[test]
fn a_pool_that_lost_both_copies_of_its_header_is_no_pool() -> TestResult {
    let (mut rig, _) = closed(3)?;
    damage(&mut rig, Part::Header(0))?;
    damage(&mut rig, Part::Header(1))?;
    let events = rig.open(Policy::Report)?;
    assert_eq!(events, vec![Event::Failed(WalError::not_a_pool())]);
    Ok(())
}

// From `units/create.rs`:
// Creating a pool (contract C4).

/// A pool of the rig's sizes, made and closed; and the backend's limits.
fn made() -> TestResult<(TestRig, Limits)> {
    let mut rig = TestRig::new(TestRig::sizes())?;
    must(
        rig.call(|logs, io, x| logs.create(io, x, "/pool")),
        "create",
    )?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    must(rig.call(|logs, io, x| logs.close(io, x)), "close")?;
    assert_eq!(rig.settle()?, vec![Event::Closed]);
    let (planned, _) = must(
        WalConfig::plan(TestRig::limits(), TestRig::sizes()),
        "the plan",
    )?;
    Ok((rig, planned))
}

/// What a set of the format `F` and of `other` sizes reports when it
/// opens the pool of `rig`, on the same backend, the rig's own set idle;
/// closed again if it opened.
fn opened_as<F: Format>(
    rig: &mut TestRig,
    planned: Limits,
    other: WalSizes,
) -> TestResult<Vec<Event>> {
    let (again, config) = must(WalConfig::plan(TestRig::limits(), other), "the plan")?;
    let shape = |l: &Limits| (l.aligned_buffers(), l.ops_max(), l.files_max());
    assert_eq!(shape(&again), shape(&planned), "the same backend takes it");
    let mut x = Extents::new(again.aligned(0), again.aligned_buffers());
    let mut set = must(Logs::<F>::new(config, &again, &mut x), "the set")?;
    must(
        set.open(rig.io_mut(), &mut x, "/pool", Policy::Report),
        "open",
    )?;
    let mut events = Vec::new();
    let mut out = Completions::new(64);
    for _ in 0..10_000 {
        let wait = rig.io().outstanding() > 0;
        must(rig.io_mut().tick(wait, &mut out), "tick")?;
        while let Some(c) = out.pop() {
            let _: bool = set.on_completion(rig.io_mut(), &mut x, c);
        }
        set.poll(rig.io_mut(), &mut x);
        while let Some(e) = set.next_event() {
            if e == Event::Ready {
                must(set.close(rig.io_mut(), &mut x), "close")?;
            }
            events.push(e);
        }
        let done = [Event::Closed, Event::Failed(WalError::mismatch())];
        let ended = events.last().is_some_and(|e| done.contains(e));
        if ended && rig.io().outstanding() == 0 {
            break;
        }
    }
    Ok(events)
}

// C7, C11: a pool whose header does not match the plan or the format of
// the set that opens it fails to open with `Mismatch`, and is left as it
// was: its own set opens it.
#[test]
fn a_pool_of_another_plan_or_format_is_a_mismatch() -> TestResult {
    let (mut rig, planned) = made()?;
    let mismatch = vec![Event::Failed(WalError::mismatch())];
    // Another window, another quota of entries: the header names both.
    let class = LogClass::new(2, 2 * BLOCK, 8 * u64::from(BLOCK)).with_chunks(4);
    let window = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(class);
    assert_eq!(opened_as::<Plain>(&mut rig, planned, window)?, mismatch);
    let fewer = TestRig::sizes().classes()[0].with_entries(1023);
    let entries = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(fewer);
    assert_eq!(opened_as::<Plain>(&mut rig, planned, entries)?, mismatch);
    // Another format, with the same sizes.
    assert_eq!(
        opened_as::<Wide>(&mut rig, planned, TestRig::sizes())?,
        mismatch
    );
    // The same plan and format: opened, and closed.
    let same = opened_as::<Plain>(&mut rig, planned, TestRig::sizes())?;
    assert_eq!(same, [Event::Ready, Event::Closed]);
    assert_eq!(rig.open(Policy::Report)?, [Event::Ready]);
    Ok(())
}

// From `units/misread.rs`:
// Reads the disk takes from the wrong place and reports done (W11):
// bytes that were written and that verify by themselves, but are not
// what lies where the set asked. An entry is known by its op, its
// parent and its log's identity, and a block of the table by its place,
// so neither is taken for another.

// C7, W11: a place that does not verify is read again before it is
// judged, so one read taken from elsewhere costs an opening nothing.
#[test]
fn one_read_taken_from_elsewhere_costs_an_opening_nothing() -> TestResult {
    let (mut rig, log) = closed(6)?;
    let from = rig.submitted();
    let clean = rig.open(Policy::Report)?;
    let (_, whole) = TestRig::opened(&clean, log.slot())?;
    assert!(!whole.held(), "{whole:?}");
    let kinds: Vec<Kind> = rig.io().since(from).map(|op| op.describe().0).collect();
    close(&mut rig)?;
    let reads = kinds.iter().filter(|&&k| k == Kind::Read).count();
    assert!(reads >= 8, "{kinds:?}");
    for (at, _) in kinds.iter().enumerate().filter(|(_, k)| **k == Kind::Read) {
        let next = rig.submitted();
        let misread = rig
            .io_mut()
            .inner_mut()
            .disk_fault_counters()
            .misdirected_read();
        rig.io_mut()
            .inner_mut()
            .place_disk_fault(next + 1 + at as u64, PlacedFault::MisdirectedRead);
        let events = rig.open(Policy::Report)?;
        // The fault fell on that read, and took it from elsewhere.
        let faulted = rig.io().at(next + at as u64).map(|s| s.describe().0);
        assert_eq!(faulted, Some(Kind::Read), "read {at}");
        let now = rig
            .io_mut()
            .inner_mut()
            .disk_fault_counters()
            .misdirected_read();
        assert_eq!(now, misread + 1, "read {at}");
        assert_eq!(events.last(), Some(&Event::Ready), "read {at}: {events:?}");
        let (_, report) = TestRig::opened(&events, log.slot())?;
        assert_eq!(
            report, whole,
            "read {at} of the opening taken from elsewhere"
        );
        close(&mut rig)?;
    }
    Ok(())
}

// From `units/mutants/failures.rs`:
// A write of an opening's walk, and of a repair's walk, that fails: the
// opening fails, and the ready set is poisoned.

/// The operations of an opening, after a power loss, of a log
/// [`unconfirmed`] left, counted from the opening's first: of the first
/// write in place of an entry its walk took (`walk.rs`).
fn walks_first_write() -> TestResult<u64> {
    let (mut twin, _) = unconfirmed(1, 1)?;
    twin.power_loss();
    let n = twin.submitted();
    let events = twin.open(Policy::Report)?;
    assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
    let first = rewritten(&twin, n);
    if first.is_empty() {
        return Err(TestError::new(format!("the opening wrote no entry again")));
    }
    let at = twin.io().since(n).position(|s| {
        let (kind, _, off) = s.describe();
        kind == Kind::Write && off.is_some_and(|o| o / u64::from(twin.block()) == first[0])
    });
    Ok(match at {
        Some(at) => at as u64 + 1,
        None => return Err(TestError::new(format!("no write of block {}", first[0]))),
    })
}

/// A write in place of an entry an opening's walk took that fails fails
/// the opening, with the error, and poisons nothing (`open.rs`'s `broke`:
/// done nothing, or poisoning while opening, it would leave the opening
/// waiting for ever or poison a set that is not open). The next opening
/// finds the log as the power loss left it.
#[test]
fn a_failed_write_of_a_walk_fails_the_opening() -> TestResult {
    let at = walks_first_write()?;
    let (mut rig, log) = unconfirmed(1, 1)?;
    rig.power_loss();
    let n = rig.submitted();
    rig.io_mut()
        .inner_mut()
        .place_disk_fault(n + at, PlacedFault::Fail);
    let failed = rig.open(Policy::Report)?;
    assert!(
        matches!(
            failed[..],
            [Event::Failed(WalError(WalErrorEnum::File(
                FileError::Io { .. }
            )))]
        ),
        "{failed:?}"
    );
    let events = rig.open(Policy::Report)?;
    assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
    let (again, report) = TestRig::opened(&events, log.slot())?;
    assert_eq!((report.prefix(), report.held()), (2, false), "{report:?}");
    assert_eq!(must(rig.logs().flushed(again), "flushed")?, 2);
    Ok(())
}

/// Repair op 3 of the log [`held_at_two`] left, as it was sealed.
fn repair_three(rig: &mut TestRig, held: Log) -> TestResult {
    let parent = sum_of(rig, held, 2)?;
    let taken = repair_with(rig, held, (100, 3), 3, parent)?;
    assert_eq!(taken, Ok(()));
    Ok(())
}

/// The operations, after the call that takes the repair [`repair_three`]
/// makes, to the first write in place of the walk that goes on from it.
fn repairs_walk_write() -> TestResult<u64> {
    let (mut twin, held) = held_at_two()?;
    repair_three(&mut twin, held)?;
    let n = twin.submitted();
    let events = twin.settle()?;
    let repaired = Event::Repaired {
        log: held,
        prefix: 5,
    };
    assert_eq!(events, vec![repaired]);
    // The repair's own write was submitted by the call; the walk's
    // writes of ops 4 and 5 again follow.
    let first = twin.io().since(n).position(|s| {
        let (kind, _, off) = s.describe();
        let block = off.map_or(0, |o| o / u64::from(twin.block()));
        kind == Kind::Write && (CHUNKS.0..CHUNKS.1).contains(&block)
    });
    Ok(match first {
        Some(k) => k as u64 + 1,
        None => return Err(TestError::new(format!("the walk wrote nothing again"))),
    })
}

/// A write in place of the walk that goes on from a repair on a ready
/// set poisons the set, as any failed write of a ready set does
/// (`open.rs`'s `broke`): it does not fail it as an opening fails.
#[test]
fn a_failed_write_of_a_repairs_walk_poisons_the_set() -> TestResult {
    let walks = repairs_walk_write()?;
    let (mut rig, held) = held_at_two()?;
    repair_three(&mut rig, held)?;
    let n = rig.submitted();
    rig.io_mut()
        .inner_mut()
        .place_disk_fault(n + walks, PlacedFault::Fail);
    let events = rig.settle()?;
    assert!(
        matches!(
            events[..],
            [
                Event::Poisoned(WalError(WalErrorEnum::File(FileError::Io { .. }))),
                ..
            ]
        ),
        "{events:?}"
    );
    assert!(
        !events.iter().any(|e| matches!(e, Event::Failed(_))),
        "{events:?}"
    );
    Ok(())
}

// From `units/mutants/opening.rs`:
// What an opening reads, writes and syncs, and in which order.

/// The reads of block `block` since the `from`-th operation.
fn reads_of(rig: &TestRig, from: u64, block: u64) -> usize {
    written(rig, from, Kind::Read)
        .iter()
        .filter(|&&b| b == block)
        .count()
}

/// A copy of the header that does not verify is read once more before
/// it is judged (`open.rs`'s `header_done`, its guard on the cursor): a
/// read that fails once is not taken for a header lost, and the opening
/// writes nothing over it.
#[test]
fn a_header_copy_that_does_not_verify_is_read_again() -> TestResult {
    for copy in [0, 1] {
        let (mut rig, log) = closed(3)?;
        let at = place_of(&rig, Part::Header(copy))?;
        flip(&mut rig, at, 100, 3)?;
        let n = rig.submitted();
        let events = rig.open(Policy::Report)?;
        assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
        assert_eq!(TestRig::opened(&events, log.slot())?.1.prefix(), 3);
        assert_eq!(reads_of(&rig, n, at), 2, "copy {copy}");
        let other = place_of(&rig, Part::Header(1 - copy))?;
        assert_eq!(reads_of(&rig, n, other), 1, "copy {copy}");
    }
    Ok(())
}

// From `units/reopen.rs`:
// Opening (contract C7, C13): a restart reads only what the table names,
// finds everything reported flushed, takes nothing beyond the target or
// beyond a truncation, and holds a log whose table promises more than
// the disk gives.

#[test]
fn a_closed_pool_opens_with_every_log_whole() -> TestResult {
    let (mut rig, a) = TestRig::with_log()?;
    let b = rig.add(8)?;
    for fill in 1..=3 {
        let _: u64 = rig.append(a, 5000, fill)?;
    }
    let _: u64 = rig.append(b, 100, 9)?;
    assert_eq!(
        rig.call(|logs, io, x| logs.set_record(io, x, a, b"view 3")),
        Ok(())
    );
    let _: Vec<Event> = rig.settle()?;
    let events = rig.reopen(Policy::Report)?;
    assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
    let (a2, report) = TestRig::opened(&events, a.slot())?;
    assert_eq!((report.first(), report.prefix()), (1, 3));
    assert_eq!(
        (report.flushed(), report.target()),
        (3, 3),
        "a close confirms"
    );
    assert!(!report.held() && report.missing().is_none() && report.unjudged().is_none());
    assert_eq!(
        (report.table(), report.record()),
        (Copies::Two, Copies::Two)
    );
    assert_eq!(rig.logs().record(a2), Ok(&b"view 3"[..]));
    assert_eq!(
        (rig.logs().last(a2), rig.logs().flushed(a2)),
        (Ok(3), Ok(3))
    );
    let (b2, other) = TestRig::opened(&events, b.slot())?;
    assert_eq!((other.prefix(), other.held()), (1, false));
    // The old handles are stale; the logs go on where they ended.
    assert_eq!(rig.logs().last(a), Err(RefusedError::stale()));
    assert_eq!(rig.append(a2, 100, 4)?, 4);
    assert_eq!(rig.append(b2, 100, 4)?, 2);
    let after = rig.settle()?;
    assert!(
        after.contains(&Event::Flushed { log: a2, op: 4 }),
        "{after:?}"
    );
    Ok(())
}

#[test]
fn what_was_reported_flushed_is_found_after_a_power_loss() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    for fill in 1..=5 {
        let _: u64 = rig.append(log, 2 * BLOCK, fill)?;
        let _: Vec<Event> = rig.settle()?;
    }
    assert_eq!(rig.logs().flushed(log), Ok(5));
    // Two more are in flight when power is lost.
    assert_eq!(rig.append(log, 100, 6)?, 6);
    assert_eq!(rig.append(log, 100, 7)?, 7);
    assert_eq!(rig.io().outstanding(), 2, "both writes in flight");
    rig.power_loss();
    let events = rig.open(Policy::Report)?;
    let (again, report) = TestRig::opened(&events, log.slot())?;
    // Ops 6 and 7 were written after the last table block, which shows op
    // 5 flushed and confirmed: nothing beyond it is read, and the log
    // ends there, whole.
    assert_eq!(
        (report.flushed(), report.target(), report.prefix()),
        (5, 5, 5),
        "{report:?}"
    );
    assert!(!report.held(), "{report:?}");
    assert_eq!((report.missing(), report.unjudged()), (None, None));
    assert_eq!(
        (rig.logs().last(again), rig.logs().flushed(again)),
        (Ok(5), Ok(5))
    );
    Ok(())
}

#[test]
fn a_path_with_no_file_is_refused() -> TestResult {
    let mut rig = TestRig::new(TestRig::sizes())?;
    must(
        rig.call(|logs, io, x| logs.open(io, x, "/nothing", Policy::Report)),
        "open",
    )?;
    let events = rig.settle()?;
    let missing = Event::Failed(WalError::file(FileError::NotFound));
    assert_eq!(events, vec![missing]);
    // The set is empty again, and makes a pool.
    must(
        rig.call(|logs, io, x| logs.create(io, x, "/pool")),
        "create",
    )?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    Ok(())
}

#[test]
fn a_file_that_is_no_pool_is_refused() -> TestResult {
    // A creation cut short by the process's end: the file is there, with
    // what was written of it, and no header, which is written last (C4).
    let mut rig = TestRig::new(TestRig::sizes())?;
    must(
        rig.call(|logs, io, x| logs.create(io, x, "/pool")),
        "create",
    )?;
    for _ in 0..100 {
        if rig.count(0, Kind::Write) > 0 {
            break;
        }
        rig.turn()?;
    }
    assert!(
        rig.count(0, Kind::Write) > 0,
        "nothing of the pool was written"
    );
    // The header is written after the first sync of the file, and none
    // has been asked.
    assert_eq!(rig.count(0, Kind::Sync), 0);
    rig.io_mut().inner_mut().process_exit();
    rig.io_mut().lost();
    rig.call(|logs, _, x| logs.lost(x));
    rig.events_mut().clear();
    let events = rig.open(Policy::Report)?;
    assert_eq!(events, vec![Event::Failed(WalError::not_a_pool())]);
    // The set is empty again, and makes a pool elsewhere.
    must(
        rig.call(|logs, io, x| logs.create(io, x, "/pool-2")),
        "create",
    )?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    Ok(())
}

// From `units/review/opening.rs`:
// The review's findings on opening: reads that fail once, the pass that
// writes again what it read, syncs that fail, an unreadable block next
// to an intact entry, nothing read beyond the target, and the set's own
// events not taken.

/// R2: one transient read error on a table block copy holds every log of it.
#[test]
#[expect(
    clippy::let_underscore_untyped,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
fn r2_one_failed_read_of_a_table_copy_holds_the_logs() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    let _ = rig.append(log, 100, 1)?;
    let _ = rig.settle()?;
    let _ = close_settled(&mut rig)?;
    let n = rig.io().submitted();
    // open, header 0, header 1, table copy 0
    rig.io_mut()
        .inner_mut()
        .place_disk_fault(n + 4, PlacedFault::Fail);
    let events = rig.open(Policy::Report)?;
    let s = rig.io().at(n + 3).map(|s| s.describe());
    eprintln!("R2 faulted op: {s:?}");
    // The fault fell on the read of table copy 0, block 1.
    let faulted = s.map(|(kind, _, off)| (kind, off));
    assert_eq!(faulted, Some((Kind::Read, Some(u64::from(BLOCK)))));
    assert_eq!(
        rig.io_mut().inner_mut().disk_fault_counters().placed_fail(),
        1
    );
    let (_, report) = TestRig::opened(&events, 0)?;
    eprintln!("R2: {report:?}");
    assert!(
        !report.held() && report.table() == Copies::Two,
        "{report:?}"
    );
    Ok(())
}

/// R5b: a failed sync of opening's barrier, which marks the holds and
/// confirms: the opening fails, reporting nothing `Poisoned`, and the
/// next finds the log whole.
#[test]
fn r5b_a_failed_barrier_sync_while_opening_fails_it_and_poisons_nothing() -> TestResult {
    a_failed_sync_while_opening(1)?;
    Ok(())
}
