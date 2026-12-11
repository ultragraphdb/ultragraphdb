// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The tests of the barrier (`src/types/logs/logs_barrier.rs`, contract C6): the set's only sync,
//! its table writes, and what it makes durable.

use crate::utils_test::flight::{answered, give, settle_keeping, token_of};
use crate::utils_test::must::must;
use crate::utils_test::probe::fill;
use crate::utils_test::review::{close_settled, opened_unread};
use crate::utils_test::room::ready;
use longshore_common::io::Completion;
use longshore_file::check::Kind;
use ultragraphdb_tool_bdd::TestResult;
use ultragraphdb_transactions_wal::{Copies, Event, Log, Policy, RefusedError, TestRig};

/// Bytes of a block of the rig's pool.
const BLOCK: u32 = TestRig::BLOCK;

// From `units/change.rs`:
// Changes of a log's entry in the table (contract C10), records (C8),
// reads (C9), closing (C12) and poisoning (C11).

#[test]
fn a_barrier_raises_nothing_for_a_log_truncated_under_it() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 100, fill)?;
    }
    // The writes land, and a barrier with target 3 is started.
    rig.land_together()?;
    rig.call(|logs, io, x| logs.poll(io, x));
    assert_eq!(rig.logs().flushed(log), Ok(0));
    // No write is in flight, so the truncation takes effect at once,
    // under the barrier.
    assert_eq!(rig.call(|logs, io, x| logs.truncate(io, x, log, 1)), Ok(()));
    let events = rig.settle()?;
    // The barrier under which the log changed raises nothing for it; the
    // next writes it as it now is, and flushes op 1. Of ops 2 and 3,
    // landed and not yet reported, nothing is: the truncation reports
    // them (C6, C12). Op 1 is reported landed, then flushed.
    let cut = [
        Event::Landed { log, op: 1 },
        Event::Flushed { log, op: 1 },
        Event::Truncated { log },
    ];
    assert_eq!(events, cut);
    assert_eq!(
        (rig.logs().last(log), rig.logs().flushed(log)),
        (Ok(1), Ok(1))
    );
    Ok(())
}

// From `units/events.rs`:
// Events (contract C12): every accepted operation reported exactly once
// and as its own, none lost by not being pulled, none of an op its log
// no longer holds; and the edges the first review of this code found.

#[test]
fn durable_writes_need_no_sync_and_leave_no_tail_unjudged() -> TestResult {
    let mut rig = TestRig::new(TestRig::sizes().with_durable_writes(true))?;
    must(
        rig.call(|logs, io, x| logs.create(io, x, "/pool")),
        "create",
    )?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    let log = rig.add(7)?;
    let from = rig.submitted();
    let _: u64 = rig.append(log, 100, 1)?;
    let _: u64 = rig.append(log, 100, 2)?;
    let events = rig.settle()?;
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
    let opened_again = rig.open(Policy::Report)?;
    let (_, report) = TestRig::opened(&opened_again, log.slot())?;
    assert_eq!(
        (report.flushed(), report.target(), report.prefix()),
        (2, 2, 2)
    );
    assert!(!report.held());
    Ok(())
}

// From `units/flight.rs`:
// What the set does while an operation it submitted is, to it, still in
// flight (contract C4, C6, C8, C9, C10, C12): the backend carries the
// operation out, and the test keeps its completion back from the set
// until it chooses. A change waits for the log's entry writes; a read
// of an entry its log dropped meanwhile is gone; a record that lands
// under a sync waits for the next; `flushed` rises while later writes
// are out; a chunk dropped under a barrier is not freed by it; and a
// change waits for the last one's event to be taken.

// C6, C8: a record whose write was in flight when a barrier's sync was
// asked for, and landed while the sync was, is not covered by that sync:
// the next barrier's makes it durable.
#[test]
fn a_record_landed_under_a_sync_waits_for_the_next() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    let _: u64 = rig.append(log, 100, 1)?;
    let from = rig.submitted();
    let set = rig.call(|logs, io, x| logs.set_record(io, x, log, b"new"));
    assert_eq!(set, Ok(()));
    let record = token_of(&rig, from, Kind::Write)?;
    let (_, kept) = settle_keeping(&mut rig, |s| {
        s.token() == record || s.describe().0 == Kind::Sync
    })?;
    let sync = |c: &Completion| answered(&rig, *c).map(|s| s.describe().0) == Some(Kind::Sync);
    let (syncs, writes): (Vec<Completion>, Vec<Completion>) = kept.iter().partition(|c| sync(c));
    assert_eq!((syncs.len(), writes.len()), (1, 1), "the sync, the record");
    // The record's write lands, the sync in flight.
    let landed = give(&mut rig, writes);
    assert!(landed.is_empty(), "{landed:?}");
    // The sync flushes op 1 and no record: it was asked for before the
    // record's write landed.
    let told = give(&mut rig, syncs);
    assert_eq!(TestRig::of_log(&told, log), [Event::Flushed { log, op: 1 }]);
    assert_eq!(rig.logs().record(log), Ok(&b""[..]), "not durable yet");
    let next = rig.settle()?;
    assert_eq!(TestRig::of_log(&next, log), [Event::RecordSet { log }]);
    assert_eq!(rig.logs().record(log), Ok(&b"new"[..]));
    Ok(())
}

