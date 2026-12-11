// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The tests of appending (`src/types/logs/logs_append.rs`, contract C5): entries in a chain,
//! sealed or checked against it, placed in their chunks, and what is refused.

use crate::utils_test::full_area::full;
use crate::utils_test::must::must;
use crate::utils_test::plan::{class, sizes};
use crate::utils_test::probe::{CHUNKS, fill, sum_of, written};
use crate::utils_test::read_back::read;
use crate::utils_test::reopened::reopened;
use longshore_common::io::{Completion, Io, Token};
use longshore_common::io::extents::Extent;
use longshore_file::{FileError, Span};
use longshore_file::check::Kind;
use ultragraphdb_tool_bdd::{Context, TestError, TestResult};
use ultragraphdb_transactions_wal::{Copies, Event, Format, Log, LogClass, Plain, PlainBody, Policy, RefusedError, Report, TestRig, WalError, WalSizes};

// From `units/empty.rs`:
// The corners of a log (contract C4, C10): a log with no entry through
// every call and an opening; a log of one entry trimmed to none; an
// entry that fills its chunk exactly, and one that ends a block short of
// it.
/// A set whose entries are up to a chunk of eight blocks, in a window of
/// two; a log of it.
fn of_whole_chunks() -> TestResult<(TestRig, Log)> {
    let chunk = u64::from(TestRig::CHUNK_BLOCKS) * u64::from(TestRig::BLOCK);
    let class = LogClass::new(2, TestRig::CHUNK_BLOCKS * TestRig::BLOCK, 2 * chunk).with_chunks(4);
    let mut rig = TestRig::new(WalSizes::new(chunk, 8).with_class(class))?;
    must(rig.call(|logs, io, x| logs.create(io, x, "/pool")), "create")?;
    assert_eq!(rig.settle()?, [Event::Ready]);
    let log = rig.add(7)?;
    Ok((rig, log))
}

// C4: an entry of a chunk's eight blocks fills it exactly; the next goes
// to a new chunk, with no dead space between. One of seven blocks leaves
// one, which an entry of one block fills and one of two does not.
#[test]
fn an_entry_fills_its_chunk_exactly_or_ends_a_block_short() -> TestResult {
    let (mut rig, log) = of_whole_chunks()?;
    let from = rig.submitted();
    let chunk = TestRig::CHUNK_BLOCKS * TestRig::BLOCK;
    // A whole chunk, twice; seven blocks and one; seven blocks and two.
    let sizes = [chunk, chunk, 7 * TestRig::BLOCK, 100, 7 * TestRig::BLOCK, 2 * TestRig::BLOCK];
    for (op, size) in (1..).zip(sizes) {
        if op == 6 {
            // Four chunks are the quota: the first two are trimmed away,
            // and free once the trim's barrier is done.
            assert_eq!(rig.call(|logs, io, x| logs.trim(io, x, log, 2)), Ok(()));
            assert_eq!(rig.settle()?, [Event::Trimmed { log }]);
        }
        assert_eq!(rig.append(log, size, 1)?, op);
        let _: Vec<Event> = rig.settle()?;
    }
    // Where each entry starts: its chunk, and its block in that chunk.
    let blocks = u64::from(TestRig::CHUNK_BLOCKS);
    let at: Vec<(u64, u64)> = written(&rig, from, Kind::WriteSpans)
        .iter()
        .map(|b| ((b - CHUNKS.0) / blocks, (b - CHUNKS.0) % blocks))
        .collect();
    let offsets: Vec<u64> = at.iter().map(|a| a.1).collect();
    // Each at a chunk's start but op 4, in the block op 3 left.
    assert_eq!(offsets, [0, 0, 0, 7, 0, 0], "{at:?}");
    let chunks: Vec<u64> = at.iter().map(|a| a.0).collect();
    assert_ne!(chunks[0], chunks[1], "a whole chunk leaves no room: {at:?}");
    assert_eq!(chunks[2], chunks[3], "op 4 fills op 3's chunk: {at:?}");
    assert_ne!(chunks[3], chunks[4], "{at:?}");
    assert_ne!(
        chunks[4], chunks[5],
        "one block left, and two needed: {at:?}"
    );
    let (_, report) = reopened(&mut rig, log)?;
    let found = (report.first(), report.prefix(), report.held());
    assert_eq!(found, (3, 6, false), "{report:?}");
    Ok(())
}

