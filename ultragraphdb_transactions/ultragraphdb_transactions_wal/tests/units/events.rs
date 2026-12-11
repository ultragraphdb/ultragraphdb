// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Events (contract C12): every accepted operation reported exactly once
//! and as its own, none lost by not being pulled, none of an op its log
//! no longer holds; and the edges the first review of this code found.

use super::probe::{CHUNKS, written};
use super::rig::{BLOCK, CHUNK_BLOCKS, Rig, log_of, opened, sizes};
use longshore_file::check::{Kind, must};
use ultragraphdb_transactions_wal::{Event, Policy, RefusedError, WalError};

#[test]
fn nothing_is_reported_of_an_op_a_truncation_took_away() {
    let (mut rig, log) = Rig::with_log();
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 100, fill);
    }
    // Flushed through op 3, and not yet told.
    rig.drive();
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, log, 1), Ok(()));
    rig.drive();
    let _: u64 = rig.append(log, 100, 8);
    let _: u64 = rig.append(log, 100, 9);
    let events = rig.drain();
    let above = events
        .iter()
        .any(|e| matches!(*e, Event::Landed { op, .. } | Event::Flushed { op, .. } if op > 1));
    assert!(
        !above,
        "ops 2 and 3 are appended again and not landed: {events:?}"
    );
    assert!(events.contains(&Event::Truncated { log }), "{events:?}");
    assert_eq!(rig.logs.flushed(log), Ok(1));
}

#[test]
fn a_removed_logs_events_are_its_own() {
    let (mut rig, log) = Rig::with_log();
    let _: u64 = rig.append(log, 100, 1);
    assert_eq!(
        rig.logs.set_record(&mut rig.io, &mut rig.x, log, b"last"),
        Ok(())
    );
    assert_eq!(rig.logs.remove(&mut rig.io, &mut rig.x, log), Ok(()));
    let busy = rig.logs.set_record(&mut rig.io, &mut rig.x, log, b"more");
    assert_eq!(
        busy,
        Err(RefusedError::busy()),
        "a log being removed takes reads alone"
    );
    let events = rig.settle();
    assert_eq!(events.last(), Some(&Event::Removed { log }), "{events:?}");
    assert!(events.contains(&Event::RecordSet { log }), "{events:?}");
    let own = events.iter().all(|e| log_of(e) == Some(log));
    assert!(
        own,
        "under the handle the operations were asked with: {events:?}"
    );
    // Its slot takes a log again as soon as its removal was told.
    let other = rig.add(8);
    assert_eq!(rig.logs.remove(&mut rig.io, &mut rig.x, other), Ok(()));
    rig.drive();
    assert_eq!(rig.logs.next_event(), Some(Event::Removed { log: other }));
    // Both slots of the class are free, and the two logs take them; a
    // third finds none.
    let nine = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 9), "add");
    let ten = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 10), "add");
    let mut slots = [nine.slot(), ten.slot()];
    slots.sort_unstable();
    assert_eq!(slots, [0, 1]);
    assert_eq!(
        rig.logs.add(&mut rig.io, &mut rig.x, 0, 11),
        Err(RefusedError::full())
    );
}

#[test]
fn events_not_pulled_are_kept_across_a_close() {
    let (mut rig, log) = Rig::with_log();
    let _: u64 = rig.append(log, 100, 1);
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, log, 0), Ok(()));
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    rig.drive();
    // Nothing was pulled: the pool is not closed over what is to report.
    let waiting = rig.drain();
    assert!(waiting.contains(&Event::Truncated { log }), "{waiting:?}");
    assert!(!waiting.contains(&Event::Closed), "{waiting:?}");
    assert_eq!(rig.settle(), vec![Event::Closed]);
}

#[test]
fn a_read_is_refused_while_as_many_wait_to_be_told() {
    let (mut rig, log) = Rig::with_log();
    let _: u64 = rig.append(log, 100, 1);
    let _: Vec<Event> = rig.settle();
    let (extent, _) = rig.entry(100, 0);
    let into = (extent, 0, BLOCK);
    // Four reads are planned; none of their events is taken.
    for _ in 0..4 {
        assert_eq!(rig.logs.read(&mut rig.io, &mut rig.x, log, 1, into), Ok(()));
        rig.drive();
    }
    assert_eq!(
        rig.logs.read(&mut rig.io, &mut rig.x, log, 1, into),
        Err(RefusedError::busy())
    );
    let events = rig.drain();
    let read = Event::Read {
        log,
        op: 1,
        result: Ok(100),
    };
    assert_eq!(events, [read; 4]);
    assert_eq!(rig.logs.read(&mut rig.io, &mut rig.x, log, 1, into), Ok(()));
    let _: Vec<Event> = rig.settle();
    let _: bool = must(rig.x.release(extent), "release");
}

#[test]
fn the_last_op_is_never_the_highest_number() {
    let (mut rig, log) = Rig::with_log();
    let top = u64::MAX;
    assert_eq!(
        rig.logs.truncate(&mut rig.io, &mut rig.x, log, top),
        Err(RefusedError::range())
    );
    assert_eq!(
        rig.logs.reset(&mut rig.io, &mut rig.x, log, top, 1),
        Err(RefusedError::range())
    );
    assert_eq!(
        rig.logs.reset(&mut rig.io, &mut rig.x, log, top - 1, 1),
        Err(RefusedError::range())
    );
    assert_eq!(
        rig.logs.reset(&mut rig.io, &mut rig.x, log, top - 2, 1),
        Ok(())
    );
    assert_eq!(rig.settle(), vec![Event::Reset { log }]);
    assert_eq!(rig.append(log, 100, 1), top - 1);
    let (extent, spans) = rig.entry(100, 2);
    assert_eq!(
        rig.logs.append(&mut rig.io, &mut rig.x, log, &spans),
        Err(RefusedError::full())
    );
    let _: bool = must(rig.x.release(extent), "release");
    let _: Vec<Event> = rig.settle();
    // Its entry in the table verifies with ops at the edge.
    assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, log, top - 1), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Trimmed { log }]);
    let events = rig.reopen(Policy::Report);
    let (_, report) = opened(&events, log.slot());
    assert_eq!(
        (report.first(), report.prefix(), report.held()),
        (top, top - 1, false)
    );
}

