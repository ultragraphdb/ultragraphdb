// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The tests of what the set reports (`src/types/logs/logs_events.rs`, contract C12).

use crate::utils_test::must::must;
use crate::utils_test::probe::{CHUNKS, fill, written};
use crate::utils_test::read_back::read;
use crate::utils_test::review::{close, unconfirmed, unconfirmed_of};
use longshore_common::io::{Completion, Io, Token};
use longshore_common::io::extents::Extent;
use longshore_common::sim::{DiskFaults, PlacedFault};
use longshore_file::{FileError, Span};
use longshore_file::check::Kind;
use ultragraphdb_tool_bdd::{Context, TestError, TestResult};
use ultragraphdb_transactions_wal::{Copies, Event, Format, Log, LogClass, Plain, Policy, RefusedError, TestRig, WalError, WalErrorEnum, WalSizes};

// From `units/events.rs`:
// Events (contract C12): every accepted operation reported exactly once
// and as its own, none lost by not being pulled, none of an op its log
// no longer holds; and the edges the first review of this code found.
#[test]
fn nothing_is_reported_of_an_op_a_truncation_took_away() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 100, fill)?;
    }
    // Flushed through op 3, and not yet told.
    rig.drive()?;
    assert_eq!(rig.call(|logs, io, x| logs.truncate(io, x, log, 1)), Ok(()));
    rig.drive()?;
    let _: u64 = rig.append(log, 100, 8)?;
    let _: u64 = rig.append(log, 100, 9)?;
    let events = rig.drain();
    let above = events
        .iter()
        .any(|e| matches!(*e, Event::Landed { op, .. } | Event::Flushed { op, .. } if op > 1));
    assert!(
        !above,
        "ops 2 and 3 are appended again and not landed: {events:?}"
    );
    assert!(events.contains(&Event::Truncated { log }), "{events:?}");
    assert_eq!(rig.logs().flushed(log), Ok(1));
    Ok(())
}

#[test]
fn a_removed_logs_events_are_its_own() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    let _: u64 = rig.append(log, 100, 1)?;
    assert_eq!(
        rig.call(|logs, io, x| logs.set_record(io, x, log, b"last")),
        Ok(())
    );
    assert_eq!(rig.call(|logs, io, x| logs.remove(io, x, log)), Ok(()));
    let busy = rig.call(|logs, io, x| logs.set_record(io, x, log, b"more"));
    assert_eq!(
        busy,
        Err(RefusedError::busy()),
        "a log being removed takes reads alone"
    );
    let events = rig.settle()?;
    assert_eq!(events.last(), Some(&Event::Removed { log }), "{events:?}");
    assert!(events.contains(&Event::RecordSet { log }), "{events:?}");
    let own = events.iter().all(|e| TestRig::log_of(e) == Some(log));
    assert!(
        own,
        "under the handle the operations were asked with: {events:?}"
    );
    // Its slot takes a log again as soon as its removal was told.
    let other = rig.add(8)?;
    assert_eq!(rig.call(|logs, io, x| logs.remove(io, x, other)), Ok(()));
    rig.drive()?;
    assert_eq!(rig.logs_mut().next_event(), Some(Event::Removed { log: other }));
    // Both slots of the class are free, and the two logs take them; a
    // third finds none.
    let nine = must(rig.call(|logs, io, x| logs.add(io, x, 0, 9)), "add")?;
    let ten = must(rig.call(|logs, io, x| logs.add(io, x, 0, 10)), "add")?;
    let mut slots = [nine.slot(), ten.slot()];
    slots.sort_unstable();
    assert_eq!(slots, [0, 1]);
    assert_eq!(
        rig.call(|logs, io, x| logs.add(io, x, 0, 11)),
        Err(RefusedError::full())
    );
    Ok(())
}

