// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The tests of adding, removing, truncating, trimming and resetting a log
//! (`src/types/logs/logs_ops.rs`, contract C10).

use crate::utils_test::flight::{give, settle_keeping, token_of};
use crate::utils_test::must::must;
use crate::utils_test::probe::{
    CHUNKS, TABLE_AT, block_of, close, closed, entry_written, fill, flip, newest_table, try_append,
    written,
};
use crate::utils_test::read_back::read;
use crate::utils_test::reopened::reopened;
use crate::utils_test::review::{close_settled, op_1_unconfirmed};
use crate::utils_test::wide::{Wide, wide_append};
use longshore_common::io::Io;
use longshore_file::check::Kind;
use ultragraphdb_tool_bdd::TestResult;
use ultragraphdb_transactions_wal::{
    Copies, Event, Format, Log, Plain, Policy, RefusedError, TestRig,
};

/// Bytes of a block of the rig's pool.
const BLOCK: u32 = TestRig::BLOCK;

// From `units/change.rs`:
// Changes of a log's entry in the table (contract C10), records (C8),
// reads (C9), closing (C12) and poisoning (C11).

#[test]
fn a_truncated_log_ends_there_and_takes_appends_at_its_new_end() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    for fill in 1..=4 {
        let _: u64 = rig.append(log, 100, fill)?;
    }
    let _: Vec<Event> = rig.settle()?;
    assert_eq!(
        rig.call(|logs, io, x| logs.truncate(io, x, log, 5)),
        Err(RefusedError::range())
    );
    assert_eq!(rig.call(|logs, io, x| logs.truncate(io, x, log, 2)), Ok(()));
    let (extent, spans) = rig.entry(100, 9)?;
    let busy = rig.call(|logs, io, x| logs.append(io, x, log, &spans));
    assert_eq!(
        busy,
        Err(RefusedError::busy()),
        "no append until the truncation is durable"
    );
    assert_eq!(rig.settle()?, vec![Event::Truncated { log }]);
    assert_eq!(
        (rig.logs().last(log), rig.logs().flushed(log)),
        (Ok(2), Ok(2))
    );
    assert_eq!(
        rig.call(|logs, io, x| logs.append(io, x, log, &spans)),
        Ok(3)
    );
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    let _: Vec<Event> = rig.settle()?;
    let (result, bytes) = read(&mut rig, log, 3)?;
    assert_eq!(result, Ok(100));
    assert!(
        bytes[64..100].iter().all(|&b| b == 9),
        "the new entry, at the old one's place"
    );
    let (into, _) = rig.entry(100, 0)?;
    let gone = rig.call(|logs, io, x| logs.read(io, x, log, 4, (into, 0, BLOCK)));
    assert_eq!(gone, Err(RefusedError::range()));
    let _: bool = must(rig.x_mut().release(into), "release")?;
    Ok(())
}

#[test]
fn a_truncation_waits_for_the_logs_writes_in_flight() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    let _: u64 = rig.append(log, 100, 1)?;
    let _: u64 = rig.append(log, 100, 2)?;
    assert_eq!(rig.call(|logs, io, x| logs.truncate(io, x, log, 0)), Ok(()));
    let events = rig.settle()?;
    assert_eq!(events.last(), Some(&Event::Truncated { log }), "{events:?}");
    assert!(
        !events.iter().any(|e| matches!(e, Event::Flushed { .. })),
        "{events:?}"
    );
    assert_eq!(
        (rig.logs().last(log), rig.logs().flushed(log)),
        (Ok(0), Ok(0))
    );
    assert_eq!(rig.append(log, 100, 3)?, 1);
    let after = rig.settle()?;
    assert!(after.contains(&Event::Flushed { log, op: 1 }), "{after:?}");
    assert_eq!(read(&mut rig, log, 1)?.1[64], 3);
    Ok(())
}

#[test]
fn a_reset_log_is_empty_and_continues_after_the_op_given() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    let _: u64 = rig.append(log, 100, 1)?;
    let _: u64 = rig.append(log, 100, 2)?;
    let _: Vec<Event> = rig.settle()?;
    assert_eq!(
        rig.call(|logs, io, x| logs.reset(io, x, log, 1, 0)),
        Err(RefusedError::range())
    );
    assert_eq!(
        rig.call(|logs, io, x| logs.reset(io, x, log, 500, 0xabc)),
        Ok(())
    );
    assert_eq!(rig.settle()?, vec![Event::Reset { log }]);
    assert_eq!(
        (rig.logs().beginning(log), rig.logs().last(log)),
        (Ok(501), Ok(500))
    );
    assert_eq!(rig.logs().flushed(log), Ok(500));
    assert_eq!(rig.append(log, 100, 7)?, 501);
    let _: Vec<Event> = rig.settle()?;
    let (result, bytes) = read(&mut rig, log, 501)?;
    assert_eq!(result, Ok(100));
    // The parent given is the parent of the first entry.
    assert_eq!(bytes[16..24], 0xabc_u64.to_le_bytes());
    Ok(())
}