#[test]
fn durable_writes_need_no_sync_and_leave_no_tail_unjudged() {
    let mut rig = Rig::new(sizes().with_durable_writes(true));
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    let log = rig.add(7);
    let from = rig.submitted();
    let _: u64 = rig.append(log, 100, 1);
    let _: u64 = rig.append(log, 100, 2);
    let events = rig.settle();
    assert!(
        events.contains(&Event::Flushed { log, op: 2 }),
        "{events:?}"
    );
    assert_eq!(
        rig.count(from, Kind::Sync),
        0,
        "each write is durable when it completes"
    );
    rig.power_loss();
    let opened_again = rig.open(Policy::Report);
    let (_, report) = opened(&opened_again, log.slot());
    assert_eq!(
        (report.flushed(), report.target(), report.prefix()),
        (2, 2, 2)
    );
    assert!(!report.held());
}

#[test]
fn an_entry_that_does_not_fit_its_chunks_end_opens_the_next() {
    let (mut rig, log) = Rig::with_log();
    // A chunk of eight blocks: three entries of two, one of one, and the
    // next of two does not fit the block that is left.
    let sizes = [2 * BLOCK, 2 * BLOCK, 2 * BLOCK, 100, 2 * BLOCK];
    let from = rig.submitted();
    for (fill, size) in (1..).zip(sizes) {
        let _: u64 = rig.append(log, size, fill);
        let _: Vec<Event> = rig.settle();
    }
    // Ops 1 to 4 at blocks 0, 2, 4 and 6 of the log's first chunk; op 5
    // at the start of another, the first chunk's last block left dead.
    let blocks = u64::from(CHUNK_BLOCKS);
    let at: Vec<(u64, u64)> = written(&rig, from, Kind::WriteSpans)
        .iter()
        .map(|b| ((b - CHUNKS.0) / blocks, (b - CHUNKS.0) % blocks))
        .collect();
    let offsets: Vec<u64> = at.iter().map(|a| a.1).collect();
    assert_eq!(offsets, [0, 2, 4, 6, 0], "{at:?}");
    assert!(at[..4].iter().all(|a| a.0 == at[0].0), "{at:?}");
    assert_ne!(at[4].0, at[0].0, "{at:?}");
    let events = rig.reopen(Policy::Report);
    let (again, report) = opened(&events, log.slot());
    assert_eq!((report.prefix(), report.held()), (5, false));
    let (extent, _) = rig.entry(100, 0);
    for (op, size) in (1..).zip(sizes) {
        let into = (extent, 0, 2 * BLOCK);
        assert_eq!(
            rig.logs.read(&mut rig.io, &mut rig.x, again, op, into),
            Ok(())
        );
        let result = Ok(size);
        let read = Event::Read {
            log: again,
            op,
            result,
        };
        assert_eq!(rig.settle(), [read], "op {op}");
    }
    let _: bool = must(rig.x.release(extent), "release");
}

#[test]
fn a_read_of_an_entry_its_log_dropped_meanwhile_is_gone() {
    let (mut rig, log) = Rig::with_log();
    let _: u64 = rig.append(log, 100, 1);
    let _: u64 = rig.append(log, 100, 2);
    let _: Vec<Event> = rig.settle();
    let (extent, _) = rig.entry(100, 0);
    assert_eq!(
        rig.logs
            .read(&mut rig.io, &mut rig.x, log, 2, (extent, 0, BLOCK)),
        Ok(())
    );
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, log, 1), Ok(()));
    let events = rig.settle();
    let gone = Event::Read {
        log,
        op: 2,
        result: Err(WalError::gone()),
    };
    // The read first (C12: the reads' events before the logs'), once.
    assert_eq!(events, [gone, Event::Truncated { log }]);
    let _: bool = must(rig.x.release(extent), "release");
}

#[test]
fn a_log_trimmed_through_its_last_op_goes_on_in_a_new_chunk() {
    let (mut rig, log) = Rig::with_log();
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 100, fill);
    }
    let _: Vec<Event> = rig.settle();
    assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, log, 3), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Trimmed { log }]);
    assert_eq!(
        (rig.logs.beginning(log), rig.logs.last(log)),
        (Ok(4), Ok(3))
    );
    // It owns no chunk: every one is free once the trim's barrier is done.
    assert_eq!(rig.logs.usage().chunks_free(), 8);
    let from = rig.submitted();
    assert_eq!(rig.append(log, 100, 4), 4);
    // Its next entry opens a chunk, at the chunk's first block (C4).
    let at = written(&rig, from, Kind::WriteSpans);
    assert_eq!(at.len(), 1, "{at:?}");
    assert_eq!((at[0] - CHUNKS.0) % u64::from(CHUNK_BLOCKS), 0, "{at:?}");
    assert_eq!(rig.logs.usage().chunks_free(), 7);
    let _: Vec<Event> = rig.settle();
    let events = rig.reopen(Policy::Report);
    let (_, report) = opened(&events, log.slot());
    assert_eq!(
        (report.first(), report.prefix(), report.held()),
        (4, 4, false)
    );
}
