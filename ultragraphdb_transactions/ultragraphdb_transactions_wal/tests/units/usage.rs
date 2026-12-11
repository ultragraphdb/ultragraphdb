// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! `usage()`: each field against what its doc says it counts.

use super::probe::{TABLE_AT, closed, flip};
use super::rig::{BLOCK, Rig, opened, sizes};
use longshore_file::check::{Kind, must};
use ultragraphdb_transactions_wal::{Event, Policy, RefusedError};

// A slot holds a log from the call that adds it, and while the log is
// held.
#[test]
fn logs_counts_a_log_being_added_and_a_held_one() {
    let mut rig = Rig::new(sizes());
    assert_eq!(rig.logs.usage().logs(), 0);
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    assert_eq!(rig.logs.usage().logs(), 0);
    let a = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 7), "add");
    assert_eq!(rig.logs.usage().logs(), 1, "added, and not yet reported");
    assert_eq!(rig.settle(), vec![Event::Added { log: a }]);
    let b = rig.add(8);
    assert_eq!(rig.logs.usage().logs(), 2);
    must(rig.logs.remove(&mut rig.io, &mut rig.x, b), "remove");
    assert_eq!(rig.logs.usage().logs(), 2, "its slot is its own until then");
    assert_eq!(rig.settle(), vec![Event::Removed { log: b }]);
    assert_eq!(rig.logs.usage().logs(), 1);
    // One copy of the table block lost: the log is held, and is a log.
    let (mut held, log) = closed(1);
    assert_eq!(held.logs.usage().logs(), 0, "a set with no pool");
    flip(&mut held, TABLE_AT[0], 200, 5);
    let events = held.open(Policy::Report);
    let (_, report) = opened(&events, log.slot());
    assert!(report.held(), "{report:?}");
    assert_eq!(held.logs.usage().logs(), 1);
}

#[test]
fn reads_counts_those_in_flight_and_those_waiting_to_be_reported() {
    let (mut rig, log) = Rig::with_log();
    let _: u64 = rig.append(log, 100, 1);
    let _: Vec<Event> = rig.settle();
    let (extent, _) = rig.entry(100, 0);
    let into = (extent, 0, BLOCK);
    assert_eq!(rig.logs.usage().reads(), 0);
    assert_eq!(rig.logs.read(&mut rig.io, &mut rig.x, log, 1, into), Ok(()));
    assert_eq!(rig.logs.usage().reads(), 1, "in flight");
    rig.drive();
    assert_eq!(rig.logs.usage().reads(), 1, "done, and not yet reported");
    assert_eq!(rig.logs.read(&mut rig.io, &mut rig.x, log, 1, into), Ok(()));
    assert_eq!(rig.logs.usage().reads(), 2, "one of each");
    let read = Event::Read {
        log,
        op: 1,
        result: Ok(100),
    };
    assert_eq!(rig.drain(), [read]);
    assert_eq!(rig.logs.usage().reads(), 1);
    assert_eq!(rig.settle(), [read]);
    assert_eq!(rig.logs.usage().reads(), 0);
    // The count is what the bound of `with_reads` is held against.
    for _ in 0..4 {
        assert_eq!(rig.logs.read(&mut rig.io, &mut rig.x, log, 1, into), Ok(()));
    }
    assert_eq!(rig.logs.usage().reads(), 4);
    assert_eq!(
        rig.logs.read(&mut rig.io, &mut rig.x, log, 1, into),
        Err(RefusedError::busy())
    );
    let _: Vec<Event> = rig.settle();
    let _: bool = must(rig.x.release(extent), "release");
}