#[test]
fn a_log_is_removed_and_its_slot_and_identity_taken_again() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    let other = rig.add(8)?;
    assert_eq!(
        rig.call(|logs, io, x| logs.add(io, x, 0, 7)),
        Err(RefusedError::range()),
        "an identity twice"
    );
    assert_eq!(
        rig.call(|logs, io, x| logs.add(io, x, 0, 9)),
        Err(RefusedError::full()),
        "two slots"
    );
    assert_eq!(
        rig.call(|logs, io, x| logs.add(io, x, 1, 9)),
        Err(RefusedError::range()),
        "one class"
    );
    let _: u64 = rig.append(log, 100, 1)?;
    assert_eq!(rig.call(|logs, io, x| logs.remove(io, x, log)), Ok(()));
    let events = rig.settle()?;
    assert_eq!(events.last(), Some(&Event::Removed { log }), "{events:?}");
    let (extent, spans) = rig.entry(100, 2)?;
    assert_eq!(
        rig.call(|logs, io, x| logs.append(io, x, log, &spans)),
        Err(RefusedError::stale())
    );
    let again = rig.add(7)?;
    assert_ne!(again, log);
    assert_eq!(again.slot(), log.slot());
    assert_eq!(
        rig.call(|logs, io, x| logs.append(io, x, again, &spans)),
        Ok(1)
    );
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    let _: Vec<Event> = rig.settle()?;
    assert_eq!(read(&mut rig, again, 1)?.1[64], 2);
    assert_eq!(rig.logs().last(other), Ok(0));
    assert_eq!(rig.logs().record(again), Ok(&[][..]));
    Ok(())
}

#[test]
fn a_trim_above_flushed_is_refused_though_the_log_holds_the_op() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    let _: u64 = rig.append(log, 100, 1)?;
    let _: Vec<Event> = rig.settle()?;
    let _: u64 = rig.append(log, 100, 2)?;
    assert_eq!(
        (rig.logs().flushed(log), rig.logs().last(log)),
        (Ok(1), Ok(2))
    );
    assert_eq!(
        rig.call(|logs, io, x| logs.trim(io, x, log, 2)),
        Err(RefusedError::range()),
        "op 2 is appended, not flushed"
    );
    assert_eq!(rig.call(|logs, io, x| logs.trim(io, x, log, 1)), Ok(()));
    let events = rig.settle()?;
    assert!(events.contains(&Event::Trimmed { log }), "{events:?}");
    Ok(())
}

// From `units/empty.rs`:
// The corners of a log (contract C4, C10): a log with no entry through
// every call and an opening; a log of one entry trimmed to none; an
// entry that fills its chunk exactly, and one that ends a block short of
// it.

// C10: a trim through the last op leaves a log with no entry, which owns
// no chunk once the trim's barrier is done, and opens so.
#[test]
fn a_log_of_one_entry_trimmed_through_it_holds_none() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    fill(&mut rig, log, 1)?;
    assert_eq!(rig.logs().usage().chunks_free(), 7);
    assert_eq!(rig.call(|logs, io, x| logs.trim(io, x, log, 1)), Ok(()));
    assert_eq!(rig.settle()?, [Event::Trimmed { log }]);
    assert_eq!(rig.logs().usage().chunks_free(), 8);
    let ends = (
        rig.logs().beginning(log),
        rig.logs().last(log),
        rig.logs().flushed(log),
    );
    assert_eq!(ends, (Ok(2), Ok(1), Ok(1)));
    let (again, report) = reopened(&mut rig, log)?;
    let numbers = (
        report.first(),
        report.prefix(),
        report.flushed(),
        report.target(),
    );
    assert_eq!(numbers, (2, 1, 1, 1), "{report:?}");
    assert!(!report.held(), "{report:?}");
    // The chain goes on from op 1's `sum`, kept as the beginning's parent.
    assert_eq!(rig.append(again, 100, 2)?, 2);
    let _: Vec<Event> = rig.settle()?;
    let (_, whole) = reopened(&mut rig, log)?;
    assert_eq!((whole.first(), whole.prefix(), whole.held()), (2, 2, false));
    Ok(())
}

// From `units/events.rs`:
// Events (contract C12): every accepted operation reported exactly once
// and as its own, none lost by not being pulled, none of an op its log
// no longer holds; and the edges the first review of this code found.

#[test]
fn the_last_op_is_never_the_highest_number() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    let top = u64::MAX;
    assert_eq!(
        rig.call(|logs, io, x| logs.truncate(io, x, log, top)),
        Err(RefusedError::range())
    );
    assert_eq!(
        rig.call(|logs, io, x| logs.reset(io, x, log, top, 1)),
        Err(RefusedError::range())
    );
    assert_eq!(
        rig.call(|logs, io, x| logs.reset(io, x, log, top - 1, 1)),
        Err(RefusedError::range())
    );
    assert_eq!(
        rig.call(|logs, io, x| logs.reset(io, x, log, top - 2, 1)),
        Ok(())
    );
    assert_eq!(rig.settle()?, vec![Event::Reset { log }]);
    assert_eq!(rig.append(log, 100, 1)?, top - 1);
    let (extent, spans) = rig.entry(100, 2)?;
    assert_eq!(
        rig.call(|logs, io, x| logs.append(io, x, log, &spans)),
        Err(RefusedError::full())
    );
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    let _: Vec<Event> = rig.settle()?;
    // Its entry in the table verifies with ops at the edge.
    assert_eq!(
        rig.call(|logs, io, x| logs.trim(io, x, log, top - 1)),
        Ok(())
    );
    assert_eq!(rig.settle()?, vec![Event::Trimmed { log }]);
    let events = rig.reopen(Policy::Report)?;
    let (_, report) = TestRig::opened(&events, log.slot())?;
    assert_eq!(
        (report.first(), report.prefix(), report.held()),
        (top, top - 1, false)
    );
    Ok(())
}

