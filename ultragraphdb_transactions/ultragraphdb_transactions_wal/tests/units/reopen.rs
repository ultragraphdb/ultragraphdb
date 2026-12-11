// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Opening (contract C7, C13): a restart reads only what the table names,
//! finds everything reported flushed, takes nothing beyond the target or
//! beyond a truncation, and holds a log whose table promises more than
//! the disk gives.

use super::rig::{BLOCK, Rig, opened};
use longshore_file::FileError;
use longshore_file::check::{Kind, must};
use ultragraphdb_transactions_wal::{Copies, Event, Policy, RefusedError, WalError};

#[test]
fn a_closed_pool_opens_with_every_log_whole() {
    let (mut rig, a) = Rig::with_log();
    let b = rig.add(8);
    for fill in 1..=3 {
        let _: u64 = rig.append(a, 5000, fill);
    }
    let _: u64 = rig.append(b, 100, 9);
    assert_eq!(
        rig.logs.set_record(&mut rig.io, &mut rig.x, a, b"view 3"),
        Ok(())
    );
    let _: Vec<Event> = rig.settle();
    let events = rig.reopen(Policy::Report);
    assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
    let (a2, report) = opened(&events, a.slot());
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
    assert_eq!(rig.logs.record(a2), Ok(&b"view 3"[..]));
    assert_eq!((rig.logs.last(a2), rig.logs.flushed(a2)), (Ok(3), Ok(3)));
    let (b2, other) = opened(&events, b.slot());
    assert_eq!((other.prefix(), other.held()), (1, false));
    // The old handles are stale; the logs go on where they ended.
    assert_eq!(rig.logs.last(a), Err(RefusedError::stale()));
    assert_eq!(rig.append(a2, 100, 4), 4);
    assert_eq!(rig.append(b2, 100, 4), 2);
    let after = rig.settle();
    assert!(
        after.contains(&Event::Flushed { log: a2, op: 4 }),
        "{after:?}"
    );
}

#[test]
fn what_was_reported_flushed_is_found_after_a_power_loss() {
    let (mut rig, log) = Rig::with_log();
    for fill in 1..=5 {
        let _: u64 = rig.append(log, 2 * BLOCK, fill);
        let _: Vec<Event> = rig.settle();
    }
    assert_eq!(rig.logs.flushed(log), Ok(5));
    // Two more are in flight when power is lost.
    assert_eq!(rig.append(log, 100, 6), 6);
    assert_eq!(rig.append(log, 100, 7), 7);
    assert_eq!(rig.io.outstanding(), 2, "both writes in flight");
    rig.power_loss();
    let events = rig.open(Policy::Report);
    let (again, report) = opened(&events, log.slot());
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
        (rig.logs.last(again), rig.logs.flushed(again)),
        (Ok(5), Ok(5))
    );
}

#[test]
fn nothing_beyond_a_truncation_returns_whatever_is_appended_since() {
    let (mut rig, log) = Rig::with_log();
    for fill in 1..=6 {
        let _: u64 = rig.append(log, 100, fill);
    }
    let _: Vec<Event> = rig.settle();
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, log, 3), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Truncated { log }]);
    // The same entries again, byte for byte, as far as op 5: op 6 of
    // before still lies after them on the disk, and chains to them.
    for fill in 4..=5 {
        let _: u64 = rig.append(log, 100, fill);
    }
    let _: Vec<Event> = rig.settle();
    rig.power_loss();
    let events = rig.open(Policy::Report);
    let (again, report) = opened(&events, log.slot());
    assert_eq!((report.prefix(), report.target()), (5, 5));
    assert!(!report.held());
    assert_eq!(rig.logs.last(again), Ok(5));
}

#[test]
fn a_crash_before_a_truncations_barrier_leaves_the_log_as_it_was() {
    let (mut rig, log) = Rig::with_log();
    for fill in 1..=4 {
        let _: u64 = rig.append(log, 100, fill);
    }
    let _: Vec<Event> = rig.settle();
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, log, 1), Ok(()));
    // The truncation's barrier is not started when power is lost.
    rig.power_loss();
    let events = rig.open(Policy::Report);
    let (_, report) = opened(&events, log.slot());
    assert_eq!(report.prefix(), 4, "as it was");
    assert!(!report.held());
}

