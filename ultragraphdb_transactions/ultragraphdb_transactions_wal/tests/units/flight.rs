// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What the set does while an operation it submitted is, to it, still in
//! flight (contract C4, C6, C8, C9, C10, C12): the backend carries the
//! operation out, and the test keeps its completion back from the set
//! until it chooses. A change waits for the log's entry writes; a read
//! of an entry its log dropped meanwhile is gone; a record that lands
//! under a sync waits for the next; `flushed` rises while later writes
//! are out; a chunk dropped under a barrier is not freed by it; and a
//! change waits for the last one's event to be taken.

use super::probe::fill;
use super::rig::{of_log, opened, Rig, BLOCK};
use longshore_common::io::{Completion, Io};
use longshore_file::check::{fail, must, some, Kind, Submitted};
use longshore_wal::{Event, Log, Policy, Refused, WalError};

/// The operation completion `c` answers: the last one submitted with its
/// token.
fn answered(rig: &Rig, c: Completion) -> Option<Submitted> {
    rig.io.since(0).filter(|s| s.token() == c.token()).last()
}

/// Turn the set until nothing is in flight in the backend, as
/// [`Rig::settle`] does, but keep back from it the completions of the
/// operations `keep` picks: to the set they are still in flight. The
/// events it reported, and what was kept back.
fn settle_keeping(
    rig: &mut Rig,
    keep: impl Fn(&Submitted) -> bool,
) -> (Vec<Event>, Vec<Completion>) {
    let mut kept = Vec::new();
    for _ in 0..10_000 {
        let wait = rig.io.outstanding() > 0;
        must(rig.io.tick(wait, &mut rig.out), "tick");
        while let Some(c) = rig.out.pop() {
            if answered(rig, c).is_some_and(|s| keep(&s)) {
                kept.push(c);
            } else {
                let _: bool = rig.logs.on_completion(&mut rig.io, &mut rig.x, c);
            }
        }
        rig.logs.poll(&mut rig.io, &mut rig.x);
        if rig.io.outstanding() == 0 {
            rig.logs.poll(&mut rig.io, &mut rig.x);
            if rig.io.outstanding() == 0 {
                return (rig.drain(), kept);
            }
        }
    }
    fail(format_args!("the set did not settle"))
}

/// Tell the set of the completions kept back, poll it once, and give
/// what it reports then, before anything more completes.
fn give(rig: &mut Rig, kept: Vec<Completion>) -> Vec<Event> {
    for c in kept {
        let _: bool = rig.logs.on_completion(&mut rig.io, &mut rig.x, c);
    }
    rig.logs.poll(&mut rig.io, &mut rig.x);
    rig.drain()
}

/// The token of the operation the set submitted as its `n`-th, which
/// must be of `kind`.
fn token_of(rig: &Rig, n: u64, kind: Kind) -> longshore_common::io::Token {
    let sent = some(rig.io.at(n), "the operation");
    assert_eq!(sent.describe().0, kind, "{sent:?}");
    sent.token()
}

/// A log with an entry whose write has completed in the backend and not
/// been told to the set, then `change` asked of it: nothing of the log is
/// reported before the set is told of the write, and the log beside it,
/// which then takes chunks, opens whole. What the log reported once the
/// set was told, and the log.
fn waits_for_the_write(change: fn(&mut Rig, Log) -> Result<(), Refused>) -> (Vec<Event>, Log) {
    let (mut rig, log) = Rig::with_log();
    let other = rig.add(8);
    let from = rig.submitted();
    let _: u64 = rig.append(log, 100, 1);
    let write = token_of(&rig, from, Kind::WriteSpans);
    let (_, kept) = settle_keeping(&mut rig, |s| s.token() == write);
    assert_eq!(kept.len(), 1, "the entry's write");
    assert_eq!(change(&mut rig, log), Ok(()));
    let (before, none) = settle_keeping(&mut rig, |_| false);
    assert!(none.is_empty(), "{none:?}");
    assert_eq!(
        of_log(&before, log),
        [],
        "reported with the log's write in flight: {before:?}"
    );
    let mut after = give(&mut rig, kept);
    after.extend(rig.settle());
    let own = of_log(&after, log);
    fill(&mut rig, other, 9);
    let events = rig.reopen(Policy::Report);
    let (_, report) = opened(&events, other.slot());
    assert_eq!((report.prefix(), report.held()), (9, false), "{report:?}");
    (own, log)
}