#[test]
fn events_not_pulled_are_kept_across_a_close() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    let _: u64 = rig.append(log, 100, 1)?;
    assert_eq!(rig.call(|logs, io, x| logs.truncate(io, x, log, 0)), Ok(()));
    must(rig.call(|logs, io, x| logs.close(io, x)), "close")?;
    rig.drive()?;
    // Nothing was pulled: the pool is not closed over what is to report.
    let waiting = rig.drain();
    assert!(waiting.contains(&Event::Truncated { log }), "{waiting:?}");
    assert!(!waiting.contains(&Event::Closed), "{waiting:?}");
    assert_eq!(rig.settle()?, vec![Event::Closed]);
    Ok(())
}

// From `units/order.rs`:
// The order `next_event` gives events in (contract C12), each case the
// whole list and nothing else: the set's own, then the reads', then
// each log's, a `Landed` before its `Flushed`; and `Poisoned` after what
// the logs had to report, before what was dropped.
#[test]
fn reads_come_before_the_logs_and_landed_before_flushed() -> TestResult {
    let (mut rig, a) = TestRig::with_log()?;
    let b = rig.add(8)?;
    let _: u64 = rig.append(a, 100, 1)?;
    let _: Vec<Event> = rig.settle()?;
    // Nothing is taken from here on. The second log has something to
    // report first: an entry landed and flushed.
    let _: u64 = rig.append(b, 100, 2)?;
    rig.drive()?;
    // Then the first: an append, a read of an entry that a trim takes
    // away while the read is in flight, and a record.
    let _: u64 = rig.append(a, 100, 3)?;
    let (extent, _) = rig.entry(100, 0)?;
    let into = (extent, 0, TestRig::BLOCK);
    must(rig.call(|logs, io, x| logs.read(io, x, a, 1, into)), "read")?;
    must(rig.call(|logs, io, x| logs.trim(io, x, a, 1)), "trim")?;
    must(
        rig.call(|logs, io, x| logs.set_record(io, x, a, b"a word")),
        "record",
    )?;
    rig.drive()?;
    let result = Err(WalError::gone());
    let expected = [
        Event::Read {
            log: a,
            op: 1,
            result,
        },
        // The logs in the order they first had something to report, and
        // of each: landed, flushed, its record, its change.
        Event::Landed { log: b, op: 1 },
        Event::Flushed { log: b, op: 1 },
        Event::Landed { log: a, op: 2 },
        Event::Flushed { log: a, op: 2 },
        Event::RecordSet { log: a },
        Event::Trimmed { log: a },
    ];
    assert_eq!(rig.drain(), expected);
    assert_eq!(rig.settle()?, vec![]);
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    Ok(())
}

/// A sync that fails, whatever it covers.
fn failing_syncs(rig: &mut TestRig) {
    let faults = DiskFaults::NONE.with_sync_fail(1_000_000);
    rig.io_mut().inner_mut().set_disk_faults(faults);
}

// What a log had to report when the set was poisoned comes first: its
// user is told what landed before being told that nothing more will be
// flushed. What was dropped comes after.
#[test]
fn poisoned_comes_after_what_the_logs_had_to_report_and_before_dropped() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    let _: u64 = rig.append(log, 100, 1)?;
    let _: Vec<Event> = rig.settle()?;
    failing_syncs(&mut rig);
    let _: u64 = rig.append(log, 100, 2)?;
    let (extent, _) = rig.entry(100, 0)?;
    let into = (extent, 0, TestRig::BLOCK);
    must(rig.call(|logs, io, x| logs.read(io, x, log, 1, into)), "read")?;
    rig.drive()?;
    let events = rig.drain();
    let read = Event::Read {
        log,
        op: 1,
        result: Ok(100),
    };
    assert!(
        matches!(
            events[..],
            [
                first,
                Event::Landed { log: landed, op: 2 },
                Event::Poisoned(WalError(WalErrorEnum::File(FileError::SyncFailed { .. }))),
                Event::Dropped { log: dropped },
            ] if first == read && landed == log && dropped == log
        ),
        "{events:?}"
    );
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    must(rig.call(|logs, io, x| logs.close(io, x)), "close")?;
    assert_eq!(rig.settle()?, vec![Event::Closed]);
    Ok(())
}