#[test]
fn a_log_trimmed_through_its_last_op_goes_on_in_a_new_chunk() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 100, fill)?;
    }
    let _: Vec<Event> = rig.settle()?;
    assert_eq!(rig.call(|logs, io, x| logs.trim(io, x, log, 3)), Ok(()));
    assert_eq!(rig.settle()?, vec![Event::Trimmed { log }]);
    assert_eq!(
        (rig.logs().beginning(log), rig.logs().last(log)),
        (Ok(4), Ok(3))
    );
    // It owns no chunk: every one is free once the trim's barrier is done.
    assert_eq!(rig.logs().usage().chunks_free(), 8);
    let from = rig.submitted();
    assert_eq!(rig.append(log, 100, 4)?, 4);
    // Its next entry opens a chunk, at the chunk's first block (C4).
    let at = written(&rig, from, Kind::WriteSpans);
    assert_eq!(at.len(), 1, "{at:?}");
    assert_eq!(
        (at[0] - CHUNKS.0) % u64::from(TestRig::CHUNK_BLOCKS),
        0,
        "{at:?}"
    );
    assert_eq!(rig.logs().usage().chunks_free(), 7);
    let _: Vec<Event> = rig.settle()?;
    let events = rig.reopen(Policy::Report)?;
    let (_, report) = TestRig::opened(&events, log.slot())?;
    assert_eq!(
        (report.first(), report.prefix(), report.held()),
        (4, 4, false)
    );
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

/// A log with an entry whose write has completed in the backend and not
/// been told to the set, then `change` asked of it: nothing of the log is
/// reported before the set is told of the write, and the log beside it,
/// which then takes chunks, opens whole. What the log reported once the
/// set was told, and the log.
fn waits_for_the_write(
    change: fn(&mut TestRig, Log) -> Result<(), RefusedError>,
) -> TestResult<(Vec<Event>, Log)> {
    let (mut rig, log) = TestRig::with_log()?;
    let other = rig.add(8)?;
    let from = rig.submitted();
    let _: u64 = rig.append(log, 100, 1)?;
    let write = token_of(&rig, from, Kind::WriteSpans)?;
    let (_, kept) = settle_keeping(&mut rig, |s| s.token() == write)?;
    assert_eq!(kept.len(), 1, "the entry's write");
    assert_eq!(change(&mut rig, log), Ok(()));
    let (before, none) = settle_keeping(&mut rig, |_| false)?;
    assert!(none.is_empty(), "{none:?}");
    assert_eq!(
        TestRig::of_log(&before, log),
        [],
        "reported with the log's write in flight: {before:?}"
    );
    let mut after = give(&mut rig, kept);
    after.extend(rig.settle()?);
    let own = TestRig::of_log(&after, log);
    fill(&mut rig, other, 9)?;
    let events = rig.reopen(Policy::Report)?;
    let (_, report) = TestRig::opened(&events, other.slot())?;
    assert_eq!((report.prefix(), report.held()), (9, false), "{report:?}");
    Ok((own, log))
}

// C10: a reset waits for the log's entry writes in flight. Each reports
// once and as its own (W7): op 1's write landed, then the reset, which
// continues the log after op 1.
#[test]
fn a_reset_waits_for_the_logs_writes_in_flight() -> TestResult {
    let (events, log) =
        waits_for_the_write(|rig, log| rig.call(|logs, io, x| logs.reset(io, x, log, 1, 0)))?;
    assert_eq!(events, [Event::Landed { log, op: 1 }, Event::Reset { log }]);
    Ok(())
}

// C5, C10: so does a removal: it waits for every write of the log in
// flight, "each reporting as its own", and its change is reported once,
// and last: op 1's write landed, and `Landed` names op 1, as the holder
// of its span needs (C5). Ops start at 1: no event names op 0.
#[test]
fn a_removal_reports_the_write_it_waited_for_as_landed() -> TestResult {
    let (events, log) =
        waits_for_the_write(|rig, log| rig.call(|logs, io, x| logs.remove(io, x, log)))?;
    assert_eq!(
        events,
        [Event::Landed { log, op: 1 }, Event::Removed { log }]
    );
    Ok(())
}

// C12, W7: a change is refused while the last one's event waits to be
// taken, so that it cannot take that event's place; both are reported.
#[test]
fn a_change_waits_for_the_last_ones_event_to_be_taken() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    fill(&mut rig, log, 3)?;
    assert_eq!(rig.call(|logs, io, x| logs.truncate(io, x, log, 2)), Ok(()));
    rig.drive()?;
    let again = rig.call(|logs, io, x| logs.truncate(io, x, log, 1));
    assert_eq!(again, Err(RefusedError::busy()));
    let reset = rig.call(|logs, io, x| logs.reset(io, x, log, 5, 0));
    assert_eq!(reset, Err(RefusedError::busy()));
    assert_eq!(rig.drain(), vec![Event::Truncated { log }]);
    assert_eq!(rig.call(|logs, io, x| logs.truncate(io, x, log, 1)), Ok(()));
    assert_eq!(rig.settle()?, vec![Event::Truncated { log }]);
    assert_eq!(rig.logs().last(log), Ok(1));
    Ok(())
}

// From `units/formats.rs`:
// A format of the user's (contract C3, the spec's scenario of that name):
// a 256-byte header whose fields lie at offsets of its own, with
// checksums of 128 bits, through appends, a close and an opening; and
// what `Logs::new` refuses of a format, each with `ConfigError::format()`.