// From `units/events.rs`:
// Events (contract C12): every accepted operation reported exactly once
// and as its own, none lost by not being pulled, none of an op its log
// no longer holds; and the edges the first review of this code found.
#[test]
fn an_entry_that_does_not_fit_its_chunks_end_opens_the_next() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    // A chunk of eight blocks: three entries of two, one of one, and the
    // next of two does not fit the block that is left.
    let sizes = [2 * TestRig::BLOCK, 2 * TestRig::BLOCK, 2 * TestRig::BLOCK, 100, 2 * TestRig::BLOCK];
    let from = rig.submitted();
    for (fill, size) in (1..).zip(sizes) {
        let _: u64 = rig.append(log, size, fill)?;
        let _: Vec<Event> = rig.settle()?;
    }
    // Ops 1 to 4 at blocks 0, 2, 4 and 6 of the log's first chunk; op 5
    // at the start of another, the first chunk's last block left dead.
    let blocks = u64::from(TestRig::CHUNK_BLOCKS);
    let at: Vec<(u64, u64)> = written(&rig, from, Kind::WriteSpans)
        .iter()
        .map(|b| ((b - CHUNKS.0) / blocks, (b - CHUNKS.0) % blocks))
        .collect();
    let offsets: Vec<u64> = at.iter().map(|a| a.1).collect();
    assert_eq!(offsets, [0, 2, 4, 6, 0], "{at:?}");
    assert!(at[..4].iter().all(|a| a.0 == at[0].0), "{at:?}");
    assert_ne!(at[4].0, at[0].0, "{at:?}");
    let events = rig.reopen(Policy::Report)?;
    let (again, report) = TestRig::opened(&events, log.slot())?;
    assert_eq!((report.prefix(), report.held()), (5, false));
    let (extent, _) = rig.entry(100, 0)?;
    for (op, size) in (1..).zip(sizes) {
        let into = (extent, 0, 2 * TestRig::BLOCK);
        assert_eq!(
            rig.call(|logs, io, x| logs.read(io, x, again, op, into)),
            Ok(())
        );
        let result = Ok(size);
        let read = Event::Read {
            log: again,
            op,
            result,
        };
        assert_eq!(rig.settle()?, [read], "op {op}");
    }
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    Ok(())
}

// From `units/limits.rs`:
// The bounds a call meets at run time (contract C9, C12, *Bounds*), each
// just inside, exactly at and just outside: the ops a read takes and the
// memory it reads into, a record's area, a log's entries quota, the entry
// writes in flight, the classes and identities `add` takes, and the
// length of a path. A refusal is typed, submits nothing and keeps no
// hold (C12, W7).
/// A set whose logs hold at most `entries` entries each, in quotas of
/// four chunks of eight blocks; a log of it.
fn with_entries(entries: u32) -> TestResult<(TestRig, ultragraphdb_transactions_wal::Log)> {
    let class = LogClass::new(2, 2 * TestRig::BLOCK, 6 * u64::from(TestRig::BLOCK))
        .with_chunks(4)
        .with_entries(entries);
    let mut rig = TestRig::new(WalSizes::new(8 * u64::from(TestRig::BLOCK), 8).with_class(class))?;
    must(rig.call(|logs, io, x| logs.create(io, x, "/pool")), "create")?;
    assert_eq!(rig.settle()?, [Event::Ready]);
    let log = rig.add(7)?;
    Ok((rig, log))
}

// *Bounds*: a log whose beginning to end holds its entries quota refuses
// an append with `Full` until a trim, though its chunk has room.
#[test]
fn a_log_at_its_entries_quota_is_full_until_it_trims() -> TestResult {
    for entries in [1u8, 4] {
        let (mut rig, log) = with_entries(u32::from(entries))?;
        fill(&mut rig, log, entries)?;
        let (extent, spans) = rig.entry(100, 9)?;
        let before = rig.submitted();
        let full = rig.call(|logs, io, x| logs.append(io, x, log, &spans));
        assert_eq!(full, Err(RefusedError::full()), "{entries}");
        assert_eq!(rig.submitted(), before, "{entries}");
        assert_eq!(rig.logs().usage().chunks_free(), 7, "one chunk, with room");
        assert_eq!(rig.call(|logs, io, x| logs.trim(io, x, log, 1)), Ok(()));
        assert_eq!(rig.settle()?, [Event::Trimmed { log }]);
        let next = u64::from(entries) + 1;
        let taken = rig.call(|logs, io, x| logs.append(io, x, log, &spans));
        assert_eq!(taken, Ok(next), "{entries}");
        let _: bool = must(rig.x_mut().release(extent), "release")?;
        // At the quota again.
        let _: Vec<Event> = rig.settle()?;
        let (more, again) = rig.entry(100, 10)?;
        let refused = rig.call(|logs, io, x| logs.append(io, x, log, &again));
        assert_eq!(refused, Err(RefusedError::full()), "{entries}");
        let _: bool = must(rig.x_mut().release(more), "release")?;
    }
    Ok(())
}