// C6: `flushed` rises through the ops whose writes have completed while a
// later write of the log is still in flight.
#[test]
fn flushed_rises_while_a_later_write_is_in_flight() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    let from = rig.submitted();
    let _: u64 = rig.append(log, 100, 1)?;
    let _: u64 = rig.append(log, 100, 2)?;
    let second = token_of(&rig, from + 1, Kind::WriteSpans)?;
    let (events, kept) = settle_keeping(&mut rig, |s| s.token() == second)?;
    assert_eq!(kept.len(), 1, "op 2's write");
    // The target waits for the lowest write in flight: op 1, and no more.
    let one = [Event::Landed { log, op: 1 }, Event::Flushed { log, op: 1 }];
    assert_eq!(events, one);
    assert_eq!(rig.logs().flushed(log), Ok(1));
    let mut after = give(&mut rig, kept);
    after.extend(rig.settle()?);
    let two = [Event::Landed { log, op: 2 }, Event::Flushed { log, op: 2 }];
    assert_eq!(after, two);
    Ok(())
}

// C4: a chunk dropped after a barrier started is not freed by that
// barrier, whose table writes still name it, but by the next.
#[test]
fn a_chunk_dropped_under_a_barrier_is_freed_by_the_next() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    // Ops 1 to 8 fill the log's first chunk; op 9 opens its second.
    fill(&mut rig, log, 9)?;
    let _: u64 = rig.append(log, 100, 10)?;
    let (_, syncs) = settle_keeping(&mut rig, |s| s.describe().0 == Kind::Sync)?;
    assert_eq!(syncs.len(), 1, "the barrier's sync");
    // Two of the pool's eight chunks are the log's.
    assert_eq!(rig.logs().usage().chunks_free(), 6);
    assert_eq!(rig.call(|logs, io, x| logs.trim(io, x, log, 8)), Ok(()));
    let told = give(&mut rig, syncs);
    assert_eq!(told, [Event::Flushed { log, op: 10 }]);
    assert_eq!(rig.logs().usage().chunks_free(), 6, "freed too early");
    let next = rig.settle()?;
    assert_eq!(next, [Event::Trimmed { log }]);
    assert_eq!(rig.logs().usage().chunks_free(), 7);
    Ok(())
}

// From `units/log.rs`:
// Appending and flushing (contract C5, C6): ops in a chain, one sync for
// every log, the window and the quotas.

#[test]
fn one_sync_covers_every_log() -> TestResult {
    let (mut rig, a) = TestRig::with_log()?;
    let b = rig.add(8)?;
    let from = rig.submitted();
    assert_eq!(rig.append(a, 100, 1)?, 1);
    assert_eq!(rig.append(b, 100, 2)?, 1);
    // Both writes complete before the set hears of either.
    rig.land_together()?;
    let events = rig.settle()?;
    // Each log's, exactly once and in its order (C12, W7); which log comes
    // first is the order their writes completed in, the disk's.
    for log in [a, b] {
        let flushed = [Event::Landed { log, op: 1 }, Event::Flushed { log, op: 1 }];
        assert_eq!(TestRig::of_log(&events, log), flushed, "{events:?}");
    }
    assert_eq!(events.len(), 4, "{events:?}");
    // One barrier flushes both, and one confirms both.
    assert_eq!(rig.count(from, Kind::Sync), 2);
    Ok(())
}

// From `units/repair.rs`:
// Repairs and holds (contract C7): a held log repaired from a copy of
// what it lost, the walk going on from it; an entry that cannot be the
// lost one refused; a corrupt entry of an open log repaired in place; a
// hold for a table block surviving the block's rewriting.

