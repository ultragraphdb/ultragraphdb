// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The corners of a log (contract C4, C10): a log with no entry through
//! every call and an opening; a log of one entry trimmed to none; an
//! entry that fills its chunk exactly, and one that ends a block short of
//! it.

use super::probe::{CHUNKS, fill, written};
use super::rig::{BLOCK, CHUNK_BLOCKS, Rig, opened};
use longshore_file::check::{Kind, must};
use ultragraphdb_transactions_wal::{
    Copies, Event, Log, LogClass, Policy, RefusedError, Report, WalSizes,
};

/// What an opening reports of the log in `log`'s slot, the pool closed
/// first.
fn reopened(rig: &mut Rig, log: Log) -> (Log, Report) {
    let events = rig.reopen(Policy::Report);
    opened(&events, log.slot())
}

// C4: a log that holds no entry owns no chunk, its places are nil. Its
// beginning is op 1, its last and its `flushed` op 0. It is opened as it
// is, and takes what the contract has it take.
#[test]
fn an_empty_log_through_every_call_and_an_opening() {
    let (mut rig, log) = Rig::with_log();
    assert_eq!(rig.logs.usage().chunks_free(), 8, "it owns no chunk");
    let ends = |set: &Rig| {
        (
            set.logs.beginning(log),
            set.logs.last(log),
            set.logs.flushed(log),
        )
    };
    assert_eq!(ends(&rig), (Ok(1), Ok(0), Ok(0)));
    let before = rig.submitted();
    // No op to trim or read: a trim names one from the beginning to
    // `flushed`, which is below it.
    for through in [0, 1] {
        let trim = rig.logs.trim(&mut rig.io, &mut rig.x, log, through);
        assert_eq!(trim, Err(RefusedError::range()), "trim {through}");
    }
    let (into, _) = rig.entry(100, 0);
    for op in [0, 1] {
        let read = rig
            .logs
            .read(&mut rig.io, &mut rig.x, log, op, (into, 0, BLOCK));
        assert_eq!(read, Err(RefusedError::range()), "read {op}");
    }
    let _: bool = must(rig.x.release(into), "release");
    // A truncation to nothing: the op before the beginning is the last.
    assert_eq!(
        rig.logs.truncate(&mut rig.io, &mut rig.x, log, 1),
        Err(RefusedError::range())
    );
    assert_eq!(rig.submitted(), before, "nothing submitted");
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, log, 0), Ok(()));
    assert_eq!(rig.settle(), [Event::Truncated { log }]);
    assert_eq!(ends(&rig), (Ok(1), Ok(0), Ok(0)));
    // Closed and opened: every number as it was, both copies of all.
    let (again, report) = reopened(&mut rig, log);
    let numbers = (
        report.first(),
        report.prefix(),
        report.flushed(),
        report.target(),
    );
    assert_eq!(numbers, (1, 0, 0, 0), "{report:?}");
    assert!(!report.held(), "{report:?}");
    assert_eq!((report.missing(), report.unjudged()), (None, None));
    assert_eq!(
        (report.table(), report.record()),
        (Copies::Two, Copies::Two)
    );
    assert_eq!(rig.logs.usage().chunks_free(), 8);
    // A reset of it, from its last op, and its removal.
    assert_eq!(rig.logs.reset(&mut rig.io, &mut rig.x, again, 0, 0), Ok(()));
    assert_eq!(rig.settle(), [Event::Reset { log: again }]);
    assert_eq!(rig.logs.remove(&mut rig.io, &mut rig.x, again), Ok(()));
    assert_eq!(rig.settle(), [Event::Removed { log: again }]);
    let events = rig.reopen(Policy::Report);
    assert_eq!(events, [Event::Ready], "no log is left");
}

// C10: a trim through the last op leaves a log with no entry, which owns
// no chunk once the trim's barrier is done, and opens so.
#[test]
fn a_log_of_one_entry_trimmed_through_it_holds_none() {
    let (mut rig, log) = Rig::with_log();
    fill(&mut rig, log, 1);
    assert_eq!(rig.logs.usage().chunks_free(), 7);
    assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, log, 1), Ok(()));
    assert_eq!(rig.settle(), [Event::Trimmed { log }]);
    assert_eq!(rig.logs.usage().chunks_free(), 8);
    let ends = (
        rig.logs.beginning(log),
        rig.logs.last(log),
        rig.logs.flushed(log),
    );
    assert_eq!(ends, (Ok(2), Ok(1), Ok(1)));
    let (again, report) = reopened(&mut rig, log);
    let numbers = (
        report.first(),
        report.prefix(),
        report.flushed(),
        report.target(),
    );
    assert_eq!(numbers, (2, 1, 1, 1), "{report:?}");
    assert!(!report.held(), "{report:?}");
    // The chain goes on from op 1's `sum`, kept as the beginning's parent.
    assert_eq!(rig.append(again, 100, 2), 2);
    let _: Vec<Event> = rig.settle();
    let (_, whole) = reopened(&mut rig, log);
    assert_eq!((whole.first(), whole.prefix(), whole.held()), (2, 2, false));
}

/// A set whose entries are up to a chunk of eight blocks, in a window of
/// two; a log of it.
fn of_whole_chunks() -> (Rig, Log) {
    let chunk = u64::from(CHUNK_BLOCKS) * u64::from(BLOCK);
    let class = LogClass::new(2, CHUNK_BLOCKS * BLOCK, 2 * chunk).with_chunks(4);
    let mut rig = Rig::new(WalSizes::new(chunk, 8).with_class(class));
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), [Event::Ready]);
    let log = rig.add(7);
    (rig, log)
}

// C4: an entry of a chunk's eight blocks fills it exactly; the next goes
// to a new chunk, with no dead space between. One of seven blocks leaves
// one, which an entry of one block fills and one of two does not.
#[test]
fn an_entry_fills_its_chunk_exactly_or_ends_a_block_short() {
    let (mut rig, log) = of_whole_chunks();
    let from = rig.submitted();
    let chunk = CHUNK_BLOCKS * BLOCK;
    // A whole chunk, twice; seven blocks and one; seven blocks and two.
    let sizes = [chunk, chunk, 7 * BLOCK, 100, 7 * BLOCK, 2 * BLOCK];
    for (op, size) in (1..).zip(sizes) {
        if op == 6 {
            // Four chunks are the quota: the first two are trimmed away,
            // and free once the trim's barrier is done.
            assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, log, 2), Ok(()));
            assert_eq!(rig.settle(), [Event::Trimmed { log }]);
        }
        assert_eq!(rig.append(log, size, 1), op);
        let _: Vec<Event> = rig.settle();
    }
    // Where each entry starts: its chunk, and its block in that chunk.
    let blocks = u64::from(CHUNK_BLOCKS);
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
    let (_, report) = reopened(&mut rig, log);
    let found = (report.first(), report.prefix(), report.held());
    assert_eq!(found, (3, 6, false), "{report:?}");
}