// *Bounds*: entry writes in flight, over every log, up to `with_writes`;
// one more is `Busy`, and taken once one has completed.
#[test]
fn entry_writes_in_flight_are_at_most_those_planned() -> TestResult {
    let mut rig = TestRig::new(TestRig::sizes().with_writes(2))?;
    must(rig.call(|logs, io, x| logs.create(io, x, "/pool")), "create")?;
    assert_eq!(rig.settle()?, [Event::Ready]);
    let (a, b) = (rig.add(7)?, rig.add(8)?);
    assert_eq!(rig.append(a, 100, 1)?, 1);
    assert_eq!(rig.append(b, 100, 1)?, 1);
    assert_eq!(rig.logs().usage().writes(), 2);
    for log in [a, b] {
        let (extent, spans) = rig.entry(100, 2)?;
        let before = rig.submitted();
        let busy = rig.call(|logs, io, x| logs.append(io, x, log, &spans));
        assert_eq!(busy, Err(RefusedError::busy()));
        assert_eq!(rig.submitted(), before);
        assert_eq!(rig.x().holds(extent), Some(1), "no hold kept");
        let _: bool = must(rig.x_mut().release(extent), "release")?;
    }
    assert_eq!(rig.logs().last(a), Ok(1));
    rig.land_together()?;
    assert_eq!(rig.logs().usage().writes(), 0);
    assert_eq!(rig.append(a, 100, 2)?, 2);
    assert_eq!(rig.append(b, 100, 2)?, 2);
    let _: Vec<Event> = rig.settle()?;
    assert_eq!((rig.logs().flushed(a), rig.logs().flushed(b)), (Ok(2), Ok(2)));
    Ok(())
}

// From `units/log.rs`:
// Appending and flushing (contract C5, C6): ops in a chain, one sync for
// every log, the window and the quotas.
#[test]
fn entries_are_appended_in_a_chain_and_flushed_by_one_barrier() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    let from = rig.submitted();
    assert_eq!(rig.append(log, 100, 1)?, 1);
    assert_eq!(rig.append(log, 5000, 2)?, 2);
    assert_eq!(rig.append(log, 4096, 3)?, 3);
    assert_eq!(rig.logs().last(log), Ok(3));
    assert_eq!(rig.logs().flushed(log), Ok(0));
    let usage = rig.logs().usage();
    assert_eq!((usage.logs(), usage.writes(), usage.reads()), (1, 3, 0));
    // One block, two and one: four of the first chunk's eight.
    assert_eq!(usage.chunks_free(), 7, "one of eight chunks is the log's");
    // The three writes complete before the set hears of any (C6: one
    // barrier takes everything a turn landed).
    rig.land_together()?;
    let events = rig.settle()?;
    // Rises not yet taken are reported as one, the highest (C6, C12).
    let flushed = [Event::Landed { log, op: 3 }, Event::Flushed { log, op: 3 }];
    assert_eq!(events, flushed);
    assert_eq!(rig.logs().flushed(log), Ok(3));
    // Three entry writes; then two barriers, each the table's one block
    // and a sync: the one that flushes all three, and the one its rise
    // makes due at once to confirm it (C6, *Confirming*).
    assert_eq!(rig.count(from, Kind::WriteSpans), 3);
    assert_eq!(rig.count(from, Kind::Write), 2, "a table block a barrier");
    assert_eq!(rig.count(from, Kind::Sync), 2);
    Ok(())
}

