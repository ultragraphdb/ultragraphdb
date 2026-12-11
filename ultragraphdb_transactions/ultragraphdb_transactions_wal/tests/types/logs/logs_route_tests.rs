// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The tests of driving the set (`src/types/logs/logs_route.rs`, contract C1): completions routed,
//! closing, losing power, and poisoning.

use crate::utils_test::must::must;
use crate::utils_test::probe::{fill, repair_with, sum_of};
use crate::utils_test::room::ready;
use longshore_common::io::{Completion, Token};
use longshore_common::sim::DiskFaults;
use longshore_file::FileError;
use longshore_file::check::Kind;
use ultragraphdb_tool_bdd::TestResult;
use ultragraphdb_transactions_wal::{
    Event, Log, Policy, RefusedError, TestRig, WalError, WalErrorEnum,
};

/// Bytes of a block of the rig's pool.
const BLOCK: u32 = TestRig::BLOCK;

// From `units/change.rs`:
// Changes of a log's entry in the table (contract C10), records (C8),
// reads (C9), closing (C12) and poisoning (C11).

#[test]
fn a_close_completes_what_is_in_flight_and_then_reports() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    let _: u64 = rig.append(log, 100, 1)?;
    let _: u64 = rig.append(log, 100, 2)?;
    let _: Vec<Event> = rig.settle()?;
    let _: u64 = rig.append(log, 100, 3)?;
    assert_eq!(rig.call(|logs, io, x| logs.trim(io, x, log, 1)), Ok(()));
    assert_eq!(
        rig.call(|logs, io, x| logs.set_record(io, x, log, b"kept")),
        Ok(())
    );
    assert_eq!(rig.call(|logs, io, x| logs.close(io, x)), Ok(()));
    let (extent, spans) = rig.entry(100, 4)?;
    assert_eq!(
        rig.call(|logs, io, x| logs.append(io, x, log, &spans)),
        Err(RefusedError::not_open())
    );
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    let events = rig.settle()?;
    // Every operation in flight reports exactly once, in the order of a
    // log's events (C12: landed, flushed, its record, its change), and
    // then the close.
    let expected = [
        Event::Landed { log, op: 3 },
        Event::Flushed { log, op: 3 },
        Event::RecordSet { log },
        Event::Trimmed { log },
        Event::Closed,
    ];
    assert_eq!(events, expected);
    Ok(())
}

#[test]
fn a_failed_sync_poisons_every_log() -> TestResult {
    let (mut rig, a) = TestRig::with_log()?;
    let b = rig.add(8)?;
    rig.io_mut()
        .inner_mut()
        .set_disk_faults(DiskFaults::NONE.with_sync_fail(1_000_000));
    let _: u64 = rig.append(a, 100, 1)?;
    let _: u64 = rig.append(b, 100, 2)?;
    assert_eq!(
        rig.call(|logs, io, x| logs.set_record(io, x, b, b"lost")),
        Ok(())
    );
    let events = rig.settle()?;
    // `Poisoned` once, after what the logs had landed and before what
    // was dropped; each log's appends and the record dropped by one
    // `Dropped` of its log; nothing flushed (C11, C12, W7, W8).
    let poisoned = events
        .iter()
        .filter(|e| matches!(e, Event::Poisoned(_)))
        .collect::<Vec<_>>();
    assert!(
        matches!(
            poisoned[..],
            [Event::Poisoned(WalError(WalErrorEnum::File(
                FileError::SyncFailed { .. }
            )))]
        ),
        "{events:?}"
    );
    let at = events.iter().position(|e| matches!(e, Event::Poisoned(_)));
    for (log, op) in [(a, 1), (b, 1)] {
        let own = [Event::Landed { log, op }, Event::Dropped { log }];
        assert_eq!(TestRig::of_log(&events, log), own, "{events:?}");
        let dropped = events.iter().position(|e| *e == Event::Dropped { log });
        let landed = events.iter().position(|e| *e == own[0]);
        assert!(landed < at && at < dropped, "{events:?}");
    }
    assert_eq!(events.len(), 5, "{events:?}");
    assert_eq!(
        (rig.logs().flushed(a), rig.logs().flushed(b)),
        (Ok(0), Ok(0))
    );
    let (extent, spans) = rig.entry(100, 3)?;
    assert_eq!(
        rig.call(|logs, io, x| logs.append(io, x, a, &spans)),
        Err(RefusedError::poisoned())
    );
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    assert_eq!(rig.call(|logs, io, x| logs.close(io, x)), Ok(()));
    assert_eq!(rig.settle()?, vec![Event::Closed]);
    Ok(())
}