// Two events of the set itself wait at once when a pool's `Ready` was
// not taken before the set was poisoned: both are kept, in order. A
// change that had completed is its log's last word, after `Dropped`.
#[test]
fn a_ready_not_taken_and_a_poisoning_are_both_reported() -> TestResult {
    let mut rig = TestRig::new(TestRig::sizes())?;
    must(rig.call(|logs, io, x| logs.create(io, x, "/pool")), "create")?;
    rig.drive()?;
    let log = must(rig.call(|logs, io, x| logs.add(io, x, 0, 7)), "add")?;
    rig.drive()?;
    failing_syncs(&mut rig);
    let (extent, spans) = rig.entry(100, 1)?;
    let appended = rig.call(|logs, io, x| logs.append(io, x, log, &spans));
    assert_eq!(appended, Ok(1));
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    rig.drive()?;
    let events = rig.drain();
    assert!(
        matches!(
            events[..],
            [
                Event::Ready,
                Event::Landed { log: landed, op: 1 },
                Event::Poisoned(WalError(WalErrorEnum::File(FileError::SyncFailed { .. }))),
                Event::Dropped { log: dropped },
                Event::Added { log: added },
            ] if landed == log && dropped == log && added == log
        ),
        "{events:?}"
    );
    Ok(())
}

// An opening reports every log, in the order of their slots, and then
// that the set is ready.
#[test]
fn an_opening_reports_each_log_and_then_ready() -> TestResult {
    let (mut rig, a) = TestRig::with_log()?;
    let b = rig.add(8)?;
    let _: u64 = rig.append(b, 100, 1)?;
    let _: Vec<Event> = rig.settle()?;
    must(rig.call(|logs, io, x| logs.close(io, x)), "close")?;
    assert_eq!(rig.settle()?, vec![Event::Closed]);
    must(
        rig.call(|logs, io, x| logs.open(io, x, "/pool", Policy::Report)),
        "open",
    )?;
    rig.drive()?;
    let events = rig.drain();
    let (first, _) = TestRig::opened(&events, a.slot())?;
    let (second, report) = TestRig::opened(&events, b.slot())?;
    assert_eq!(report.prefix(), 1);
    assert!(
        matches!(
            events[..],
            [
                Event::Opened { log: one, .. },
                Event::Opened { log: two, .. },
                Event::Ready,
            ] if one == first && two == second
        ),
        "{events:?}"
    );
    Ok(())
}

// From `units/review/opening.rs`:
// The review's findings on opening: reads that fail once, the pass that
// writes again what it read, syncs that fail, an unreadable block next
// to an intact entry, nothing read beyond the target, and the set's own
// events not taken.
/// R13: set events beyond the queue.
#[test]
fn r13_failed_opens_not_pulled() -> TestResult {
    let mut rig = TestRig::new(TestRig::sizes())?;
    must(
        rig.call(|logs, io, x| logs.open(io, x, "/nothing", Policy::Report)),
        "open",
    )?;
    rig.drive()?;
    // Its `Failed` is not taken: the set takes no other pool meanwhile.
    let again = rig.call(|logs, io, x| logs.open(io, x, "/nothing", Policy::Report));
    assert_eq!(
        again,
        Err(ultragraphdb_transactions_wal::RefusedError::busy())
    );
    let events = rig.drain();
    let missing = Event::Failed(WalError::file(FileError::NotFound));
    assert_eq!(events, [missing]);
    must(
        rig.call(|logs, io, x| logs.open(io, x, "/nothing", Policy::Report)),
        "open",
    )?;
    Ok(())
}