#[test]
fn an_append_is_refused_beyond_the_window_and_taken_after_a_flush() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    // The window is six blocks: three entries of two reach it exactly.
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 2 * TestRig::BLOCK, fill)?;
    }
    let (extent, spans) = rig.entry(2 * TestRig::BLOCK, 4)?;
    let before = rig.submitted();
    let refused = rig.call(|logs, io, x| logs.append(io, x, log, &spans));
    assert_eq!(refused, Err(RefusedError::window()));
    assert_eq!(rig.submitted(), before, "nothing submitted");
    assert_eq!(rig.x().holds(extent), Some(1), "no hold kept");
    assert_eq!(rig.logs().last(log), Ok(3));
    let _: Vec<Event> = rig.settle()?;
    let taken = rig.call(|logs, io, x| logs.append(io, x, log, &spans));
    assert_eq!(taken, Ok(4));
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    rig.land_together()?;
    let flushed = [Event::Landed { log, op: 4 }, Event::Flushed { log, op: 4 }];
    assert_eq!(rig.settle()?, flushed);
    Ok(())
}

// C4, C6: distances along a log count the dead space a chunk's end
// leaves. Seven entries of a block, flushed, leave one block of the first
// chunk; an entry of two goes to the next chunk, and the block left is
// counted in the window as if written.
#[test]
fn the_window_counts_the_dead_space_a_chunks_end_leaves() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    for fill in 1..=7 {
        let _: u64 = rig.append(log, 100, fill)?;
        let _: Vec<Event> = rig.settle()?;
    }
    assert_eq!(rig.logs().flushed(log), Ok(7));
    // One dead block and two: three of the six. Then five.
    assert_eq!(rig.append(log, 2 * TestRig::BLOCK, 8)?, 8);
    assert_eq!(rig.append(log, 2 * TestRig::BLOCK, 9)?, 9);
    // Two more would be seven, one beyond the window; without the dead
    // block they would be six, and taken.
    let (extent, spans) = rig.entry(2 * TestRig::BLOCK, 10)?;
    let before = rig.submitted();
    let refused = rig.call(|logs, io, x| logs.append(io, x, log, &spans));
    assert_eq!(refused, Err(RefusedError::window()));
    assert_eq!(rig.submitted(), before);
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    // One block more is six, exactly the window.
    assert_eq!(rig.append(log, 100, 10)?, 10);
    let _: Vec<Event> = rig.settle()?;
    assert_eq!(rig.logs().flushed(log), Ok(10));
    Ok(())
}

#[test]
fn a_log_at_its_quota_is_full_until_it_trims() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    // Four chunks of eight blocks: sixteen entries of two blocks.
    for n in 1..=16u64 {
        assert_eq!(rig.append(log, 2 * TestRig::BLOCK, 9)?, n);
        let _: Vec<Event> = rig.settle()?;
    }
    let (extent, spans) = rig.entry(2 * TestRig::BLOCK, 9)?;
    let before = rig.submitted();
    let full = rig.call(|logs, io, x| logs.append(io, x, log, &spans));
    assert_eq!(full, Err(RefusedError::full()));
    assert_eq!(rig.submitted(), before, "nothing submitted");
    // Its four chunks are the log's, the other four free (C4).
    assert_eq!(rig.logs().usage().chunks_free(), 4);
    // The other log appends as before.
    let other = rig.add(8)?;
    assert_eq!(rig.append(other, 100, 1)?, 1);
    let _: Vec<Event> = rig.settle()?;
    // Trimming the first chunk's entries frees it once its barrier is done.
    assert_eq!(rig.call(|logs, io, x| logs.trim(io, x, log, 4)), Ok(()));
    let still = rig.call(|logs, io, x| logs.append(io, x, log, &spans));
    assert_eq!(
        still,
        Err(RefusedError::full()),
        "a dropped chunk is the log's until its barrier"
    );
    assert_eq!(rig.settle()?, vec![Event::Trimmed { log }]);
    assert_eq!(rig.logs().beginning(log), Ok(5));
    let taken = rig.call(|logs, io, x| logs.append(io, x, log, &spans));
    assert_eq!(taken, Ok(17));
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    Ok(())
}