#[test]
fn writes_counts_entry_writes_in_flight_and_the_fill_of_a_new_pool() {
    let mut rig = Rig::new(sizes());
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    // The pool is written through with zeros, as many writes in flight
    // as `with_writes` gives entries: 64 by default.
    let mut most = 0;
    while rig.io.outstanding() > 0 {
        most = most.max(rig.logs.usage().writes());
        rig.turn();
    }
    // 72 blocks, sixteen a write.
    assert_eq!(most, 5);
    assert_eq!(rig.settle(), vec![Event::Ready]);
    assert_eq!(rig.logs.usage().writes(), 0);
    let log = rig.add(7);
    let _: u64 = rig.append(log, 100, 1);
    let _: u64 = rig.append(log, 100, 2);
    assert_eq!(rig.logs.usage().writes(), 2);
    let _: Vec<Event> = rig.settle();
    assert_eq!(rig.logs.usage().writes(), 0);
}

// A dropped chunk is not free until the barrier that wrote its log's
// entry without it has completed.
#[test]
fn chunks_free_counts_the_chunks_a_log_can_take() {
    let (mut rig, log) = Rig::with_log();
    assert_eq!(rig.logs.usage().chunks_free(), 8);
    let _: u64 = rig.append(log, 100, 1);
    assert_eq!(rig.logs.usage().chunks_free(), 7);
    let _: Vec<Event> = rig.settle();
    must(rig.logs.trim(&mut rig.io, &mut rig.x, log, 1), "trim");
    assert_eq!(rig.logs.usage().chunks_free(), 7, "dropped, and not free");
    assert_eq!(rig.settle(), vec![Event::Trimmed { log }]);
    assert_eq!(rig.logs.usage().chunks_free(), 8);
}

// The count starts with the pool's creation or its opening: it is not
// the barrier's number, which goes on from what the disk holds.
#[test]
fn barriers_counts_those_completed_since_the_pool_was_created_or_opened() {
    let mut rig = Rig::new(sizes());
    assert_eq!(rig.logs.usage().barriers(), 0);
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    assert_eq!(rig.logs.usage().barriers(), 0, "creating runs none");
    let made = rig.submitted();
    let log = rig.add(7);
    assert_eq!(rig.logs.usage().barriers(), 1, "the one that added the log");
    for fill in 1..=5 {
        let _: u64 = rig.append(log, 100, fill);
        let _: Vec<Event> = rig.settle();
    }
    // Each is one sync of the pool: the one that added the log, and for
    // each entry flushed alone the one that flushes it and the one that
    // confirms it (C6): 1 + 2 × 5.
    assert_eq!(rig.logs.usage().barriers(), 11);
    assert_eq!(rig.count(made, Kind::Sync), 11);
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    assert_eq!(rig.settle(), vec![Event::Closed]);
    assert_eq!(rig.logs.usage().barriers(), 0, "a set with no pool");
    // A pool closed whole opens with nothing to mark or confirm.
    let events = rig.open(Policy::Report);
    let (again, report) = opened(&events, 0);
    assert_eq!((report.prefix(), report.held()), (5, false));
    assert_eq!(rig.logs.usage().barriers(), 0, "opened, and none run yet");
    let reopened = rig.submitted();
    let _: u64 = rig.append(again, 100, 6);
    let _: Vec<Event> = rig.settle();
    // The entry's barrier, and the one that confirms it.
    assert_eq!(rig.logs.usage().barriers(), 2);
    assert_eq!(rig.count(reopened, Kind::Sync), 2);
}

// With durable writes a barrier is its table writes alone.
#[test]
fn a_barrier_of_durable_writes_is_counted_and_syncs_nothing() {
    let mut rig = Rig::new(sizes().with_durable_writes(true));
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    let made = rig.submitted();
    let log = rig.add(7);
    let _: u64 = rig.append(log, 100, 1);
    let _: Vec<Event> = rig.settle();
    // The one that added the log, and the one that flushes the entry:
    // written with `flushed` at its target, it needs none to confirm it
    // (C6).
    assert_eq!(rig.logs.usage().barriers(), 2);
    assert_eq!(rig.count(made, Kind::Sync), 0);
    // Each barrier is its table block's write alone.
    assert_eq!(rig.count(made, Kind::Write), 2);
}