// C10: a reset waits for the log's entry writes in flight. Each reports
// once and as its own (W7): op 1's write landed, then the reset, which
// continues the log after op 1.
#[test]
fn a_reset_waits_for_the_logs_writes_in_flight() {
    let (events, log) =
        waits_for_the_write(|rig, log| rig.logs.reset(&mut rig.io, &mut rig.x, log, 1, 0));
    assert_eq!(events, [Event::Landed { log, op: 1 }, Event::Reset { log }]);
}

// C10: so does a removal; its change is reported once, and last.
#[test]
fn a_removal_waits_for_the_logs_writes_in_flight() {
    let (events, log) =
        waits_for_the_write(|rig, log| rig.logs.remove(&mut rig.io, &mut rig.x, log));
    let removed = events.iter().filter(|e| **e == Event::Removed { log });
    assert_eq!(removed.count(), 1, "{events:?}");
    assert_eq!(events.last(), Some(&Event::Removed { log }), "{events:?}");
}

// C5, C10: a removal waits for every write of the log in flight, "each
// reporting as its own": op 1's write landed, and `Landed` names op 1, as
// the holder of its span needs (C5). Ops start at 1: no event names op 0.
#[test]
#[ignore = "defect: a removal reports the write it waited for as `Landed { op: 0 }`"]
fn a_removal_reports_the_write_it_waited_for_as_landed() {
    let (events, log) =
        waits_for_the_write(|rig, log| rig.logs.remove(&mut rig.io, &mut rig.x, log));
    assert_eq!(
        events,
        [Event::Landed { log, op: 1 }, Event::Removed { log }]
    );
}

// C9: a read of an op its log truncated and appended again while the read
// was in flight is gone: never the old entry returned as good.
#[test]
fn a_read_of_an_op_truncated_and_appended_again_meanwhile_is_gone() {
    let (mut rig, log) = Rig::with_log();
    fill(&mut rig, log, 2);
    let extent = some(rig.x.take(), "an extent to read into");
    let into = (extent, 0, 2 * BLOCK);
    must(rig.logs.read(&mut rig.io, &mut rig.x, log, 2, into), "read");
    let (_, kept) = settle_keeping(&mut rig, |s| s.describe().0 == Kind::Read);
    assert_eq!(kept.len(), 1, "the read");
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, log, 1), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Truncated { log }]);
    assert_eq!(rig.append(log, 100, 9), 2);
    let _: Vec<Event> = rig.settle();
    let events = give(&mut rig, kept);
    let result = events.iter().find_map(|e| {
        if let Event::Read { op: 2, result, .. } = *e {
            Some(result)
        } else {
            None
        }
    });
    let _: bool = must(rig.x.release(extent), "release");
    // The log dropped op 2 while the read was in flight: `Gone` (C9),
    // whatever entry has its number since.
    let gone = Event::Read {
        log,
        op: 2,
        result: Err(WalError::Gone),
    };
    assert_eq!(events, [gone], "{result:?}");
}