// A parent of the full 128 bits fits a format whose checksum has them.
#[test]
fn a_reset_takes_a_parent_as_wide_as_the_formats_sum() -> TestResult {
    let mut rig = TestRig::<Wide>::built(TestRig::limits(), TestRig::sizes(), 3, 512)?;
    must(
        rig.call(|logs, io, x| logs.create(io, x, "/pool")),
        "create",
    )?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    let log = rig.add(77)?;
    let parent = u128::MAX;
    assert_eq!(
        rig.call(|logs, io, x| logs.reset(io, x, log, 10, parent)),
        Ok(())
    );
    assert_eq!(rig.settle()?, vec![Event::Reset { log }]);
    let (op, entry) = wide_append(&mut rig, log, 300, 1)?;
    assert_eq!((op, Wide::parent(&entry)), (11, parent));
    let _: Vec<Event> = rig.settle()?;
    let events = rig.reopen(Policy::Report)?;
    let (_, report) = TestRig::opened(&events, 0)?;
    assert_eq!(
        (report.first(), report.prefix(), report.held()),
        (11, 11, false)
    );
    Ok(())
}

// From `units/holds.rs`:
// Holds (contract C7, C13): what holds a log besides a short prefix, what
// a held log's entry in the table is while it is held and once it is
// removed, and the table block opening writes over a copy it could not
// read.

// Layouts, C10: a slot that holds no log is all zero, its held log's mark gone.
#[test]
fn the_entry_of_a_slot_whose_held_log_was_removed_is_all_zero() -> TestResult {
    let (mut rig, a) = TestRig::with_log()?;
    let b = rig.add(8)?;
    for op in 1..=4 {
        let _: u64 = rig.append(a, 100, op)?;
        let _: u64 = rig.append(b, 100, op)?;
    }
    let _: Vec<Event> = rig.settle()?;
    close(&mut rig)?;
    flip(&mut rig, block_of(3), 80, 1)?;
    let events = rig.open(Policy::Report)?;
    let (held, report) = TestRig::opened(&events, a.slot())?;
    assert!(report.held() && report.prefix() == 2, "{report:?}");
    assert_eq!(rig.call(|logs, io, x| logs.remove(io, x, held)), Ok(()));
    assert_eq!(rig.settle()?, vec![Event::Removed { log: held }]);
    // A barrier of the log beside it writes the block both lie in.
    let from = rig.submitted();
    let (other, _) = TestRig::opened(&events, b.slot())?;
    assert_eq!(try_append(&mut rig, other, 5)?, Ok(5));
    let flushed = rig.settle()?;
    let wanted = Event::Flushed { log: other, op: 5 };
    assert!(flushed.contains(&wanted), "{flushed:?}");
    let entry = entry_written(&mut rig, from, a.slot())?;
    assert!(entry.iter().all(|byte| *byte == 0), "{entry:?}");
    let beside = entry_written(&mut rig, from, b.slot())?;
    assert_eq!(beside[..4], [1, 0, 0, 0], "the log beside it is there");
    Ok(())
}

// C7, C10: a held log is given up by a reset only at or above its target,
// and takes no trim.
#[test]
fn a_held_log_is_reset_only_from_its_target_and_not_trimmed() -> TestResult {
    let (mut rig, log) = closed(5)?;
    flip(&mut rig, block_of(3), 90, 2)?;
    let events = rig.open(Policy::Report)?;
    let (held, report) = TestRig::opened(&events, log.slot())?;
    assert!(report.held(), "{report:?}");
    assert_eq!((report.prefix(), report.target()), (2, 5), "{report:?}");
    let trim = rig.call(|logs, io, x| logs.trim(io, x, held, 1));
    assert_eq!(trim, Err(RefusedError::held()));
    for after in [2, 4] {
        let reset = rig.call(|logs, io, x| logs.reset(io, x, held, after, 0));
        assert_eq!(reset, Err(RefusedError::range()), "after {after}");
    }
    let reset = rig.call(|logs, io, x| logs.reset(io, x, held, 5, 0));
    assert_eq!(reset, Ok(()));
    assert_eq!(rig.settle()?, vec![Event::Reset { log: held }]);
    assert_eq!(try_append(&mut rig, held, 9)?, Ok(6));
    Ok(())
}

// From `units/limits.rs`:
// The bounds a call meets at run time (contract C9, C12, *Bounds*), each
// just inside, exactly at and just outside: the ops a read takes and the
// memory it reads into, a record's area, a log's entries quota, the entry
// writes in flight, the classes and identities `add` takes, and the
// length of a path. A refusal is typed, submits nothing and keeps no
// hold (C12, W7).

