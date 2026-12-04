// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Appending and flushing (contract C5, C6): ops in a chain, one sync for
//! every log, the window and the quotas.

use super::rig::{Rig, BLOCK};
use longshore_common::io::Io;
use longshore_file::check::{must, Kind};
use longshore_wal::{Event, Refused};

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
    assert_eq!(usage.chunks_free(), 7, "one of eight chunks is the log's");
    let events = rig.settle();
    assert!(events.contains(&Event::Landed { log, op: 3 }), "{events:?}");
    assert!(
        events.contains(&Event::Flushed { log, op: 3 }),
        "{events:?}"
    );
    assert_eq!(rig.logs.flushed(log), Ok(3));
    // Three entry writes; then barriers, each the table's one block and a
    // sync: those that flush, and one that confirms.
    assert_eq!(rig.count(from, Kind::WriteSpans), 3);
    let syncs = rig.count(from, Kind::Sync);
    assert_eq!(
        rig.count(from, Kind::Write),
        syncs,
        "a table block a barrier"
    );
    assert!((2..=4).contains(&syncs), "{syncs} syncs");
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
    assert!(
        events.contains(&Event::Flushed { log: a, op: 1 }),
        "{events:?}"
    );
    assert!(
        events.contains(&Event::Flushed { log: b, op: 1 }),
        "{events:?}"
    );
    // One barrier flushes both, and one confirms both.
    assert_eq!(rig.count(from, Kind::Sync), 2);
}

#[test]
fn an_append_is_refused_beyond_the_window_and_taken_after_a_flush() {
    let (mut rig, log) = Rig::with_log();
    // The window is six blocks: three entries of two.
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 2 * BLOCK, fill);
    }
    let (extent, spans) = rig.entry(2 * BLOCK, 4);
    let refused = rig.logs.append(&mut rig.io, &mut rig.x, log, &spans);
    assert_eq!(refused, Err(Refused::Window));
    let _: Vec<Event> = rig.settle();
    let taken = rig.logs.append(&mut rig.io, &mut rig.x, log, &spans);
    assert_eq!(taken, Ok(4));
    let _: bool = must(rig.x.release(extent), "release");
    let events = rig.settle();
    assert!(
        events.contains(&Event::Flushed { log, op: 4 }),
        "{events:?}"
    );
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
    let full = rig.logs.append(&mut rig.io, &mut rig.x, log, &spans);
    assert_eq!(full, Err(Refused::Full));
    // The other log appends as before.
    let other = rig.add(8);
    assert_eq!(rig.append(other, 100, 1), 1);
    let _: Vec<Event> = rig.settle();
    // Trimming the first chunk's entries frees it once its barrier is done.
    assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, log, 4), Ok(()));
    let still = rig.logs.append(&mut rig.io, &mut rig.x, log, &spans);
    assert_eq!(
        still,
        Err(Refused::Full),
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
    assert_eq!(refused, Err(Refused::Chain));
    // The same op twice: not the next.
    let again = rig.logs.append_sealed(&mut rig.io, &mut rig.x, log, &spans);
    assert_eq!(again, Err(Refused::Chain));
    let _: bool = must(rig.x.release(extent), "release");
    assert_eq!(rig.settle(), vec![]);
}

#[test]
fn spans_that_are_no_entry_are_refused() {
    let (mut rig, log) = Rig::with_log();
    // Larger than the class's largest entry.
    let (wide, three) = rig.entry(3 * BLOCK, 1);
    let large = rig.logs.append(&mut rig.io, &mut rig.x, log, &three);
    assert_eq!(large, Err(Refused::TooLarge));
    let _: bool = must(rig.x.release(wide), "release");
    // A size that fills one block, in spans of two.
    let (extent, spans) = rig.entry(2 * BLOCK, 1);
    rig.io.buf(extent.buf())[40..44].copy_from_slice(&100u32.to_le_bytes());
    let refused = rig.logs.append(&mut rig.io, &mut rig.x, log, &spans);
    assert_eq!(refused, Err(Refused::Unaligned));
    let _: bool = must(rig.x.release(extent), "release");
    assert_eq!(
        rig.logs.append(&mut rig.io, &mut rig.x, log, &[]),
        Err(Refused::Unaligned)
    );
}
