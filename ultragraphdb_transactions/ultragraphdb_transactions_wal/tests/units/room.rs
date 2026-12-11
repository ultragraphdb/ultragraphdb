// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The backend short of room (the outcome table's row "`Full` … tries
//! again"): an operation the set has taken and the backend has no room
//! for now is kept, tried again from the next `poll`, and completes. No
//! call of its user's is needed, and none is refused for it.

use super::probe::try_append;
use super::rig::{BLOCK, Rig, opened, sizes};
use longshore_file::check::{Kind, must};
use ultragraphdb_transactions_wal::{Event, Log, LogClass, Policy, RefusedError, WalSizes};

/// A set with one log, and how many operations it has submitted.
fn ready() -> (Rig, Log, u64) {
    let (rig, log) = Rig::with_log();
    let from = rig.submitted();
    (rig, log, from)
}

#[test]
fn an_append_the_backend_has_no_room_for_is_written_when_it_has() {
    let (mut rig, log, from) = ready();
    rig.io.set_room(Some(0));
    // Taken: its op is the log's last, though nothing was submitted.
    assert_eq!(rig.append(log, 100, 1), 1);
    assert_eq!((rig.io.outstanding(), rig.io.refused()), (0, 1));
    assert_eq!(rig.logs.last(log), Ok(1));
    assert!(rig.logs.poll_due(), "something waits for room");
    // Still none: a poll changes nothing, and nothing is lost.
    rig.logs.poll(&mut rig.io, &mut rig.x);
    assert_eq!((rig.io.outstanding(), rig.io.refused()), (0, 2));
    rig.io.set_room(None);
    rig.logs.poll(&mut rig.io, &mut rig.x);
    assert_eq!(rig.io.outstanding(), 1, "submitted by the poll");
    assert_eq!(rig.count(from, Kind::WriteSpans), 1);
    rig.drive();
    let flushed = [Event::Landed { log, op: 1 }, Event::Flushed { log, op: 1 }];
    assert_eq!(rig.drain(), flushed);
}

#[test]
fn a_barriers_table_write_and_its_sync_wait_for_room() {
    let (mut rig, log, from) = ready();
    let _: u64 = rig.append(log, 100, 1);
    // The entry lands; the set has not been polled, so no barrier yet.
    rig.land_together();
    assert_eq!(rig.count(from, Kind::Write), 0);
    // The barrier starts with no room for its table block.
    rig.io.set_room(Some(0));
    rig.logs.poll(&mut rig.io, &mut rig.x);
    assert_eq!((rig.io.outstanding(), rig.io.refused()), (0, 1));
    assert_eq!(rig.count(from, Kind::Write), 0);
    // Room for the table block and no more: its sync waits in turn.
    rig.io.set_room(Some(1));
    rig.logs.poll(&mut rig.io, &mut rig.x);
    assert_eq!(rig.count(from, Kind::Write), 1, "the table block");
    rig.land_together();
    assert_eq!((rig.count(from, Kind::Sync), rig.io.outstanding()), (0, 0));
    assert_eq!(rig.io.refused(), 2, "the sync found no room");
    assert_eq!(rig.logs.flushed(log), Ok(0));
    rig.io.set_room(None);
    rig.logs.poll(&mut rig.io, &mut rig.x);
    assert_eq!(rig.count(from, Kind::Sync), 1);
    rig.drive();
    let flushed = [Event::Landed { log, op: 1 }, Event::Flushed { log, op: 1 }];
    assert_eq!(rig.drain(), flushed);
    assert_eq!(rig.logs.flushed(log), Ok(1));
}