// C10, C12: `add` takes a class there is, and any identity no log of the
// set has: 0 and the highest too, each sealed into its entries.
#[test]
fn add_takes_the_classes_there_are_and_any_identity() -> TestResult {
    let (mut rig, first) = TestRig::with_log()?;
    for class in [1, u32::MAX] {
        let refused = rig.call(|logs, io, x| logs.add(io, x, class, 9));
        assert_eq!(refused, Err(RefusedError::range()), "class {class}");
    }
    must(rig.call(|logs, io, x| logs.remove(io, x, first)), "remove")?;
    assert_eq!(rig.settle()?, [Event::Removed { log: first }]);
    let (zero, top) = (rig.add(0)?, rig.add(u64::MAX)?);
    let before = rig.submitted();
    for identity in [0, u64::MAX] {
        let refused = rig.call(|logs, io, x| logs.add(io, x, 0, identity));
        assert_eq!(refused, Err(RefusedError::range()), "{identity} twice");
    }
    assert_eq!(rig.submitted(), before);
    for log in [zero, top] {
        assert_eq!(rig.append(log, 100, 1)?, 1);
    }
    let _: Vec<Event> = rig.settle()?;
    let events = rig.reopen(Policy::Report)?;
    for (log, identity) in [(zero, 0), (top, u64::MAX)] {
        let (again, report) = TestRig::opened(&events, log.slot())?;
        assert_eq!((report.prefix(), report.held()), (1, false), "{identity}");
        let (into, _) = rig.entry(100, 0)?;
        must(
            rig.call(|logs, io, x| logs.read(io, x, again, 1, (into, 0, BLOCK))),
            "read",
        )?;
        let _: Vec<Event> = rig.settle()?;
        let header = &rig.io_mut().buf(into.buf())[..Plain::HEADER];
        assert_eq!(Plain::log(header), identity);
        let _: bool = must(rig.x_mut().release(into), "release")?;
    }
    Ok(())
}

// From `units/ranges.rs`:
// The ops a change of a log's entry takes (contract C10), each at its
// ends: below, at and above them. A number outside is refused with
// `Range`, nothing submitted and the log as it was (C12); one inside is
// taken, reported once, and the log is then as C10 says, here and at the
// next opening.

/// A log of ops 1 to 6 of 100 bytes, each flushed, trimmed through op 2:
/// its beginning is op 3, and its last and its `flushed` op 6.
fn trimmed() -> TestResult<(TestRig, Log)> {
    let (mut rig, log) = TestRig::with_log()?;
    fill(&mut rig, log, 6)?;
    assert_eq!(rig.call(|logs, io, x| logs.trim(io, x, log, 2)), Ok(()));
    assert_eq!(rig.settle()?, [Event::Trimmed { log }]);
    assert_eq!(ends(&rig, log), (3, 6, 6));
    Ok((rig, log))
}

/// The log's beginning, last op and `flushed`.
fn ends(rig: &TestRig, log: Log) -> (u64, u64, u64) {
    let of = |r: Result<u64, RefusedError>| r.unwrap_or(u64::MAX);
    (
        of(rig.logs().beginning(log)),
        of(rig.logs().last(log)),
        of(rig.logs().flushed(log)),
    )
}

/// `call` refused with `Range`: nothing submitted, the log as it was, and
/// no change of it reported.
fn out_of_range(
    rig: &mut TestRig,
    log: Log,
    what: u64,
    call: impl FnOnce(&mut TestRig) -> Result<(), RefusedError>,
) -> TestResult {
    let (before, was) = (rig.submitted(), ends(rig, log));
    assert_eq!(call(rig), Err(RefusedError::range()), "{what}");
    assert_eq!(rig.submitted(), before, "{what}: nothing submitted");
    assert_eq!(ends(rig, log), was, "{what}");
    let changes = [
        Event::Truncated { log },
        Event::Trimmed { log },
        Event::Reset { log },
    ];
    let events = rig.settle()?;
    let changed = events.iter().any(|e| changes.contains(e));
    assert!(!changed, "{what}: {events:?}");
    Ok(())
}

// C10: `truncate(log, after)` for `after` from the op before the
// beginning to the last. The log ends at `after`, its `flushed` lowered
// to it, and an opening finds it so.
#[test]
fn a_truncation_takes_the_op_before_the_beginning_to_the_last() -> TestResult {
    // Taken: the op before the beginning (the log left empty), the
    // beginning (one entry), one inside, the last (nothing cut). RefusedError:
    // below the op before the beginning, above the last, the highest.
    let taken = [2, 3, 5, 6];
    for after in [0, 1, 2, 3, 5, 6, 7, u64::MAX] {
        let (mut rig, log) = trimmed()?;
        if !taken.contains(&after) {
            out_of_range(&mut rig, log, after, |r| {
                r.call(|logs, io, x| logs.truncate(io, x, log, after))
            })?;
            continue;
        }
        let truncated = rig.call(|logs, io, x| logs.truncate(io, x, log, after));
        assert_eq!(truncated, Ok(()), "after {after}");
        assert_eq!(rig.settle()?, [Event::Truncated { log }], "after {after}");
        assert_eq!(ends(&rig, log), (3, after, after), "after {after}");
        let events = rig.reopen(Policy::Report)?;
        let (again, report) = TestRig::opened(&events, log.slot())?;
        let found = (report.first(), report.prefix(), report.held());
        assert_eq!(found, (3, after, false), "after {after}: {report:?}");
        // Appends go on from the op after.
        assert_eq!(rig.append(again, 100, 9)?, after + 1, "after {after}");
    }
    Ok(())
}