#[test]
fn a_sealed_entry_is_taken_only_in_the_chain() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    let other = rig.add(7 + 1)?;
    // Sealed by one log, with the first op and its identity.
    let (extent, spans) = rig.entry(300, 5)?;
    assert_eq!(rig.call(|logs, io, x| logs.append(io, x, log, &spans)), Ok(1));
    let _: Vec<Event> = rig.settle()?;
    // Another identity: not the other log's entry.
    let refused = rig.call(|logs, io, x| logs.append_sealed(io, x, other, &spans));
    assert_eq!(refused, Err(RefusedError::chain()));
    // The same op twice: not the next.
    let again = rig.call(|logs, io, x| logs.append_sealed(io, x, log, &spans));
    assert_eq!(again, Err(RefusedError::chain()));
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    assert_eq!(rig.settle()?, vec![]);
    Ok(())
}

#[test]
fn spans_that_are_no_entry_are_refused() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    // Larger than the class's largest entry.
    let (wide, three) = rig.entry(3 * TestRig::BLOCK, 1)?;
    let large = rig.call(|logs, io, x| logs.append(io, x, log, &three));
    assert_eq!(large, Err(RefusedError::too_large()));
    let _: bool = must(rig.x_mut().release(wide), "release")?;
    // A size that fills one block, in spans of two.
    let (extent, spans) = rig.entry(2 * TestRig::BLOCK, 1)?;
    rig.io_mut().buf(extent.buf())[40..44].copy_from_slice(&100u32.to_le_bytes());
    let refused = rig.call(|logs, io, x| logs.append(io, x, log, &spans));
    assert_eq!(refused, Err(RefusedError::unaligned()));
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    assert_eq!(
        rig.call(|logs, io, x| logs.append(io, x, log, &[])),
        Err(RefusedError::unaligned())
    );
    Ok(())
}

// From `units/sealed.rs`:
// `append_sealed` (contract C5): an entry already sealed is taken only if
// its op is the next, its parent the last `sum`, its identity the log's
// and both its checksums hold; anything else is `Chain`, with nothing
// submitted and nothing held. One that is taken is written as it is,
// flushed, read back and found again.
/// An entry of 300 bytes filled with `fill`, sealed with `op`, `parent`
/// and `identity`; then `spoil`ed, a byte of it flipped, if given.
fn sealed_as(
    rig: &mut TestRig,
    (op, parent, identity): (u64, u128, u64),
    spoil: Option<usize>,
) -> TestResult<(Extent, [Span; 1])> {
    let (extent, spans) = rig.entry(300, 5)?;
    let bytes = &mut rig.io_mut().buf(extent.buf())[..300];
    let (header, body) = bytes.split_at_mut(Plain::HEADER);
    let mut fed = PlainBody::default();
    Plain::body_add(&mut fed, body);
    Plain::seal(header, &fed, op, parent, identity);
    if let Some(at) = spoil {
        bytes[at] ^= 0x10;
    }
    Ok((extent, spans))
}

/// A log of identity 7 with ops 1 and 2, flushed; the `sum` of op 2.
fn two_ops() -> TestResult<(TestRig, Log, u128)> {
    let (mut rig, log) = TestRig::with_log()?;
    for fill in 1..=2 {
        let _: u64 = rig.append(log, 100, fill)?;
        let _: Vec<Event> = rig.settle()?;
    }
    let last = sum_of(&mut rig, log, 2)?;
    Ok((rig, log, last))
}

#[test]
fn a_sealed_entry_that_does_not_chain_is_refused() -> TestResult {
    let (mut rig, log, last) = two_ops()?;
    // (what, op, parent, identity, the byte spoiled): each but one thing
    // right.
    let cases = [
        ("an op already the log's", 2, last, 7, None),
        ("an op after a gap", 4, last, 7, None),
        ("the highest op", u64::MAX, last, 7, None),
        ("another parent", 3, last ^ 1, 7, None),
        ("the parent of the first entry", 3, 0, 7, None),
        ("another identity", 3, last, 8, None),
        ("its header's checksum", 3, last, 7, Some(50)),
        ("its body's checksum", 3, last, 7, Some(200)),
    ];
    for (what, op, parent, identity, spoil) in cases {
        let (extent, spans) = sealed_as(&mut rig, (op, parent, identity), spoil)?;
        let before = rig.submitted();
        let refused = rig.call(|logs, io, x| logs.append_sealed(io, x, log, &spans));
        assert_eq!(refused, Err(RefusedError::chain()), "{what}");
        assert_eq!(rig.submitted(), before, "{what}: nothing submitted");
        assert_eq!(rig.x().holds(extent), Some(1), "{what}: no hold kept");
        assert_eq!(rig.logs().last(log), Ok(2), "{what}");
        let _: bool = must(rig.x_mut().release(extent), "release")?;
    }
    assert_eq!(rig.settle()?, [], "nothing reported");
    Ok(())
}

