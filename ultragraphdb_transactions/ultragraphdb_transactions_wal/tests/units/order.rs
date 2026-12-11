// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The order `next_event` gives events in (contract C12), each case the
//! whole list and nothing else: the set's own, then the reads', then
//! each log's, a `Landed` before its `Flushed`; and `Poisoned` after what
//! the logs had to report, before what was dropped.

use super::rig::{BLOCK, Rig, opened, sizes};

use longshore_common::sim::DiskFaults;
use longshore_file::FileError;
use longshore_file::check::must;
use ultragraphdb_transactions_wal::WalErrorEnum;
use ultragraphdb_transactions_wal::{Event, Policy, WalError};

#[test]
fn reads_come_before_the_logs_and_landed_before_flushed() {
    let (mut rig, a) = Rig::with_log();
    let b = rig.add(8);
    let _: u64 = rig.append(a, 100, 1);
    let _: Vec<Event> = rig.settle();
    // Nothing is taken from here on. The second log has something to
    // report first: an entry landed and flushed.
    let _: u64 = rig.append(b, 100, 2);
    rig.drive();
    // Then the first: an append, a read of an entry that a trim takes
    // away while the read is in flight, and a record.
    let _: u64 = rig.append(a, 100, 3);
    let (extent, _) = rig.entry(100, 0);
    let into = (extent, 0, BLOCK);
    must(rig.logs.read(&mut rig.io, &mut rig.x, a, 1, into), "read");
    must(rig.logs.trim(&mut rig.io, &mut rig.x, a, 1), "trim");
    must(
        rig.logs.set_record(&mut rig.io, &mut rig.x, a, b"a word"),
        "record",
    );
    rig.drive();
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
    assert_eq!(rig.settle(), vec![]);
    let _: bool = must(rig.x.release(extent), "release");
}

/// A sync that fails, whatever it covers.
fn failing_syncs(rig: &mut Rig) {
    let faults = DiskFaults::NONE.with_sync_fail(1_000_000);
    rig.io.inner_mut().set_disk_faults(faults);
}

// What a log had to report when the set was poisoned comes first: its
// user is told what landed before being told that nothing more will be
// flushed. What was dropped comes after.
#[test]
fn poisoned_comes_after_what_the_logs_had_to_report_and_before_dropped() {
    let (mut rig, log) = Rig::with_log();
    let _: u64 = rig.append(log, 100, 1);
    let _: Vec<Event> = rig.settle();
    failing_syncs(&mut rig);
    let _: u64 = rig.append(log, 100, 2);
    let (extent, _) = rig.entry(100, 0);
    let into = (extent, 0, BLOCK);
    must(rig.logs.read(&mut rig.io, &mut rig.x, log, 1, into), "read");
    rig.drive();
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
    let _: bool = must(rig.x.release(extent), "release");
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    assert_eq!(rig.settle(), vec![Event::Closed]);
}

// Two events of the set itself wait at once when a pool's `Ready` was
// not taken before the set was poisoned: both are kept, in order. A
// change that had completed is its log's last word, after `Dropped`.
#[test]
fn a_ready_not_taken_and_a_poisoning_are_both_reported() {
    let mut rig = Rig::new(sizes());
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    rig.drive();
    let log = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 7), "add");
    rig.drive();
    failing_syncs(&mut rig);
    let (extent, spans) = rig.entry(100, 1);
    let appended = rig.logs.append(&mut rig.io, &mut rig.x, log, &spans);
    assert_eq!(appended, Ok(1));
    let _: bool = must(rig.x.release(extent), "release");
    rig.drive();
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
}

// An opening reports every log, in the order of their slots, and then
// that the set is ready.
#[test]
fn an_opening_reports_each_log_and_then_ready() {
    let (mut rig, a) = Rig::with_log();
    let b = rig.add(8);
    let _: u64 = rig.append(b, 100, 1);
    let _: Vec<Event> = rig.settle();
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    assert_eq!(rig.settle(), vec![Event::Closed]);
    must(
        rig.logs
            .open(&mut rig.io, &mut rig.x, "/pool", Policy::Report),
        "open",
    );
    rig.drive();
    let events = rig.drain();
    let (first, _) = opened(&events, a.slot());
    let (second, report) = opened(&events, b.slot());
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
}