// C10: `trim(log, through)` for `through` from the beginning to the
// log's `flushed`, and not to an op landed and not yet flushed.
#[test]
fn a_trim_takes_the_beginning_to_flushed() -> TestResult {
    // Taken: the beginning, one inside, `flushed` with an op after it.
    // RefusedError: the op before the beginning, the op landed above
    // `flushed`, the highest.
    let taken = [3, 4, 6];
    for through in [2, 3, 4, 6, 7, u64::MAX] {
        let (mut rig, log) = trimmed()?;
        // Op 7 lands; no barrier has run since.
        assert_eq!(rig.append(log, 100, 7)?, 7);
        rig.land_together()?;
        assert_eq!(ends(&rig, log), (3, 7, 6), "through {through}");
        if !taken.contains(&through) {
            out_of_range(&mut rig, log, through, |r| {
                r.call(|logs, io, x| logs.trim(io, x, log, through))
            })?;
            continue;
        }
        let trim = rig.call(|logs, io, x| logs.trim(io, x, log, through));
        assert_eq!(trim, Ok(()), "through {through}");
        let events = rig.settle()?;
        let own = [
            Event::Landed { log, op: 7 },
            Event::Flushed { log, op: 7 },
            Event::Trimmed { log },
        ];
        assert_eq!(TestRig::of_log(&events, log), own, "through {through}");
        assert_eq!(ends(&rig, log), (through + 1, 7, 7), "through {through}");
        let reopened = rig.reopen(Policy::Report)?;
        let (_, report) = TestRig::opened(&reopened, log.slot())?;
        let found = (report.first(), report.prefix(), report.held());
        assert_eq!(found, (through + 1, 7, false), "through {through}");
    }
    Ok(())
}

// C10: `reset(log, after, parent)` for `after` at or above the last op,
// with an op left after it: the last op is never the highest number.
#[test]
fn a_reset_takes_the_last_op_and_above() -> TestResult {
    // Taken: the last, one above, the highest that leaves an op after
    // the next. RefusedError: below the last, and the two highest.
    let top = u64::MAX;
    let taken = [6, 7, top - 2];
    for after in [5, 6, 7, top - 2, top - 1, top] {
        let (mut rig, log) = trimmed()?;
        if !taken.contains(&after) {
            out_of_range(&mut rig, log, after, |r| {
                r.call(|logs, io, x| logs.reset(io, x, log, after, 0))
            })?;
            continue;
        }
        let reset = rig.call(|logs, io, x| logs.reset(io, x, log, after, 0));
        assert_eq!(reset, Ok(()), "after {after}");
        assert_eq!(rig.settle()?, [Event::Reset { log }], "after {after}");
        assert_eq!(ends(&rig, log), (after + 1, after, after), "after {after}");
        let events = rig.reopen(Policy::Report)?;
        let (again, report) = TestRig::opened(&events, log.slot())?;
        let found = (report.first(), report.prefix(), report.target());
        assert_eq!(
            found,
            (after + 1, after, after),
            "after {after}: {report:?}"
        );
        assert!(!report.held(), "after {after}: {report:?}");
        assert_eq!(rig.append(again, 100, 9)?, after + 1, "after {after}");
    }
    Ok(())
}

// From `units/reopen.rs`:
// Opening (contract C7, C13): a restart reads only what the table names,
// finds everything reported flushed, takes nothing beyond the target or
// beyond a truncation, and holds a log whose table promises more than
// the disk gives.

#[test]
fn a_crash_before_a_truncations_barrier_leaves_the_log_as_it_was() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    for fill in 1..=4 {
        let _: u64 = rig.append(log, 100, fill)?;
    }
    let _: Vec<Event> = rig.settle()?;
    assert_eq!(rig.call(|logs, io, x| logs.truncate(io, x, log, 1)), Ok(()));
    // The truncation's barrier is not started when power is lost.
    rig.power_loss();
    let events = rig.open(Policy::Report)?;
    let (_, report) = TestRig::opened(&events, log.slot())?;
    assert_eq!(report.prefix(), 4, "as it was");
    assert!(!report.held());
    Ok(())
}

#[test]
fn trims_resets_and_removals_hold_across_a_restart() -> TestResult {
    let (mut rig, a) = TestRig::with_log()?;
    let b = rig.add(8)?;
    for fill in 1..=6 {
        let _: u64 = rig.append(a, 2 * BLOCK, fill)?;
        let _: Vec<Event> = rig.settle()?;
    }
    let _: u64 = rig.append(b, 100, 1)?;
    let _: Vec<Event> = rig.settle()?;
    assert_eq!(rig.call(|logs, io, x| logs.trim(io, x, a, 5)), Ok(()));
    assert_eq!(rig.call(|logs, io, x| logs.remove(io, x, b)), Ok(()));
    let _: Vec<Event> = rig.settle()?;
    rig.power_loss();
    let events = rig.open(Policy::Report)?;
    let (a2, report) = TestRig::opened(&events, a.slot())?;
    assert_eq!((report.first(), report.prefix()), (6, 6));
    assert!(
        !events
            .iter()
            .any(|e| matches!(e, Event::Opened { log, .. } if log.slot() == b.slot()))
    );
    assert_eq!(
        rig.call(|logs, io, x| logs.reset(io, x, a2, 500, 77)),
        Ok(())
    );
    let _: Vec<Event> = rig.settle()?;
    let fresh = rig.add(8)?;
    let _: u64 = rig.append(fresh, 100, 2)?;
    let _: Vec<Event> = rig.settle()?;
    rig.power_loss();
    let next = rig.open(Policy::Report)?;
    let (_, reset) = TestRig::opened(&next, a.slot())?;
    assert_eq!(
        (reset.first(), reset.prefix(), reset.target()),
        (501, 500, 500)
    );
    let (_, added) = TestRig::opened(&next, b.slot())?;
    assert_eq!((added.first(), added.prefix()), (1, 1));
    Ok(())
}