// From `units/surface.rs`:
// What the set's calls refuse at once (contract C12): each refusal
// typed, with nothing submitted and nothing held, and the call taken
// once what was wrong is put right.
// W7: every accepted operation reports once. An opening's `Ready` waits
// until every log was reported; a close accepted meanwhile waits for it.
#[test]
fn an_opening_is_reported_though_the_set_is_closed_before_it_was_taken() -> TestResult {
    let mut rig = TestRig::new(TestRig::sizes())?;
    must(rig.call(|logs, io, x| logs.create(io, x, "/pool")), "create")?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    must(rig.call(|logs, io, x| logs.close(io, x)), "close")?;
    assert_eq!(rig.settle()?, vec![Event::Closed]);
    // A pool with no log is opened; nothing is pulled; it is closed.
    must(
        rig.call(|logs, io, x| logs.open(io, x, "/pool", Policy::Report)),
        "open",
    )?;
    rig.drive()?;
    assert_eq!(rig.call(|logs, io, x| logs.close(io, x)), Ok(()));
    rig.drive()?;
    assert_eq!(rig.drain(), vec![Event::Ready], "the opening's own event");
    assert_eq!(rig.settle()?, vec![Event::Closed]);
    // The same of a creation.
    must(
        rig.call(|logs, io, x| logs.create(io, x, "/pool-2")),
        "create",
    )?;
    rig.drive()?;
    assert_eq!(rig.call(|logs, io, x| logs.close(io, x)), Ok(()));
    rig.drive()?;
    assert_eq!(rig.drain(), vec![Event::Ready]);
    assert_eq!(rig.settle()?, vec![Event::Closed]);
    Ok(())
}

// And with logs: each is reported, then `Ready`, then `Closed`.
#[test]
fn a_close_before_an_openings_events_were_taken_loses_none() -> TestResult {
    let (mut rig, a) = TestRig::with_log()?;
    let b = rig.add(8)?;
    let _: u64 = rig.append(a, 100, 1)?;
    let _: Vec<Event> = rig.settle()?;
    must(rig.call(|logs, io, x| logs.close(io, x)), "close")?;
    assert_eq!(rig.settle()?, vec![Event::Closed]);
    must(
        rig.call(|logs, io, x| logs.open(io, x, "/pool", Policy::Report)),
        "open",
    )?;
    rig.drive()?;
    assert_eq!(rig.call(|logs, io, x| logs.close(io, x)), Ok(()));
    rig.drive()?;
    let events = rig.drain();
    let (again_a, _) = TestRig::opened(&events, a.slot())?;
    let (again_b, _) = TestRig::opened(&events, b.slot())?;
    assert!(
        matches!(
            events[..],
            [Event::Opened { log: first, .. }, Event::Opened { log: second, .. }, Event::Ready]
                if first == again_a && second == again_b
        ),
        "{events:?}"
    );
    assert_eq!(rig.settle()?, vec![Event::Closed]);
    Ok(())
}

// One event of the set itself waits at a time: a `Failed` or a `Closed`
// is taken before the set makes or opens a pool again.
#[test]
fn create_and_open_are_refused_while_an_event_of_the_set_waits() -> TestResult {
    let mut rig = TestRig::new(TestRig::sizes())?;
    must(
        rig.call(|logs, io, x| logs.open(io, x, "/nothing", Policy::Report)),
        "open",
    )?;
    rig.drive()?;
    let busy = Err(RefusedError::busy());
    assert_eq!(rig.call(|logs, io, x| logs.create(io, x, "/pool")), busy);
    let opening = rig.call(|logs, io, x| logs.open(io, x, "/pool", Policy::Report));
    assert_eq!(opening, busy);
    let failed = Event::Failed(WalError::file(FileError::NotFound));
    assert_eq!(rig.drain(), vec![failed]);
    must(rig.call(|logs, io, x| logs.create(io, x, "/pool")), "create")?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    // A `Closed` not taken, likewise.
    must(rig.call(|logs, io, x| logs.close(io, x)), "close")?;
    rig.drive()?;
    assert_eq!(rig.call(|logs, io, x| logs.create(io, x, "/pool-2")), busy);
    assert_eq!(rig.drain(), vec![Event::Closed]);
    must(
        rig.call(|logs, io, x| logs.create(io, x, "/pool-2")),
        "create",
    )?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    Ok(())
}