#[test]
fn a_flushed_entry_the_disk_lost_holds_its_log_across_restarts() {
    let (mut rig, a) = Rig::with_log();
    let b = rig.add(8);
    for fill in 1..=4 {
        let _: u64 = rig.append(a, 100, fill);
        let _: u64 = rig.append(b, 100, fill);
    }
    let _: Vec<Event> = rig.settle();
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    let _: Vec<Event> = rig.settle();
    // Log a's first chunk is the pool's first: op 3 is its third block.
    let at = (4 + 2) * u64::from(BLOCK) + 80;
    must(
        rig.io.inner_mut().corrupt_medium_bit("/pool", at, 1),
        "a bit",
    );
    for round in 0..2 {
        let events = rig.open(Policy::Report);
        let (held, report) = opened(&events, a.slot());
        assert!(report.held(), "round {round}: {report:?}");
        assert_eq!(report.prefix(), 2);
        assert_eq!(report.missing(), Some((3, 4)));
        assert_eq!(report.unjudged(), None);
        let (extent, spans) = rig.entry(100, 9);
        let refused = rig.logs.append(&mut rig.io, &mut rig.x, held, &spans);
        assert_eq!(refused, Err(RefusedError::held()));
        let _: bool = must(rig.x.release(extent), "release");
        // The other log opens, appends and flushes.
        let (other, whole) = opened(&events, b.slot());
        assert!(!whole.held());
        let _: u64 = rig.append(other, 100, 7);
        let _: Vec<Event> = rig.settle();
        must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
        let _: Vec<Event> = rig.settle();
    }
    // Its user accepts the loss: the log ends at its prefix and opens.
    let events = rig.open(Policy::Report);
    let (held, _) = opened(&events, a.slot());
    assert_eq!(
        rig.logs.truncate(&mut rig.io, &mut rig.x, held, 3),
        Err(RefusedError::range())
    );
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, held, 2), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Truncated { log: held }]);
    assert_eq!(rig.append(held, 100, 5), 3);
    let _: Vec<Event> = rig.settle();
    let last = rig.reopen(Policy::Report);
    let (_, report) = opened(&last, a.slot());
    assert_eq!((report.prefix(), report.held()), (3, false));
}

/// A log whose one entry a barrier made durable, with the confirming
/// barrier not yet started: its table entry shows the op as target only.
fn unconfirmed() -> (Rig, ultragraphdb_transactions_wal::Log) {
    let (mut rig, log) = Rig::with_log();
    let _: u64 = rig.append(log, 100, 1);
    rig.land_together();
    rig.logs.poll(&mut rig.io, &mut rig.x);
    // The table block lands, then the sync; the set is not polled again.
    rig.land_together();
    rig.land_together();
    assert_eq!(rig.logs.flushed(log), Ok(1));
    (rig, log)
}

#[test]
fn a_damaged_tail_is_unjudged_and_held_for_a_log_with_peers() {
    let (mut rig, log) = unconfirmed();
    let at = 4 * u64::from(BLOCK) + 70;
    must(
        rig.io.inner_mut().corrupt_medium_bit("/pool", at, 0),
        "a bit",
    );
    rig.power_loss();
    let events = rig.open(Policy::Report);
    let (_, report) = opened(&events, log.slot());
    assert!(report.held(), "{report:?}");
    assert_eq!((report.prefix(), report.missing()), (0, None));
    assert_eq!(report.unjudged(), Some((1, 1)));
}

#[test]
fn a_log_alone_ends_at_its_prefix_before_an_unjudged_tail() {
    let (mut rig, log) = unconfirmed();
    let at = 4 * u64::from(BLOCK) + 70;
    must(
        rig.io.inner_mut().corrupt_medium_bit("/pool", at, 0),
        "a bit",
    );
    rig.power_loss();
    let events = rig.open(Policy::Alone);
    let (again, report) = opened(&events, log.slot());
    assert!(!report.held(), "{report:?}");
    assert_eq!(
        report.unjudged(),
        Some((1, 1)),
        "the report still names the range"
    );
    assert_eq!(rig.logs.last(again), Ok(0));
    assert_eq!(rig.append(again, 100, 2), 1);
    let _: Vec<Event> = rig.settle();
    let next = rig.reopen(Policy::Alone);
    let (_, whole) = opened(&next, log.slot());
    assert_eq!((whole.prefix(), whole.unjudged()), (1, None));
}

#[test]
fn an_intact_tail_is_taken_and_confirmed() {
    let (mut rig, log) = unconfirmed();
    rig.power_loss();
    let events = rig.open(Policy::Report);
    let (again, report) = opened(&events, log.slot());
    assert!(!report.held());
    assert_eq!(
        (report.flushed(), report.target(), report.prefix()),
        (0, 1, 1)
    );
    assert_eq!(rig.logs.flushed(again), Ok(1));
    // Opening's barrier confirmed it: the next opening sees it flushed.
    rig.power_loss();
    let next = rig.open(Policy::Report);
    let (_, confirmed) = opened(&next, log.slot());
    assert_eq!((confirmed.flushed(), confirmed.target()), (1, 1));
}

