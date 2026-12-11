// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What an opening reads, writes and syncs, and in which order.

use super::super::probe::{
    CHUNKS, ENTRY_AT, block_of, chunk_reads, close, closed, fill, flip, forge, newest_table,
    place_of, written,
};
use super::super::rig::{BLOCK, Rig, opened};
use super::held_at_two;
use longshore_common::io::Io;
use longshore_file::check::{Kind, fail, must, some};
use ultragraphdb_transactions_wal::raw::Part;
use ultragraphdb_transactions_wal::{Event, Format, LogClass, Plain, PlainBody, Policy, WalSizes};

/// The reads of block `block` since the `from`-th operation.
fn reads_of(rig: &Rig, from: u64, block: u64) -> usize {
    written(rig, from, Kind::Read)
        .iter()
        .filter(|&&b| b == block)
        .count()
}

/// A copy of the header that does not verify is read once more before
/// it is judged (`open.rs`'s `header_done`, its guard on the cursor): a
/// read that fails once is not taken for a header lost, and the opening
/// writes nothing over it.
#[test]
fn a_header_copy_that_does_not_verify_is_read_again() {
    for copy in [0, 1] {
        let (mut rig, log) = closed(3);
        let at = place_of(&rig, Part::Header(copy));
        flip(&mut rig, at, 100, 3);
        let n = rig.submitted();
        let events = rig.open(Policy::Report);
        assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
        assert_eq!(opened(&events, log.slot()).1.prefix(), 3);
        assert_eq!(reads_of(&rig, n, at), 2, "copy {copy}");
        let other = place_of(&rig, Part::Header(1 - copy));
        assert_eq!(reads_of(&rig, n, other), 1, "copy {copy}");
    }
}

/// A held log whose mark is on the disk as its judging finds it again
/// is not marked again: the opening that finds nothing new writes its
/// table block in place and syncs once, and runs no barrier
/// (`judge.rs`'s `judge`, the mark it compares with: the prefix of a
/// hold that was marked).
#[test]
fn a_held_log_found_as_it_was_marked_is_not_marked_again() {
    let (mut rig, held) = held_at_two();
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    assert_eq!(rig.settle().last(), Some(&Event::Closed));
    let from = rig.submitted();
    let events = rig.open(Policy::Report);
    let (_, report) = opened(&events, held.slot());
    assert_eq!((report.prefix(), report.held()), (2, true), "{report:?}");
    let syncs = rig.count(from, Kind::Sync);
    assert_eq!(syncs, 1, "the opening's own sync, and no barrier's");
}

/// Drive `rig` until nothing is in flight, routing what completes one
/// completion at a time and polling after each, and check every sync the
/// set submits: no write it submitted before is then still in flight to
/// it. The events, and the syncs seen.
fn settle_checking_syncs(rig: &mut Rig) -> (Vec<Event>, usize) {
    let mut done: Vec<u64> = Vec::new();
    let start = rig.submitted();
    let mut seen = start;
    let mut syncs = 0;
    for _ in 0..10_000 {
        let wait = rig.io.outstanding() > 0;
        must(rig.io.tick(wait, &mut rig.out), "tick");
        while let Some(c) = rig.out.pop() {
            let answered = rig.io.since(0).filter(|s| s.token() == c.token()).last();
            done.push(some(answered, "the operation answered").number());
            let _: bool = rig.logs.on_completion(&mut rig.io, &mut rig.x, c);
            rig.logs.poll(&mut rig.io, &mut rig.x);
            for s in rig.io.since(seen).filter(|s| s.describe().0 == Kind::Sync) {
                syncs += 1;
                let flying = rig
                    .io
                    .since(start)
                    .take_while(|w| w.number() < s.number())
                    .filter(|w| w.describe().0 == Kind::Write)
                    .find(|w| !done.contains(&w.number()));
                assert!(flying.is_none(), "a sync with {flying:?} in flight");
            }
            seen = rig.submitted();
        }
        rig.logs.poll(&mut rig.io, &mut rig.x);
        if rig.io.outstanding() == 0 {
            return (rig.drain(), syncs);
        }
    }
    fail(format_args!("the set did not settle"))
}

/// An opening writes again what it read and syncs only once every walk
/// has ended (`walk.rs`'s `walks_step`): of a log of eight entries, each
/// a block and each a read of its own, the walk is long, and the log is
/// judged by where it ended, whole.
#[test]
fn an_opening_settles_after_its_walks_have_ended() {
    let (mut rig, log) = closed(8);
    let from = rig.submitted();
    must(
        rig.logs
            .open(&mut rig.io, &mut rig.x, "/pool", Policy::Report),
        "open",
    );
    let (events, syncs) = settle_checking_syncs(&mut rig);
    assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
    // The check of each sync against the writes in flight ran at least once.
    assert!(syncs >= 1, "the opening synced {syncs} times");
    let (_, report) = opened(&events, log.slot());
    assert_eq!((report.prefix(), report.held()), (8, false), "{report:?}");
    // No read of the chunks after the opening's first write.
    let ops: Vec<_> = rig.io.since(from).map(|s| s.describe()).collect();
    let first_write = ops.iter().position(|d| d.0 == Kind::Write);
    let last_chunk_read = ops.iter().rposition(|d| {
        let block = d.2.map_or(0, |o| o / u64::from(rig.block));
        d.0 == Kind::Read && (CHUNKS.0..CHUNKS.1).contains(&block)
    });
    assert!(last_chunk_read < first_write, "{ops:?}");
}