#[test]
fn a_log_added_where_a_held_log_was_removed_bears_no_mark_of_it() -> TestResult {
    let (mut rig, a) = TestRig::with_log()?;
    let b = rig.add(8)?;
    for fill in 1..=4 {
        let _: u64 = rig.append(a, 100, fill)?;
        let _: u64 = rig.append(b, 100, fill)?;
    }
    let _: Vec<Event> = rig.settle()?;
    must(rig.call(|logs, io, x| logs.close(io, x)), "close")?;
    let _: Vec<Event> = rig.settle()?;
    // Log a's first chunk is the pool's first: op 3 is its third block.
    let at = (4 + 2) * u64::from(BLOCK) + 80;
    must(
        rig.io_mut().inner_mut().corrupt_medium_bit("/pool", at, 1),
        "a bit",
    )?;
    let events = rig.open(Policy::Report)?;
    let (held, report) = TestRig::opened(&events, a.slot())?;
    assert!(report.held() && report.prefix() == 2, "{report:?}");
    // Its user gives the log up, and adds one in its place.
    assert_eq!(rig.call(|logs, io, x| logs.remove(io, x, held)), Ok(()));
    assert_eq!(rig.settle()?, vec![Event::Removed { log: held }]);
    let added = rig.add(9)?;
    assert_eq!(added.slot(), a.slot());
    // The block of the table both logs lie in verifies, the new log is
    // whole, and so is the log beside it.
    let next = rig.reopen(Policy::Report)?;
    assert!(
        !next.iter().any(|e| matches!(e, Event::Unreadable { .. })),
        "{next:?}"
    );
    let (_, fresh) = TestRig::opened(&next, added.slot())?;
    assert_eq!((fresh.held(), fresh.prefix()), (false, 0), "{fresh:?}");
    assert_eq!(fresh.table(), Copies::Two);
    let (_, beside) = TestRig::opened(&next, b.slot())?;
    assert_eq!((beside.held(), beside.prefix()), (false, 4), "{beside:?}");
    Ok(())
}

// From `units/repair.rs`:
// Repairs and holds (contract C7): a held log repaired from a copy of
// what it lost, the walk going on from it; an entry that cannot be the
// lost one refused; a corrupt entry of an open log repaired in place; a
// hold for a table block surviving the block's rewriting.

/// A set with one log of one flushed entry, closed, and a bit flipped in
/// copy `copy` of its table block: the log is found held through the
/// other copy.
fn held_through_one_copy(
    copy: u64,
) -> TestResult<(TestRig, Log, ultragraphdb_transactions_wal::Report)> {
    let (mut rig, log) = TestRig::with_log()?;
    let _: u64 = rig.append(log, 100, 1)?;
    let _: Vec<Event> = rig.settle()?;
    must(rig.call(|logs, io, x| logs.close(io, x)), "close")?;
    let _: Vec<Event> = rig.settle()?;
    // The table's one block is the second block of each copy of the
    // pool's own blocks, which lie on either side of the chunks.
    let chunks = 8 * u64::from(TestRig::CHUNK_BLOCKS) * u64::from(BLOCK);
    let side = (rig.config().pool_bytes() - chunks) / 2;
    let at = copy * (side + chunks) + u64::from(BLOCK) + 200;
    must(
        rig.io_mut().inner_mut().corrupt_medium_bit("/pool", at, 5),
        "a bit",
    )?;
    let events = rig.open(Policy::Report)?;
    let (held, report) = TestRig::opened(&events, log.slot())?;
    assert!(report.held() && report.table() == Copies::One, "{report:?}");
    Ok((rig, held, report))
}

#[test]
fn a_held_log_truncated_above_its_tables_flushed_is_flushed_to_its_end() -> TestResult {
    // One copy of the block shows the entry flushed, the one a barrier
    // wrote before it shows it as its target alone: whichever is lost,
    // the log its user accepts at its prefix reports that prefix flushed.
    let mut below = 0;
    for copy in 0..2 {
        let (mut rig, log, report) = held_through_one_copy(copy)?;
        assert_eq!((report.prefix(), report.target()), (1, 1), "{report:?}");
        below += u32::from(report.flushed() < report.prefix());
        assert_eq!(rig.call(|logs, io, x| logs.truncate(io, x, log, 1)), Ok(()));
        let events = rig.settle()?;
        assert!(events.contains(&Event::Truncated { log }), "{events:?}");
        assert_eq!(rig.logs().flushed(log), Ok(1), "copy {copy}: {events:?}");
        let reported = events.contains(&Event::Flushed { log, op: 1 });
        assert_eq!(reported, report.flushed() < 1, "copy {copy}: {events:?}");
    }
    assert_eq!(below, 1, "one copy shows the entry as its target alone");
    Ok(())
}

// From `units/review/holds.rs`:
// The review's findings on a hold resolved by its user: a truncation at
// a prefix above the entry's `flushed`, where the log's `flushed` and
// its window must follow the prefix.

/// The copy of the table block that a barrier did not write last: with it
/// damaged, an opening reads the newest from the other, and holds its
/// logs for the copy it lost.
fn older_table(rig: &TestRig) -> TestResult<u64> {
    let newest = newest_table(rig)?;
    Ok(if newest == TABLE_AT[0] {
        TABLE_AT[1]
    } else {
        TABLE_AT[0]
    })
}

/// R8: a held log with entries above F in its prefix, resolved by a truncation at its prefix.
#[test]
#[expect(
    clippy::shadow_unrelated,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