#[test]
fn a_sealed_entry_that_chains_is_appended_as_it_is() -> TestResult {
    let (mut rig, log, last) = two_ops()?;
    let (extent, spans) = sealed_as(&mut rig, (3, last, 7), None)?;
    let sealed = rig.io_mut().buf(extent.buf())[..300].to_vec();
    let taken = rig.call(|logs, io, x| logs.append_sealed(io, x, log, &spans));
    assert_eq!(taken, Ok(3));
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    rig.land_together()?;
    let flushed = [Event::Landed { log, op: 3 }, Event::Flushed { log, op: 3 }];
    assert_eq!(rig.settle()?, flushed);
    // Its `sum` is the next entry's parent: the chain goes on from it.
    let sum = Plain::sum(&sealed[..Plain::HEADER]);
    assert_eq!(sum_of(&mut rig, log, 3)?, sum);
    let (next, more) = sealed_as(&mut rig, (4, sum, 7), None)?;
    let after = rig.call(|logs, io, x| logs.append_sealed(io, x, log, &more));
    assert_eq!(after, Ok(4));
    let _: bool = must(rig.x_mut().release(next), "release")?;
    let _: Vec<Event> = rig.settle()?;
    let events = rig.reopen(Policy::Report)?;
    let (again, report) = TestRig::opened(&events, log.slot())?;
    assert_eq!((report.prefix(), report.held()), (4, false), "{report:?}");
    // Read back byte for byte: the set wrote it unchanged.
    let (into, _) = rig.entry(100, 0)?;
    let range = (into, 0, 4096);
    must(
        rig.call(|logs, io, x| logs.read(io, x, again, 3, range)),
        "read",
    )?;
    let read = Event::Read {
        log: again,
        op: 3,
        result: Ok(300),
    };
    assert_eq!(rig.settle()?, [read]);
    assert_eq!(rig.io_mut().buf(into.buf())[..300], sealed[..]);
    let _: bool = must(rig.x_mut().release(into), "release")?;
    Ok(())
}

// C5: the parent of a new log's first entry is 0, its op 1.
#[test]
fn a_new_logs_first_sealed_entry_is_op_1_with_parent_0() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    for (op, parent) in [(0, 0), (2, 0), (1, 1)] {
        let (extent, spans) = sealed_as(&mut rig, (op, parent, 7), None)?;
        let refused = rig.call(|logs, io, x| logs.append_sealed(io, x, log, &spans));
        assert_eq!(
            refused,
            Err(RefusedError::chain()),
            "op {op}, parent {parent}"
        );
        let _: bool = must(rig.x_mut().release(extent), "release")?;
    }
    let (extent, spans) = sealed_as(&mut rig, (1, 0, 7), None)?;
    let taken = rig.call(|logs, io, x| logs.append_sealed(io, x, log, &spans));
    assert_eq!(taken, Ok(1));
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    let _: Vec<Event> = rig.settle()?;
    assert_eq!(rig.logs().flushed(log), Ok(1));
    Ok(())
}

// From `units/surface.rs`:
// What the set's calls refuse at once (contract C12): each refusal
// typed, with nothing submitted and nothing held, and the call taken
// once what was wrong is put right.
/// Append an entry whose header gives `size`, in one span of `blocks`
/// blocks; what the set said to it.
fn append_of(rig: &mut TestRig, log: Log, size: u32, blocks: u32) -> TestResult<Result<u64, RefusedError>> {
    let (extent, _) = rig.entry(64, 0)?;
    let len = blocks * TestRig::BLOCK;
    rig.io_mut().buf(extent.buf())[40..44].copy_from_slice(&size.to_le_bytes());
    let spans = [Span::Extent { extent, at: 0, len }];
    let taken = rig.call(|logs, io, x| logs.append(io, x, log, &spans));
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    Ok(taken)
}