/// A walk whose read of the entry it looks for does not verify reads the
/// entry's first block alone, and goes on with the blocks its header
/// names only if that header is the one it looks for (`walk.rs`'s
/// `walk_header`): a header of the log's own, chained to the parent the
/// walk expects but of another op, ends the walk there, after two reads
/// and not three.
#[test]
fn a_walk_reads_no_further_on_a_header_of_another_op() {
    let (mut rig, log) = Rig::with_log();
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 5000, fill);
    }
    let _: Vec<Event> = rig.settle();
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    assert_eq!(rig.settle().last(), Some(&Event::Closed));
    // The table names op 2 as the log's first, at op 1's place, whose
    // header has the parent the table names: only its op differs.
    let newest = newest_table(&rig);
    forge(&mut rig, newest, &[(ENTRY_AT + 24, 0x03)]);
    let from = rig.submitted();
    let events = rig.open(Policy::Report);
    let (_, report) = opened(&events, log.slot());
    assert_eq!((report.first(), report.held()), (2, true), "{report:?}");
    assert_eq!(report.prefix(), 1, "{report:?}");
    let first = CHUNKS.0;
    let reads: Vec<_> = chunk_reads(&rig, from)
        .into_iter()
        .filter(|r| r.0 == first)
        .collect();
    assert_eq!(reads, [(first, first + 2), (first, first + 1)]);
}

/// A log whose entries the class bounds at eight, trimmed as it goes so
/// that it holds fewer: its entry in the table is taken by the span from
/// its beginning to its target, not by how high its ops have climbed
/// (`entry.rs`'s `ops_hold`, `t - (b - 1) <= entries`). Closed and
/// opened, it is whole.
#[test]
fn a_trimmed_log_whose_ops_passed_its_bound_opens_whole() {
    let class = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK))
        .with_chunks(4)
        .with_entries(8);
    let sizes = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(class);
    let mut rig = Rig::new(sizes);
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    let log = rig.add(7);
    for op in 1..=12u64 {
        assert_eq!(rig.append(log, 100, 1), op);
        let _: Vec<Event> = rig.settle();
        if op >= 3 {
            must(rig.logs.trim(&mut rig.io, &mut rig.x, log, op - 2), "trim");
            let _: Vec<Event> = rig.settle();
        }
    }
    let events = rig.reopen(Policy::Report);
    assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
    let (_, report) = opened(&events, log.slot());
    assert_eq!((report.first(), report.prefix()), (11, 12), "{report:?}");
    assert!(!report.held(), "{report:?}");
}

/// A walk whose first block holds a header of the entry it looks for,
/// sealed and chained as the walk expects, but naming a size above the
/// largest its class takes, ends there, after two reads and not three
/// (`walk.rs`'s `walk_header`: a size is taken only if it is at least the
/// header and at most the class's largest entry).
#[test]
fn a_walk_reads_no_further_on_a_header_too_large_for_its_class() {
    let (mut rig, log) = Rig::with_log();
    fill(&mut rig, log, 3);
    let extent = some(rig.x.take(), "an extent to read into");
    let into = (extent, 0, 2 * BLOCK);
    must(rig.logs.read(&mut rig.io, &mut rig.x, log, 1, into), "read");
    let read = rig.settle();
    assert!(
        matches!(
            read[..],
            [Event::Read {
                result: Ok(100),
                ..
            }]
        ),
        "{read:?}"
    );
    let entry = rig.io.buf(extent.buf())[..100].to_vec();
    let _: bool = must(rig.x.release(extent), "release");
    close(&mut rig);
    // Op 1 sealed again as it was, but for a size of three blocks: the
    // class takes two at most.
    let mut forged = entry.clone();
    forged[40..44].copy_from_slice(&(3 * BLOCK).to_le_bytes());
    let mut body = PlainBody::default();
    Plain::body_add(&mut body, &entry[64..]);
    Plain::seal(&mut forged[..64], &body, 1, Plain::parent(&entry), 7);
    assert!(Plain::header_holds(&forged));
    for (at, (was, now)) in entry.iter().zip(&forged).enumerate().take(64) {
        for bit in (0..8u8).filter(|bit| (was ^ now) & (1 << bit) != 0) {
            flip(&mut rig, block_of(1), at, bit);
        }
    }
    let from = rig.submitted();
    let events = rig.open(Policy::Report);
    assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
    assert_eq!(opened(&events, log.slot()).1.prefix(), 0);
    let first = block_of(1);
    let reads: Vec<_> = chunk_reads(&rig, from)
        .into_iter()
        .filter(|r| r.0 == first)
        .collect();
    assert_eq!(reads, [(first, first + 2), (first, first + 1)]);
}