fn r8_a_resolved_hold_with_a_prefix_above_flushed() -> TestResult {
    let (mut rig, log) = op_1_unconfirmed()?;
    // The older copy of the table block does not verify: the newest is
    // read from one copy, and shows op 1 as its target alone.
    let older = older_table(&rig)?;
    rig.power_loss();
    must(
        rig.io_mut()
            .inner_mut()
            .corrupt_medium_bit("/pool", older * u64::from(BLOCK) + 200, 5),
        "a bit",
    )?;
    let events = rig.open(Policy::Report)?;
    let (held, report) = TestRig::opened(&events, log.slot())?;
    eprintln!("R8 report {report:?}");
    assert!(
        report.held() && report.prefix() == 1 && report.flushed() == 0,
        "{report:?}"
    );
    assert_eq!(
        rig.call(|logs, io, x| logs.truncate(io, x, held, 1)),
        Ok(())
    );
    let ev = rig.settle()?;
    eprintln!(
        "R8 after truncate: {ev:?}; last {:?} flushed {:?}",
        rig.logs().last(held),
        rig.logs().flushed(held)
    );
    for _ in 0..5 {
        rig.turn()?;
    }
    let later = rig.events_mut().clone();
    eprintln!(
        "R8 later: {:?}; last {:?} flushed {:?}",
        later,
        rig.logs().last(held),
        rig.logs().flushed(held)
    );
    let n = rig.io().submitted();
    let ev = close_settled(&mut rig)?;
    let kinds: Vec<_> = rig.io().since(n).map(|s| s.describe().0).collect();
    eprintln!("R8 close_settled: {ev:?} ops {kinds:?}");
    let next = rig.open(Policy::Report)?;
    let (_, r) = TestRig::opened(&next, log.slot())?;
    eprintln!("R8 next: {r:?}");
    assert_eq!(r.flushed(), 1, "a close_settled confirms: no tail unjudged");
    Ok(())
}

/// R14: a hold resolved by a truncation at a prefix a window above F: appends are refused for ever.
#[test]
#[expect(
    clippy::let_underscore_must_use,
    clippy::let_underscore_untyped,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
fn r14_a_resolved_hold_refuses_appends_with_window() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 2 * BLOCK, fill)?;
    }
    rig.land_together()?;
    rig.call(|logs, io, x| logs.poll(io, x));
    rig.land_together()?;
    rig.land_together()?;
    assert_eq!(rig.logs().flushed(log), Ok(3));
    let older = older_table(&rig)?;
    rig.power_loss();
    must(
        rig.io_mut()
            .inner_mut()
            .corrupt_medium_bit("/pool", older * u64::from(BLOCK) + 200, 5),
        "a bit",
    )?;
    let events = rig.open(Policy::Report)?;
    let (held, report) = TestRig::opened(&events, log.slot())?;
    eprintln!("R14 report {report:?}");
    assert!(
        report.held() && report.prefix() == 3 && report.flushed() == 0,
        "{report:?}"
    );
    assert_eq!(
        rig.call(|logs, io, x| logs.truncate(io, x, held, 3)),
        Ok(())
    );
    let resolved = rig.settle()?;
    assert!(
        resolved.contains(&Event::Truncated { log: held }),
        "{resolved:?}"
    );
    assert!(
        resolved.contains(&Event::Flushed { log: held, op: 3 }),
        "{resolved:?}"
    );
    // Every append after is taken, each the next op: the window is
    // measured from the `flushed` the truncation left, at the prefix.
    for op in 4..=8 {
        let (extent, spans) = rig.entry(2 * BLOCK, 9)?;
        let taken = rig.call(|logs, io, x| logs.append(io, x, held, &spans));
        let _ = rig.x_mut().release(extent);
        let ev = rig.settle()?;
        eprintln!(
            "R14 append: {taken:?} events {ev:?} flushed {:?}",
            rig.logs().flushed(held)
        );
        assert_eq!(taken, Ok(op), "append {op} was not taken");
    }
    Ok(())
}

// From `units/surface.rs`:
// What the set's calls refuse at once (contract C12): each refusal
// typed, with nothing submitted and nothing held, and the call taken
// once what was wrong is put right.

// A parent is a checksum of the log's format: `Plain`'s has 64 bits, and
// an entry sealed after a wider one could not hold it. Taken, the log
// would flush that entry and be found without it.
#[test]
fn a_reset_refuses_a_parent_wider_than_the_formats_sum() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    let wide = (1u128 << 64) | 5;
    assert_eq!(
        rig.call(|logs, io, x| logs.reset(io, x, log, 10, wide)),
        Err(RefusedError::range())
    );
    assert_eq!(rig.settle()?, vec![]);
    assert_eq!(
        (rig.logs().beginning(log), rig.logs().last(log)),
        (Ok(1), Ok(0))
    );
    // The widest that fits.
    let widest = u128::from(u64::MAX);
    assert_eq!(
        rig.call(|logs, io, x| logs.reset(io, x, log, 10, widest)),
        Ok(())
    );
    assert_eq!(rig.settle()?, vec![Event::Reset { log }]);
    assert_eq!(rig.append(log, 100, 1)?, 11);
    rig.drive()?;
    let flushed = [
        Event::Landed { log, op: 11 },
        Event::Flushed { log, op: 11 },
    ];
    assert_eq!(rig.drain(), flushed);
    let events = rig.reopen(Policy::Report)?;
    let (_, report) = TestRig::opened(&events, log.slot())?;
    assert_eq!(
        (report.first(), report.prefix(), report.held()),
        (11, 11, false),
        "{report:?}"
    );
    Ok(())
}