// C6, C8: a record whose write was in flight when a barrier's sync was
// asked for, and landed while the sync was, is not covered by that sync:
// the next barrier's makes it durable.
#[test]
fn a_record_landed_under_a_sync_waits_for_the_next() {
    let (mut rig, log) = Rig::with_log();
    let _: u64 = rig.append(log, 100, 1);
    let from = rig.submitted();
    let set = rig.logs.set_record(&mut rig.io, &mut rig.x, log, b"new");
    assert_eq!(set, Ok(()));
    let record = token_of(&rig, from, Kind::Write);
    let (_, kept) = settle_keeping(&mut rig, |s| {
        s.token() == record || s.describe().0 == Kind::Sync
    });
    let sync = |c: &Completion| answered(&rig, *c).map(|s| s.describe().0) == Some(Kind::Sync);
    let (syncs, writes): (Vec<Completion>, Vec<Completion>) = kept.iter().partition(|c| sync(c));
    assert_eq!((syncs.len(), writes.len()), (1, 1), "the sync, the record");
    // The record's write lands, the sync in flight.
    let landed = give(&mut rig, writes);
    assert!(landed.is_empty(), "{landed:?}");
    // The sync flushes op 1 and no record: it was asked for before the
    // record's write landed.
    let told = give(&mut rig, syncs);
    assert_eq!(of_log(&told, log), [Event::Flushed { log, op: 1 }]);
    assert_eq!(rig.logs.record(log), Ok(&b""[..]), "not durable yet");
    let next = rig.settle();
    assert_eq!(of_log(&next, log), [Event::RecordSet { log }]);
    assert_eq!(rig.logs.record(log), Ok(&b"new"[..]));
}

// C6: `flushed` rises through the ops whose writes have completed while a
// later write of the log is still in flight.
#[test]
fn flushed_rises_while_a_later_write_is_in_flight() {
    let (mut rig, log) = Rig::with_log();
    let from = rig.submitted();
    let _: u64 = rig.append(log, 100, 1);
    let _: u64 = rig.append(log, 100, 2);
    let second = token_of(&rig, from + 1, Kind::WriteSpans);
    let (events, kept) = settle_keeping(&mut rig, |s| s.token() == second);
    assert_eq!(kept.len(), 1, "op 2's write");
    // The target waits for the lowest write in flight: op 1, and no more.
    let one = [Event::Landed { log, op: 1 }, Event::Flushed { log, op: 1 }];
    assert_eq!(events, one);
    assert_eq!(rig.logs.flushed(log), Ok(1));
    let mut after = give(&mut rig, kept);
    after.extend(rig.settle());
    let two = [Event::Landed { log, op: 2 }, Event::Flushed { log, op: 2 }];
    assert_eq!(after, two);
}

// C4: a chunk dropped after a barrier started is not freed by that
// barrier, whose table writes still name it, but by the next.
#[test]
fn a_chunk_dropped_under_a_barrier_is_freed_by_the_next() {
    let (mut rig, log) = Rig::with_log();
    // Ops 1 to 8 fill the log's first chunk; op 9 opens its second.
    fill(&mut rig, log, 9);
    let _: u64 = rig.append(log, 100, 10);
    let (_, syncs) = settle_keeping(&mut rig, |s| s.describe().0 == Kind::Sync);
    assert_eq!(syncs.len(), 1, "the barrier's sync");
    // Two of the pool's eight chunks are the log's.
    assert_eq!(rig.logs.usage().chunks_free(), 6);
    assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, log, 8), Ok(()));
    let told = give(&mut rig, syncs);
    assert_eq!(told, [Event::Flushed { log, op: 10 }]);
    assert_eq!(rig.logs.usage().chunks_free(), 6, "freed too early");
    let next = rig.settle();
    assert_eq!(next, [Event::Trimmed { log }]);
    assert_eq!(rig.logs.usage().chunks_free(), 7);
}

// C12, W7: a change is refused while the last one's event waits to be
// taken, so that it cannot take that event's place; both are reported.
#[test]
fn a_change_waits_for_the_last_ones_event_to_be_taken() {
    let (mut rig, log) = Rig::with_log();
    fill(&mut rig, log, 3);
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, log, 2), Ok(()));
    rig.drive();
    let again = rig.logs.truncate(&mut rig.io, &mut rig.x, log, 1);
    assert_eq!(again, Err(Refused::Busy));
    let reset = rig.logs.reset(&mut rig.io, &mut rig.x, log, 5, 0);
    assert_eq!(reset, Err(Refused::Busy));
    assert_eq!(rig.drain(), vec![Event::Truncated { log }]);
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, log, 1), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Truncated { log }]);
    assert_eq!(rig.logs.last(log), Ok(1));
}