#[test]
fn trims_resets_and_removals_hold_across_a_restart() {
    let (mut rig, a) = Rig::with_log();
    let b = rig.add(8);
    for fill in 1..=6 {
        let _: u64 = rig.append(a, 2 * BLOCK, fill);
        let _: Vec<Event> = rig.settle();
    }
    let _: u64 = rig.append(b, 100, 1);
    let _: Vec<Event> = rig.settle();
    assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, a, 5), Ok(()));
    assert_eq!(rig.logs.remove(&mut rig.io, &mut rig.x, b), Ok(()));
    let _: Vec<Event> = rig.settle();
    rig.power_loss();
    let events = rig.open(Policy::Report);
    let (a2, report) = opened(&events, a.slot());
    assert_eq!((report.first(), report.prefix()), (6, 6));
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::Opened { log, .. } if log.slot() == b.slot()))
    );
    assert_eq!(rig.logs.reset(&mut rig.io, &mut rig.x, a2, 500, 77), Ok(()));
    let _: Vec<Event> = rig.settle();
    let fresh = rig.add(8);
    let _: u64 = rig.append(fresh, 100, 2);
    let _: Vec<Event> = rig.settle();
    rig.power_loss();
    let next = rig.open(Policy::Report);
    let (_, reset) = opened(&next, a.slot());
    assert_eq!(
        (reset.first(), reset.prefix(), reset.target()),
        (501, 500, 500)
    );
    let (_, added) = opened(&next, b.slot());
    assert_eq!((added.first(), added.prefix()), (1, 1));
}

#[test]
fn a_path_with_no_file_is_refused() {
    let mut rig = Rig::new(super::rig::sizes());
    must(
        rig.logs
            .open(&mut rig.io, &mut rig.x, "/nothing", Policy::Report),
        "open",
    );
    let events = rig.settle();
    let missing = Event::Failed(WalError::file(FileError::NotFound));
    assert_eq!(events, vec![missing]);
    // The set is empty again, and makes a pool.
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
}

#[test]
fn a_file_that_is_no_pool_is_refused() {
    // A creation cut short by the process's end: the file is there, with
    // what was written of it, and no header, which is written last (C4).
    let mut rig = Rig::new(super::rig::sizes());
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    for _ in 0..100 {
        if rig.count(0, Kind::Write) > 0 {
            break;
        }
        rig.turn();
    }
    assert!(
        rig.count(0, Kind::Write) > 0,
        "nothing of the pool was written"
    );
    // The header is written after the first sync of the file, and none
    // has been asked.
    assert_eq!(rig.count(0, Kind::Sync), 0);
    rig.io.inner_mut().process_exit();
    rig.io.lost();
    rig.logs.lost(&mut rig.x);
    rig.events.clear();
    let events = rig.open(Policy::Report);
    assert_eq!(events, vec![Event::Failed(WalError::not_a_pool())]);
    // The set is empty again, and makes a pool elsewhere.
    must(
        rig.logs.create(&mut rig.io, &mut rig.x, "/pool-2"),
        "create",
    );
    assert_eq!(rig.settle(), vec![Event::Ready]);
}

#[test]
fn a_log_added_where_a_held_log_was_removed_bears_no_mark_of_it() {
    let (mut rig, a) = Rig::with_log();
    let b = rig.add(8);
    for fill in 1..=4 {
        let _: u64 = rig.append(a, 100, fill);
        let _: u64 = rig.append(b, 100, fill);
    }
    let _: Vec<Event> = rig.settle();
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    let _: Vec<Event> = rig.settle();
    // Log a's first chunk is the pool's first: op 3 is its third block.
    let at = (4 + 2) * u64::from(BLOCK) + 80;
    must(
        rig.io.inner_mut().corrupt_medium_bit("/pool", at, 1),
        "a bit",
    );
    let events = rig.open(Policy::Report);
    let (held, report) = opened(&events, a.slot());
    assert!(report.held() && report.prefix() == 2, "{report:?}");
    // Its user gives the log up, and adds one in its place.
    assert_eq!(rig.logs.remove(&mut rig.io, &mut rig.x, held), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Removed { log: held }]);
    let added = rig.add(9);
    assert_eq!(added.slot(), a.slot());
    // The block of the table both logs lie in verifies, the new log is
    // whole, and so is the log beside it.
    let next = rig.reopen(Policy::Report);
    assert!(
        !next.iter().any(|e| matches!(e, Event::Unreadable { .. })),
        "{next:?}"
    );
    let (_, fresh) = opened(&next, added.slot());
    assert_eq!((fresh.held(), fresh.prefix()), (false, 0), "{fresh:?}");
    assert_eq!(fresh.table(), Copies::Two);
    let (_, beside) = opened(&next, b.slot());
    assert_eq!((beside.held(), beside.prefix()), (false, 4), "{beside:?}");
}
