// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Appending and flushing (contract C5, C6): ops in a chain, one sync for
//! every log, the window and the quotas.

use super::rig::{BLOCK, Rig, of_log};
use longshore_common::io::Io;
use longshore_file::check::{Kind, must};
use ultragraphdb_transactions_wal::{Event, RefusedError};

#[test]
fn entries_are_appended_in_a_chain_and_flushed_by_one_barrier() {
    let (mut rig, log) = Rig::with_log();
    let from = rig.submitted();
    assert_eq!(rig.append(log, 100, 1), 1);
    assert_eq!(rig.append(log, 5000, 2), 2);
    assert_eq!(rig.append(log, 4096, 3), 3);
    assert_eq!(rig.logs.last(log), Ok(3));
    assert_eq!(rig.logs.flushed(log), Ok(0));
    let usage = rig.logs.usage();
    assert_eq!((usage.logs(), usage.writes(), usage.reads()), (1, 3, 0));
    // One block, two and one: four of the first chunk's eight.
    assert_eq!(usage.chunks_free(), 7, "one of eight chunks is the log's");
    // The three writes complete before the set hears of any (C6: one
    // barrier takes everything a turn landed).
    rig.land_together();
    let events = rig.settle();
    // Rises not yet taken are reported as one, the highest (C6, C12).
    let flushed = [Event::Landed { log, op: 3 }, Event::Flushed { log, op: 3 }];
    assert_eq!(events, flushed);
    assert_eq!(rig.logs.flushed(log), Ok(3));
    // Three entry writes; then two barriers, each the table's one block
    // and a sync: the one that flushes all three, and the one its rise
    // makes due at once to confirm it (C6, *Confirming*).
    assert_eq!(rig.count(from, Kind::WriteSpans), 3);
    assert_eq!(rig.count(from, Kind::Write), 2, "a table block a barrier");
    assert_eq!(rig.count(from, Kind::Sync), 2);
}

#[test]
fn one_sync_covers_every_log() {
    let (mut rig, a) = Rig::with_log();
    let b = rig.add(8);
    let from = rig.submitted();
    assert_eq!(rig.append(a, 100, 1), 1);
    assert_eq!(rig.append(b, 100, 2), 1);
    // Both writes complete before the set hears of either.
    rig.land_together();
    let events = rig.settle();
    // Each log's, exactly once and in its order (C12, W7); which log comes
    // first is the order their writes completed in, the disk's.
    for log in [a, b] {
        let flushed = [Event::Landed { log, op: 1 }, Event::Flushed { log, op: 1 }];
        assert_eq!(of_log(&events, log), flushed, "{events:?}");
    }
    assert_eq!(events.len(), 4, "{events:?}");
    // One barrier flushes both, and one confirms both.
    assert_eq!(rig.count(from, Kind::Sync), 2);
}

#[test]
fn an_append_is_refused_beyond_the_window_and_taken_after_a_flush() {
    let (mut rig, log) = Rig::with_log();
    // The window is six blocks: three entries of two reach it exactly.
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 2 * BLOCK, fill);
    }
    let (extent, spans) = rig.entry(2 * BLOCK, 4);
    let before = rig.submitted();
    let refused = rig.logs.append(&mut rig.io, &mut rig.x, log, &spans);
    assert_eq!(refused, Err(RefusedError::window()));
    assert_eq!(rig.submitted(), before, "nothing submitted");
    assert_eq!(rig.x.holds(extent), Some(1), "no hold kept");
    assert_eq!(rig.logs.last(log), Ok(3));
    let _: Vec<Event> = rig.settle();
    let taken = rig.logs.append(&mut rig.io, &mut rig.x, log, &spans);
    assert_eq!(taken, Ok(4));
    let _: bool = must(rig.x.release(extent), "release");
    rig.land_together();
    let flushed = [Event::Landed { log, op: 4 }, Event::Flushed { log, op: 4 }];
    assert_eq!(rig.settle(), flushed);
}