// From `units/poisoned.rs`:
// A poisoned set (contract C11, C12, the set's state table): every call
// but `close` and `read` is refused with `Poisoned`, nothing submitted;
// `create` and `open` with `NotOpen`, since the set has a pool; a read of
// an entry whose write had completed is taken and reports as ever; and a
// loss of power returns the set to empty, from which the pool opens with
// what was durable.

/// A set of two logs, the first with op 1 flushed, poisoned by the failed
/// sync of the barrier for its op 2; every event taken.
fn poisoned() -> TestResult<(TestRig, Log, Log)> {
    let (mut rig, log) = TestRig::with_log()?;
    let other = rig.add(8)?;
    fill(&mut rig, log, 1)?;
    let always = DiskFaults::NONE.with_sync_fail(1_000_000);
    rig.io_mut().inner_mut().set_disk_faults(always);
    assert_eq!(rig.append(log, 100, 2)?, 2);
    let events = rig.settle()?;
    assert!(
        matches!(
            events[..],
            [
                Event::Landed { op: 2, .. },
                Event::Poisoned(WalError(WalErrorEnum::File(FileError::SyncFailed { .. }))),
                Event::Dropped { log: dropped },
            ] if dropped == log
        ),
        "{events:?}"
    );
    rig.io_mut().inner_mut().set_disk_faults(DiskFaults::NONE);
    Ok((rig, log, other))
}

/// A call to the set, by name.
type Call = fn(&mut TestRig, Log) -> TestResult<Result<(), RefusedError>>;

#[test]
fn a_poisoned_set_refuses_every_call_but_close_and_read() -> TestResult {
    let (mut rig, log, other) = poisoned()?;
    let parent = sum_of(&mut rig, log, 1)?;
    let calls: [(&str, Call); 8] = [
        ("append", append_ok),
        ("append_sealed", sealed_ok),
        ("set_record", |r, l| {
            Ok(r.call(|logs, io, x| logs.set_record(io, x, l, b"x")))
        }),
        ("truncate", |r, l| {
            Ok(r.call(|logs, io, x| logs.truncate(io, x, l, 1)))
        }),
        ("trim", |r, l| {
            Ok(r.call(|logs, io, x| logs.trim(io, x, l, 1)))
        }),
        ("reset", |r, l| {
            Ok(r.call(|logs, io, x| logs.reset(io, x, l, 5, 0)))
        }),
        ("remove", |r, l| {
            Ok(r.call(|logs, io, x| logs.remove(io, x, l)))
        }),
        ("add", |r, _| {
            Ok(r.call(|logs, io, x| logs.add(io, x, 0, 9)).map(|_| ()))
        }),
    ];
    for (what, call) in calls {
        for each in [log, other] {
            let before = rig.submitted();
            assert_eq!(
                call(&mut rig, each)?,
                Err(RefusedError::poisoned()),
                "{what}"
            );
            assert_eq!(rig.submitted(), before, "{what}: nothing submitted");
        }
    }
    let repair = repair_with(&mut rig, log, (100, 2), 2, parent)?;
    assert_eq!(repair, Err(RefusedError::poisoned()), "repair");
    let busy = Err(RefusedError::not_open());
    assert_eq!(rig.call(|logs, io, x| logs.create(io, x, "/other")), busy);
    let open = rig.call(|logs, io, x| logs.open(io, x, "/pool", Policy::Report));
    assert_eq!(open, busy);
    // A read of op 2, whose write completed, is taken.
    let (into, _) = rig.entry(100, 0)?;
    let range = (into, 0, BLOCK);
    assert_eq!(
        rig.call(|logs, io, x| logs.read(io, x, log, 2, range)),
        Ok(())
    );
    let read = Event::Read {
        log,
        op: 2,
        result: Ok(100),
    };
    assert_eq!(rig.settle()?, [read]);
    let _: bool = must(rig.x_mut().release(into), "release")?;
    assert_eq!(rig.settle()?, [], "nothing more is reported");
    assert_eq!(rig.logs().flushed(log), Ok(1), "nothing flushed (W8)");
    assert_eq!(rig.call(|logs, io, x| logs.close(io, x)), Ok(()));
    assert_eq!(rig.settle()?, [Event::Closed]);
    // Closed, the set opens the pool again. The barrier wrote the table
    // block with op 2 as its target and op 1 flushed before its sync
    // failed; op 2 is read whole, written again and synced: the log is
    // open through it (C7, C11).
    found_whole(&mut rig, log, other)?;
    Ok(())
}