#[test]
fn a_hold_for_a_table_block_survives_the_blocks_rewriting() -> TestResult {
    let (mut rig, a) = TestRig::with_log()?;
    let b = rig.add(8)?;
    let _: u64 = rig.append(a, 100, 1)?;
    let _: u64 = rig.append(b, 100, 1)?;
    let _: Vec<Event> = rig.settle()?;
    must(rig.call(|logs, io, x| logs.close(io, x)), "close")?;
    let _: Vec<Event> = rig.settle()?;
    // Copy 0 of the one table block is the pool's second block.
    must(
        rig.io_mut()
            .inner_mut()
            .corrupt_medium_bit("/pool", u64::from(BLOCK) + 200, 5),
        "a bit",
    )?;
    let events = rig.open(Policy::Report)?;
    let (held_a, report_a) = TestRig::opened(&events, a.slot())?;
    let (held_b, report_b) = TestRig::opened(&events, b.slot())?;
    for report in [report_a, report_b] {
        assert!(report.held(), "{report:?}");
        assert_eq!(report.table(), Copies::One);
        assert_eq!(
            (report.prefix(), report.missing(), report.unjudged()),
            (1, None, None)
        );
    }
    // One of them is resolved by its user: a barrier writes the block.
    assert_eq!(
        rig.call(|logs, io, x| logs.truncate(io, x, held_b, 1)),
        Ok(())
    );
    // The copy read shows its entry as the target alone: accepted at its
    // prefix, the log reports it flushed.
    let flushed = Event::Flushed { log: held_b, op: 1 };
    let resolved = vec![Event::Truncated { log: held_b }, flushed];
    assert_eq!(rig.settle()?, resolved);
    let (extent, spans) = rig.entry(100, 2)?;
    let refused = rig.call(|logs, io, x| logs.append(io, x, held_a, &spans));
    assert_eq!(refused, Err(RefusedError::held()));
    assert_eq!(
        rig.call(|logs, io, x| logs.append(io, x, held_b, &spans)),
        Ok(2)
    );
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    let _: Vec<Event> = rig.settle()?;
    // Both copies of the block verify now; the other log is held still.
    let next = rig.reopen(Policy::Report)?;
    let (_, still) = TestRig::opened(&next, a.slot())?;
    assert!(still.held(), "{still:?}");
    assert_eq!(still.table(), Copies::Two);
    let (_, free) = TestRig::opened(&next, b.slot())?;
    assert_eq!((free.held(), free.prefix()), (false, 2));
    Ok(())
}

// From `units/review/unread.rs`:
// The review's findings on a record or a table block neither of whose
// copies an opening could read (C7, C8): the bytes on the disk may still
// be whole, and an older copy must not win at a later opening over what
// the set wrote since.

/// A log of identity 7 with entries appended, so that both copies of its
/// table block hold numbers above its `born`; closed.
#[expect(
    clippy::let_underscore_untyped,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
fn appended() -> TestResult<TestRig> {
    let (mut rig, log): (TestRig, Log) = TestRig::with_log()?;
    for fill in 1..=4 {
        let _ = rig.append(log, 2 * BLOCK, fill)?;
        let _ = rig.settle()?;
    }
    let _ = close_settled(&mut rig)?;
    Ok(rig)
}

/// A table block neither of whose copies an opening read is written in
/// both by the barrier that heals it: a later opening finds the slot as
/// the set wrote it, empty, and not the log an older copy still names.
#[test]
#[expect(
    clippy::shadow_unrelated,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
fn a_table_block_healed_after_neither_copy_was_read_is_the_one_found() -> TestResult {
    // The table block: block 1 (copy 0) and block 69 (copy 1).
    let (mut rig, events) = opened_unread(appended, &[1, 69])?;
    assert!(
        events.contains(&Event::Unreadable { slot: 0 }),
        "{events:?}"
    );
    let events = rig.reopen(Policy::Report)?;
    let found = events
        .iter()
        .any(|e| matches!(e, Event::Opened { log, .. } if log.slot() == 0));
    assert!(!found, "{events:?}");
    assert!(
        !events.contains(&Event::Unreadable { slot: 0 }),
        "{events:?}"
    );
    Ok(())
}

// From `units/room.rs`:
// The backend short of room (the outcome table's row "`Full` … tries
// again"): an operation the set has taken and the backend has no room
// for now is kept, tried again from the next `poll`, and completes. No
// call of its user's is needed, and none is refused for it.

#[test]
fn a_barriers_table_write_and_its_sync_wait_for_room() -> TestResult {
    let (mut rig, log, from) = ready()?;
    let _: u64 = rig.append(log, 100, 1)?;
    // The entry lands; the set has not been polled, so no barrier yet.
    rig.land_together()?;
    assert_eq!(rig.count(from, Kind::Write), 0);
    // The barrier starts with no room for its table block.
    rig.io_mut().set_room(Some(0));
    rig.call(|logs, io, x| logs.poll(io, x));
    assert_eq!((rig.io().outstanding(), rig.io_mut().refused()), (0, 1));
    assert_eq!(rig.count(from, Kind::Write), 0);
    // Room for the table block and no more: its sync waits in turn.
    rig.io_mut().set_room(Some(1));
    rig.call(|logs, io, x| logs.poll(io, x));
    assert_eq!(rig.count(from, Kind::Write), 1, "the table block");
    rig.land_together()?;
    assert_eq!(
        (rig.count(from, Kind::Sync), rig.io().outstanding()),
        (0, 0)
    );
    assert_eq!(rig.io_mut().refused(), 2, "the sync found no room");
    assert_eq!(rig.logs().flushed(log), Ok(0));
    rig.io_mut().set_room(None);
    rig.call(|logs, io, x| logs.poll(io, x));
    assert_eq!(rig.count(from, Kind::Sync), 1);
    rig.drive()?;
    let flushed = [Event::Landed { log, op: 1 }, Event::Flushed { log, op: 1 }];
    assert_eq!(rig.drain(), flushed);
    assert_eq!(rig.logs().flushed(log), Ok(1));
    Ok(())
}