// The size is its user's, set before the entry is appended: one below
// the header's own is no entry.
#[test]
fn a_size_below_the_header_is_refused() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    let before = rig.submitted();
    for size in [0, 1, 63] {
        assert_eq!(
            append_of(&mut rig, log, size, 1)?,
            Err(RefusedError::too_large()),
            "{size}"
        );
    }
    assert_eq!(rig.submitted(), before);
    // A header and no body is the least entry there is.
    assert_eq!(append_of(&mut rig, log, 64, 1)?, Ok(1));
    // One byte more than the class takes, and far more.
    let over = Err(RefusedError::too_large());
    assert_eq!(append_of(&mut rig, log, 2 * TestRig::BLOCK + 1, 3)?, over);
    assert_eq!(append_of(&mut rig, log, u32::MAX, 1)?, over);
    assert_eq!(append_of(&mut rig, log, 2 * TestRig::BLOCK, 2)?, Ok(2));
    let events = rig.settle()?;
    assert_eq!(events.last(), Some(&Event::Flushed { log, op: 2 }));
    Ok(())
}

/// An entry of `spans` blocks in as many spans of one extent, its body
/// filled with `fill`.
fn in_spans(rig: &mut TestRig, spans: u32, fill: u8) -> TestResult<(Extent, Vec<Span>)> {
    let (extent, _) = rig.entry(spans * TestRig::BLOCK, fill)?;
    let list = (0..spans)
        .map(|k| Span::Extent {
            extent,
            at: k * TestRig::BLOCK,
            len: TestRig::BLOCK,
        })
        .collect();
    Ok((extent, list))
}

// An entry lies in at most the spans planned: four by default.
#[test]
fn an_entry_in_more_spans_than_planned_is_refused() -> TestResult {
    let class = LogClass::new(2, 5 * TestRig::BLOCK, 10 * u64::from(TestRig::BLOCK)).with_chunks(4);
    let mut rig = TestRig::new(WalSizes::new(8 * u64::from(TestRig::BLOCK), 8).with_class(class))?;
    must(rig.call(|logs, io, x| logs.create(io, x, "/pool")), "create")?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    let log = rig.add(7)?;
    let (extent, five) = in_spans(&mut rig, 5, 1)?;
    let before = rig.submitted();
    assert_eq!(
        rig.call(|logs, io, x| logs.append(io, x, log, &five)),
        Err(RefusedError::too_large())
    );
    assert_eq!(rig.submitted(), before);
    assert_eq!(rig.x().holds(extent), Some(1), "no hold is kept");
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    let (whole, four) = in_spans(&mut rig, 4, 2)?;
    assert_eq!(rig.call(|logs, io, x| logs.append(io, x, log, &four)), Ok(1));
    let _: bool = must(rig.x_mut().release(whole), "release")?;
    rig.drive()?;
    let flushed = [Event::Landed { log, op: 1 }, Event::Flushed { log, op: 1 }];
    assert_eq!(rig.drain(), flushed);
    // The body was fed span by span: the entry reads back and verifies.
    let Some(into) = rig.x_mut().take() else {
        return Err(TestError::new(format!("no extent left to read into")))
    };
    let range = (into, 0, 4 * TestRig::BLOCK);
    must(
        rig.call(|logs, io, x| logs.read(io, x, log, 1, range)),
        "read",
    )?;
    let result = Ok(4 * TestRig::BLOCK);
    assert_eq!(rig.settle()?, vec![Event::Read { log, op: 1, result }]);
    let _: bool = must(rig.x_mut().release(into), "release")?;
    Ok(())
}

// A buffer its caller no longer holds is not sealed into, written from
// or read into.
#[test]
fn a_buffer_given_back_is_refused_as_an_extent() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    let _: u64 = rig.append(log, 100, 1)?;
    let _: Vec<Event> = rig.settle()?;
    let (extent, spans) = rig.entry(100, 2)?;
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    let before = rig.submitted();
    let stale = Err(RefusedError::extent());
    assert_eq!(rig.call(|logs, io, x| logs.append(io, x, log, &spans)), stale);
    assert_eq!(
        rig.call(|logs, io, x| logs.append_sealed(io, x, log, &spans)),
        stale
    );
    assert_eq!(
        Plain::op(&rig.io_mut().buf(extent.buf())[..64]),
        0,
        "nothing was sealed into it"
    );
    let into = (extent, 0, TestRig::BLOCK);
    assert_eq!(
        rig.call(|logs, io, x| logs.read(io, x, log, 1, into)),
        Err(RefusedError::extent())
    );
    assert_eq!(rig.submitted(), before);
    assert_eq!(rig.logs().usage().reads(), 0);
    assert_eq!(rig.logs().last(log), Ok(1));
    Ok(())
}