/// The pool of [`poisoned`] opened again: the first log with op 1 shown
/// flushed and op 2 its target, found whole; the second empty.
fn found_whole(rig: &mut TestRig, log: Log, other: Log) -> TestResult {
    let events = rig.open(Policy::Report)?;
    assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
    let (again, report) = TestRig::opened(&events, log.slot())?;
    let ends = (report.flushed(), report.target(), report.prefix());
    assert_eq!(ends, (1, 2, 2), "{report:?}");
    assert!(!report.held(), "{report:?}");
    let (_, beside) = TestRig::opened(&events, other.slot())?;
    assert_eq!((beside.prefix(), beside.held()), (0, false), "{beside:?}");
    assert_eq!(rig.append(again, 100, 9)?, 3);
    Ok(())
}

// The state table: `lost` returns any state to empty, a poisoned one too,
// reporting nothing; the pool then opens. The process ends: what it
// wrote stays, synced or not.
#[test]
fn a_poisoned_set_whose_process_ends_is_empty_and_opens_again() -> TestResult {
    let (mut rig, log, other) = poisoned()?;
    rig.io_mut().inner_mut().process_exit();
    rig.io_mut().lost();
    rig.call(|logs, _, x| logs.lost(x));
    assert_eq!(rig.settle()?, []);
    let not_open = Err(RefusedError::not_open());
    assert_eq!(rig.call(|logs, io, x| logs.close(io, x)), not_open);
    assert_eq!(rig.logs().flushed(log), Err(RefusedError::stale()));
    found_whole(&mut rig, log, other)?;
    Ok(())
}

/// Append an entry of 100 bytes to `log`, giving back its extent.
fn append_ok(rig: &mut TestRig, log: Log) -> TestResult<Result<(), RefusedError>> {
    let (extent, spans) = rig.entry(100, 3)?;
    let taken = rig.call(|logs, io, x| logs.append(io, x, log, &spans));
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    Ok(taken.map(|_| ()))
}

/// Append an entry sealed as op 3 of the log of identity 7.
fn sealed_ok(rig: &mut TestRig, log: Log) -> TestResult<Result<(), RefusedError>> {
    let (extent, spans) = rig.sealed(100, 3, 3, 0)?;
    let taken = rig.call(|logs, io, x| logs.append_sealed(io, x, log, &spans));
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    Ok(taken.map(|_| ()))
}

// From `units/room.rs`:
// The backend short of room (the outcome table's row "`Full` … tries
// again"): an operation the set has taken and the backend has no room
// for now is kept, tried again from the next `poll`, and completes. No
// call of its user's is needed, and none is refused for it.

