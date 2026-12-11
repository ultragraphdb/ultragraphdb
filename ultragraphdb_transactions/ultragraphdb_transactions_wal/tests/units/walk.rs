// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The walk (contract C7): what it reads of a log and what it leaves
//! unread, the entries it takes at the two ends the table holds, and what
//! it writes again of what it took.

use super::probe::{
    ENTRY_AT, block_of, chunk_reads, close, closed, fill, flip, forge, newest_table, repair_with,
    rewritten, unconfirmed, unreadable, with_wide_log, written,
};
use super::rig::{BLOCK, Rig, opened};
use longshore_common::sim::PlacedFault;
use longshore_file::check::Kind;
use ultragraphdb_transactions_wal::{Copies, Event, Policy};

// C7: every entry a repair's walk takes above `F` is written again in place.
#[test]
fn a_repair_writes_again_what_its_walk_takes() {
    let (mut rig, log) = unconfirmed(0, 3);
    flip(&mut rig, block_of(1), 90, 2);
    rig.power_loss();
    let events = rig.open(Policy::Report);
    let (held, report) = opened(&events, log.slot());
    assert!(report.held(), "{report:?}");
    assert_eq!((report.prefix(), report.unjudged()), (0, Some((1, 3))));
    let from = rig.submitted();
    assert_eq!(repair_with(&mut rig, held, (100, 1), 1, 0), Ok(()));
    let repaired = Event::Repaired {
        log: held,
        prefix: 3,
    };
    assert_eq!(rig.settle(), vec![repaired]);
    assert_eq!(written(&rig, from, Kind::WriteSpans), vec![block_of(1)]);
    // Ops 2 and 3 lie intact beyond it, and no table shows them flushed.
    assert_eq!(rewritten(&rig, from), vec![block_of(2), block_of(3)]);
}

// C7: a block beyond an entry cannot take the entry with it.
#[test]
fn a_block_beyond_an_entry_does_not_take_the_entry_with_it() {
    // The walk's first read of an entry of two blocks reaches the block
    // after it; its next is of the entry's first block alone.
    let (mut rig, log) = with_wide_log();
    let _: u64 = rig.append(log, 2 * BLOCK, 1);
    let _: u64 = rig.append(log, 100, 2);
    let _: Vec<Event> = rig.settle();
    unreadable(&mut rig, log, 2);
    close(&mut rig);
    let events = rig.open(Policy::Report);
    let (_, report) = opened(&events, log.slot());
    assert!(report.held(), "{report:?}");
    assert_eq!(report.prefix(), 1, "op 1 is intact: {report:?}");
    assert_eq!(report.missing(), Some((2, 2)));
}

// C7, W4, W11: the walk arrives at `t` only with `t`'s `sum`.
#[test]
fn a_voided_entry_is_not_taken_for_the_one_a_lost_write_left_out() {
    let (mut rig, log) = Rig::with_log();
    fill(&mut rig, log, 3);
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, log, 2), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Truncated { log }]);
    // Another op 3, of the size of the first and at its place.
    let lost = rig.submitted();
    rig.io
        .inner_mut()
        .place_disk_fault(lost + 1, PlacedFault::LostSilent);
    assert_eq!(rig.append(log, 100, 9), 3);
    assert_eq!(
        rig.io.at(lost).map(|s| s.describe().0),
        Some(Kind::WriteSpans)
    );
    let flushed = rig.settle();
    assert!(
        flushed.contains(&Event::Flushed { log, op: 3 }),
        "{flushed:?}"
    );
    // The op 3 of before lies where the table places its op 3, and chains
    // to op 2 as that one does.
    let events = rig.reopen(Policy::Report);
    let (_, report) = opened(&events, log.slot());
    assert!(report.held(), "{report:?}");
    assert_eq!((report.prefix(), report.missing()), (2, Some((3, 3))));
}

// C7: the entry with op `F` or `t` is taken only with its `sum` and place.
#[test]
fn the_entries_at_the_tables_two_ends_are_taken_only_with_its_sum_and_place() {
    // In an entry of the table: `F`'s `sum` and the block of its place,
    // `t`'s `sum` and the block of its place. `F` is op 2 and ends at
    // block 2 of its chunk, `t` is op 3 and ends at block 3.
    let cases = [
        ("the sum of F", (56, 1), 1),
        ("the place of F", (104, 2 ^ 1), 1),
        ("the sum of t", (80, 1), 2),
        ("the place of t", (112, 3 ^ 4), 2),
    ];
    for (what, (at, bits), prefix) in cases {
        let (mut rig, log) = unconfirmed(2, 1);
        rig.power_loss();
        // The table names another entry there than the one that lies
        // there, in a block that verifies.
        let newest = newest_table(&rig);
        forge(&mut rig, newest, &[(ENTRY_AT + at, bits)]);
        let events = rig.open(Policy::Report);
        let (_, report) = opened(&events, log.slot());
        assert_eq!(report.table(), Copies::Two, "{what}: {report:?}");
        assert_eq!((report.flushed(), report.target()), (2, 3), "{what}");
        assert!(report.held(), "{what}: {report:?}");
        assert_eq!(report.prefix(), prefix, "{what}: {report:?}");
    }
    // The same pool with its table as it was written opens whole.
    let (mut rig, log) = unconfirmed(2, 1);
    rig.power_loss();
    let events = rig.open(Policy::Report);
    let (_, report) = opened(&events, log.slot());
    assert_eq!((report.held(), report.prefix()), (false, 3), "{report:?}");
}

// C7: beyond `t` nothing is read.
#[test]
fn no_read_of_the_walk_reaches_beyond_the_targets_place() {
    // Entries of one block, in a class whose entries are up to two.
    let (mut rig, log) = closed(3);
    let from = rig.submitted();
    let events = rig.open(Policy::Report);
    let (_, report) = opened(&events, log.slot());
    assert_eq!((report.held(), report.prefix()), (false, 3), "{report:?}");
    let end = block_of(3) + 1;
    let reads = chunk_reads(&rig, from);
    assert_eq!(reads.iter().map(|r| r.0).min(), Some(block_of(1)));
    assert_eq!(reads.iter().map(|r| r.1).max(), Some(end), "{reads:?}");
}