// C4, C6: distances along a log count the dead space a chunk's end
// leaves. Seven entries of a block, flushed, leave one block of the first
// chunk; an entry of two goes to the next chunk, and the block left is
// counted in the window as if written.
#[test]
fn the_window_counts_the_dead_space_a_chunks_end_leaves() {
    let (mut rig, log) = Rig::with_log();
    for fill in 1..=7 {
        let _: u64 = rig.append(log, 100, fill);
        let _: Vec<Event> = rig.settle();
    }
    assert_eq!(rig.logs.flushed(log), Ok(7));
    // One dead block and two: three of the six. Then five.
    assert_eq!(rig.append(log, 2 * BLOCK, 8), 8);
    assert_eq!(rig.append(log, 2 * BLOCK, 9), 9);
    // Two more would be seven, one beyond the window; without the dead
    // block they would be six, and taken.
    let (extent, spans) = rig.entry(2 * BLOCK, 10);
    let before = rig.submitted();
    let refused = rig.logs.append(&mut rig.io, &mut rig.x, log, &spans);
    assert_eq!(refused, Err(RefusedError::window()));
    assert_eq!(rig.submitted(), before);
    let _: bool = must(rig.x.release(extent), "release");
    // One block more is six, exactly the window.
    assert_eq!(rig.append(log, 100, 10), 10);
    let _: Vec<Event> = rig.settle();
    assert_eq!(rig.logs.flushed(log), Ok(10));
}

#[test]
fn a_log_at_its_quota_is_full_until_it_trims() {
    let (mut rig, log) = Rig::with_log();
    // Four chunks of eight blocks: sixteen entries of two blocks.
    for n in 1..=16u64 {
        assert_eq!(rig.append(log, 2 * BLOCK, 9), n);
        let _: Vec<Event> = rig.settle();
    }
    let (extent, spans) = rig.entry(2 * BLOCK, 9);
    let before = rig.submitted();
    let full = rig.logs.append(&mut rig.io, &mut rig.x, log, &spans);
    assert_eq!(full, Err(RefusedError::full()));
    assert_eq!(rig.submitted(), before, "nothing submitted");
    // Its four chunks are the log's, the other four free (C4).
    assert_eq!(rig.logs.usage().chunks_free(), 4);
    // The other log appends as before.
    let other = rig.add(8);
    assert_eq!(rig.append(other, 100, 1), 1);
    let _: Vec<Event> = rig.settle();
    // Trimming the first chunk's entries frees it once its barrier is done.
    assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, log, 4), Ok(()));
    let still = rig.logs.append(&mut rig.io, &mut rig.x, log, &spans);
    assert_eq!(
        still,
        Err(RefusedError::full()),
        "a dropped chunk is the log's until its barrier"
    );
    assert_eq!(rig.settle(), vec![Event::Trimmed { log }]);
    assert_eq!(rig.logs.beginning(log), Ok(5));
    let taken = rig.logs.append(&mut rig.io, &mut rig.x, log, &spans);
    assert_eq!(taken, Ok(17));
    let _: bool = must(rig.x.release(extent), "release");
}

#[test]
fn a_sealed_entry_is_taken_only_in_the_chain() {
    let (mut rig, log) = Rig::with_log();
    let other = rig.add(7 + 1);
    // Sealed by one log, with the first op and its identity.
    let (extent, spans) = rig.entry(300, 5);
    assert_eq!(rig.logs.append(&mut rig.io, &mut rig.x, log, &spans), Ok(1));
    let _: Vec<Event> = rig.settle();
    // Another identity: not the other log's entry.
    let refused = rig
        .logs
        .append_sealed(&mut rig.io, &mut rig.x, other, &spans);
    assert_eq!(refused, Err(RefusedError::chain()));
    // The same op twice: not the next.
    let again = rig.logs.append_sealed(&mut rig.io, &mut rig.x, log, &spans);
    assert_eq!(again, Err(RefusedError::chain()));
    let _: bool = must(rig.x.release(extent), "release");
    assert_eq!(rig.settle(), vec![]);
}

#[test]
fn spans_that_are_no_entry_are_refused() {
    let (mut rig, log) = Rig::with_log();
    // Larger than the class's largest entry.
    let (wide, three) = rig.entry(3 * BLOCK, 1);
    let large = rig.logs.append(&mut rig.io, &mut rig.x, log, &three);
    assert_eq!(large, Err(RefusedError::too_large()));
    let _: bool = must(rig.x.release(wide), "release");
    // A size that fills one block, in spans of two.
    let (extent, spans) = rig.entry(2 * BLOCK, 1);
    rig.io.buf(extent.buf())[40..44].copy_from_slice(&100u32.to_le_bytes());
    let refused = rig.logs.append(&mut rig.io, &mut rig.x, log, &spans);
    assert_eq!(refused, Err(RefusedError::unaligned()));
    let _: bool = must(rig.x.release(extent), "release");
    assert_eq!(
        rig.logs.append(&mut rig.io, &mut rig.x, log, &[]),
        Err(RefusedError::unaligned())
    );
}