#[test]
fn an_append_the_backend_has_no_room_for_is_written_when_it_has() -> TestResult {
    let (mut rig, log, from) = ready()?;
    rig.io_mut().set_room(Some(0));
    // Taken: its op is the log's last, though nothing was submitted.
    assert_eq!(rig.append(log, 100, 1)?, 1);
    assert_eq!((rig.io().outstanding(), rig.io_mut().refused()), (0, 1));
    assert_eq!(rig.logs().last(log), Ok(1));
    assert!(rig.logs().poll_due(), "something waits for room");
    // Still none: a poll changes nothing, and nothing is lost.
    rig.call(|logs, io, x| logs.poll(io, x));
    assert_eq!((rig.io().outstanding(), rig.io_mut().refused()), (0, 2));
    rig.io_mut().set_room(None);
    rig.call(|logs, io, x| logs.poll(io, x));
    assert_eq!(rig.io().outstanding(), 1, "submitted by the poll");
    assert_eq!(rig.count(from, Kind::WriteSpans), 1);
    rig.drive()?;
    let flushed = [Event::Landed { log, op: 1 }, Event::Flushed { log, op: 1 }];
    assert_eq!(rig.drain(), flushed);
    Ok(())
}

// From `units/surface.rs`:
// What the set's calls refuse at once (contract C12): each refusal
// typed, with nothing submitted and nothing held, and the call taken
// once what was wrong is put right.

// The state table: `close` is taken of a set that is ready or poisoned,
// and of no other.
#[test]
fn close_is_refused_while_a_pool_is_created_opened_or_closed() -> TestResult {
    let mut rig = TestRig::new(TestRig::sizes())?;
    let not_open = Err(RefusedError::not_open());
    assert_eq!(rig.call(|logs, io, x| logs.close(io, x)), not_open, "empty");
    must(
        rig.call(|logs, io, x| logs.create(io, x, "/pool")),
        "create",
    )?;
    assert_eq!(
        rig.call(|logs, io, x| logs.close(io, x)),
        not_open,
        "making"
    );
    // Nor once the file is open and the pool half made.
    for _ in 0..4 {
        rig.turn()?;
        assert_eq!(
            rig.call(|logs, io, x| logs.close(io, x)),
            not_open,
            "making"
        );
    }
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    let before = rig.submitted();
    assert_eq!(rig.call(|logs, io, x| logs.close(io, x)), Ok(()));
    assert_eq!(
        rig.call(|logs, io, x| logs.close(io, x)),
        not_open,
        "closing"
    );
    assert_eq!(rig.settle()?, vec![Event::Closed]);
    assert_eq!(rig.submitted(), before + 1, "the pool is closed once");
    must(
        rig.call(|logs, io, x| logs.open(io, x, "/pool", Policy::Report)),
        "open",
    )?;
    assert_eq!(
        rig.call(|logs, io, x| logs.close(io, x)),
        not_open,
        "opening"
    );
    for _ in 0..2 {
        rig.turn()?;
        assert_eq!(
            rig.call(|logs, io, x| logs.close(io, x)),
            not_open,
            "opening"
        );
    }
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    assert_eq!(rig.call(|logs, io, x| logs.close(io, x)), Ok(()));
    assert_eq!(rig.settle()?, vec![Event::Closed]);
    Ok(())
}

// The set's tokens are a range from the base its user gave: a completion
// with a token outside it is not the set's, and is left for its owner.
#[test]
fn a_completion_outside_the_sets_range_of_tokens_is_not_its_own() -> TestResult {
    let mut rig = TestRig::new(TestRig::sizes().with_token_base(5000))?;
    let (base, tokens) = (rig.config().token_base(), rig.config().tokens());
    assert_eq!((base, tokens), (5000, 77));
    must(
        rig.call(|logs, io, x| logs.create(io, x, "/pool")),
        "create",
    )?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    let log = rig.add(7)?;
    let _: u64 = rig.append(log, 100, 1)?;
    for token in [0, base - 1, base + tokens, u64::MAX] {
        let foreign = Completion::new(Token::new(token), 0);
        let taken = rig.call(|logs, io, x| logs.on_completion(io, x, foreign));
        assert!(!taken, "{token}");
    }
    // Every operation of the set bears a token of its range.
    let within = rig
        .io()
        .since(0)
        .all(|s| (base..base + tokens).contains(&s.token().get()));
    assert!(within);
    rig.drive()?;
    let flushed = [Event::Landed { log, op: 1 }, Event::Flushed { log, op: 1 }];
    assert_eq!(rig.drain(), flushed);
    Ok(())
}