// The plan gives the pool an operation for each entry write and each
// read in flight, a record write a log and a barrier's table writes
// (C2). With all of those in flight at once none finds the file set
// full: each bound its user meets is its own, `with_writes` and
// `with_reads`, and never another's.
#[test]
fn everything_the_plan_names_is_in_flight_at_once() {
    let class = LogClass::new(4, 2 * BLOCK, 6 * u64::from(BLOCK));
    let planned = WalSizes::new(8 * u64::from(BLOCK), 8)
        .with_class(class)
        .with_writes(2)
        .with_reads(4);
    let mut rig = Rig::new(planned);
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    let logs = [7, 8, 9, 10].map(|identity| rig.add(identity));
    let _: u64 = rig.append(logs[0], 100, 1);
    let _: Vec<Event> = rig.settle();
    let from = rig.submitted();
    // A barrier's table write, for a change of the last log.
    must(
        rig.logs.truncate(&mut rig.io, &mut rig.x, logs[3], 0),
        "truncate",
    );
    rig.logs.poll(&mut rig.io, &mut rig.x);
    assert_eq!(rig.count(from, Kind::Write), 1, "the table block");
    // Two entry writes, which are all the writes planned.
    let _: u64 = rig.append(logs[0], 100, 2);
    let _: u64 = rig.append(logs[1], 100, 3);
    assert_eq!(try_append(&mut rig, logs[2], 4), Err(RefusedError::busy()));
    // Four reads, which are all the reads planned.
    let (into, _) = rig.entry(100, 0);
    let range = (into, 0, BLOCK);
    for _ in 0..4 {
        must(
            rig.logs.read(&mut rig.io, &mut rig.x, logs[0], 1, range),
            "read",
        );
    }
    let fifth = rig.logs.read(&mut rig.io, &mut rig.x, logs[0], 1, range);
    assert_eq!(fifth, Err(RefusedError::busy()));
    // A record of every log.
    for log in logs {
        must(
            rig.logs.set_record(&mut rig.io, &mut rig.x, log, b"a word"),
            "record",
        );
    }
    assert_eq!(rig.io.outstanding(), 1 + 2 + 4 + 4);
    let events = rig.settle();
    let count = |wanted: fn(&Event) -> bool| events.iter().filter(|e| wanted(e)).count();
    assert_eq!(
        count(|e| matches!(
            e,
            Event::Read {
                result: Ok(100),
                ..
            }
        )),
        4
    );
    assert_eq!(count(|e| matches!(e, Event::RecordSet { .. })), 4);
    assert_eq!(count(|e| matches!(e, Event::Truncated { .. })), 1);
    assert_eq!(
        (rig.logs.flushed(logs[0]), rig.logs.flushed(logs[1])),
        (Ok(2), Ok(1))
    );
    let _: bool = must(rig.x.release(into), "release");
}

// The same of a pool's creation and of an opening, whose every step is
// the set's own: with room for one operation at a time, and none at all
// every other turn, both come through.
#[test]
fn a_pool_is_made_and_opened_with_room_for_one_operation_a_turn() {
    let mut rig = Rig::new(sizes());
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    let squeeze = |set: &mut Rig| {
        let mut events = Vec::new();
        for turn in 0..10_000u32 {
            set.io.set_room(Some(turn % 2));
            set.turn();
            events.append(&mut set.drain());
            let done = [Event::Ready, Event::Closed];
            if events.last().is_some_and(|e| done.contains(e)) {
                break;
            }
        }
        set.io.set_room(None);
        events
    };
    assert_eq!(squeeze(&mut rig), vec![Event::Ready]);
    assert!(rig.io.refused() > 0);
    let log = rig.add(7);
    let _: u64 = rig.append(log, 100, 1);
    let _: Vec<Event> = rig.settle();
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    assert_eq!(squeeze(&mut rig), vec![Event::Closed]);
    let refused = rig.io.refused();
    must(
        rig.logs
            .open(&mut rig.io, &mut rig.x, "/pool", Policy::Report),
        "open",
    );
    let events = squeeze(&mut rig);
    assert!(rig.io.refused() > refused);
    let (again, report) = opened(&events, 0);
    assert_eq!((report.prefix(), report.held()), (1, false));
    assert_eq!(events.last(), Some(&Event::Ready));
    assert_eq!(rig.logs.flushed(again), Ok(1));
}
