// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The tests of what an opening writes again before it judges (`src/types/logs/logs_settle.rs`,
//! contract C7).

use crate::utils_test::copies::{closed_with_records, damage, open_noting};
use crate::utils_test::must::must;
use crate::utils_test::probe::{ENTRY_AT, TABLE_AT, block_of, close, closed, entry_written, fill, flip, forge, newest_table, place_of, try_append, unconfirmed, written};
use crate::utils_test::review::{a_failed_sync_while_opening, close, unconfirmed, unconfirmed_of};
use longshore_common::sim::{DiskFaults, PlacedFault};
use longshore_file::FileError;
use longshore_file::check::Kind;
use ultragraphdb_tool_bdd::{Context, TestError, TestResult};
use ultragraphdb_transactions_wal::{Copies, Event, Extents, Log, LogClass, Logs, Part, Policy, RefusedError, TestRig, WalConfig, WalError, WalErrorEnum, WalSizes};

// From `units/copies.rs`:
// Two copies of every block beside the chunks (contract C7, C8, W11):
// damage to one is outlasted, and the opening that finds it writes the
// damaged copy again from the other; damage to both is reported, never
// silent. The header lost in both copies refuses the pool as no pool; a
// table block lost in both makes its slots unreadable and leaves the
// other blocks' logs; a record lost in both is reported with the log, its
// area empty, until its user sets one again.
#[test]
fn a_header_copy_damaged_is_written_again_by_the_opening() -> TestResult {
    for copy in [0, 1] {
        let (mut rig, log) = closed(3)?;
        damage(&mut rig, Part::Header(copy))?;
        let (events, wrote) = open_noting(&mut rig)?;
        let (_, report) = TestRig::opened(&events, log.slot())?;
        assert_eq!((report.prefix(), report.held()), (3, false), "{report:?}");
        let at = place_of(&rig, Part::Header(copy))?;
        assert!(wrote.contains(&at), "copy {copy} at {at}: {wrote:?}");
        close(&mut rig)?;
        // Only the copy written again is left: the pool opens by it.
        damage(&mut rig, Part::Header(1 - copy))?;
        let (next, _) = open_noting(&mut rig)?;
        assert_eq!(TestRig::opened(&next, log.slot())?.1.prefix(), 3);
    }
    Ok(())
}

#[test]
fn a_record_copy_damaged_is_written_again_by_the_opening() -> TestResult {
    // Copy 0 holds the newer record: with it damaged the older is read,
    // as C8 warns; with copy 1 damaged the newer.
    for (copy, area) in [(0, &b"old"[..]), (1, b"new")] {
        let (mut rig, log) = closed_with_records()?;
        damage(&mut rig, Part::Record(copy, log.slot()))?;
        let (events, wrote) = open_noting(&mut rig)?;
        let at = place_of(&rig, Part::Record(copy, log.slot()))?;
        assert!(wrote.contains(&at), "copy {copy} at {at}: {wrote:?}");
        let (again, report) = TestRig::opened(&events, log.slot())?;
        assert!(!report.held(), "a record holds no log: {report:?}");
        assert_eq!(report.record(), Copies::One, "{report:?}");
        assert_eq!(rig.logs().record(again), Ok(area), "copy {copy}");
        // Written again from the copy read: both copies verify.
        let next = rig.reopen(Policy::Report)?;
        let (now, healed) = TestRig::opened(&next, log.slot())?;
        assert_eq!(healed.record(), Copies::Two, "{healed:?}");
        assert_eq!(rig.logs().record(now), Ok(area), "copy {copy}");
    }
    Ok(())
}

// From `units/holds.rs`:
// Holds (contract C7, C13): what holds a log besides a short prefix, what
// a held log's entry in the table is while it is held and once it is
// removed, and the table block opening writes over a copy it could not
// read.
// C7: opening writes a table block over the copy of it that did not verify.
#[test]
fn a_table_block_read_from_one_copy_is_written_over_the_other_by_opening() -> TestResult {
    let mut rig = TestRig::new(TestRig::sizes())?;
    must(rig.call(|logs, io, x| logs.create(io, x, "/pool")), "create")?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    close(&mut rig)?;
    flip(&mut rig, TABLE_AT[0], 200, 5)?;
    // The copy lost may have held a log added since: no slot is vouched
    // for. No entry of the block changes, and the block is written.
    let events = rig.open(Policy::Report)?;
    let lost = [0, 1].map(|slot| Event::Unreadable { slot });
    assert_eq!(events, vec![lost[0], lost[1], Event::Ready]);
    assert_eq!(rig.reopen(Policy::Report)?, vec![Event::Ready]);
    Ok(())
}

// C7, W12: so it does where every log of the block bears its mark already.
#[test]
fn a_marked_logs_table_block_is_written_over_a_copy_lost_since() -> TestResult {
    let (mut rig, log) = closed(1)?;
    flip(&mut rig, TABLE_AT[0], 200, 5)?;
    let events = rig.open(Policy::Report)?;
    let (_, report) = TestRig::opened(&events, log.slot())?;
    assert!(report.held() && report.table() == Copies::One, "{report:?}");
    close(&mut rig)?;
    // The copy that bears the mark is the one written last: the other is
    // lost now.
    let older = TABLE_AT[usize::from(newest_table(&rig)? == TABLE_AT[0])];
    flip(&mut rig, older, 200, 5)?;
    let again = rig.open(Policy::Report)?;
    let (_, marked) = TestRig::opened(&again, log.slot())?;
    assert!(marked.held() && marked.table() == Copies::One, "{marked:?}");
    let next = rig.reopen(Policy::Report)?;
    let (_, still) = TestRig::opened(&next, log.slot())?;
    assert!(still.held(), "{still:?}");
    assert_eq!(still.table(), Copies::Two, "{still:?}");
    Ok(())
}

// From `units/review/opening.rs`:
// The review's findings on opening: reads that fail once, the pass that
// writes again what it read, syncs that fail, an unreadable block next
// to an intact entry, nothing read beyond the target, and the set's own
// events not taken.
/// R5: a failed sync of opening's writing again of what it read (the
/// sync before its barrier): the opening fails, and the next finds the
/// log whole.
#[test]
fn r5_a_failed_sync_after_openings_writing_again_fails_it() -> TestResult {
    a_failed_sync_while_opening(0)?;
    Ok(())
}

/// R4b: a failed read in the write-again pass fails opening. Gone: the
/// place is read again, and the log is found as it is without the fault.
#[test]
fn r4b_a_failed_read_in_the_write_again_pass_fails_opening() -> TestResult {
    let (mut twin, twin_log) = unconfirmed()?;
    twin.power_loss();
    let n = twin.io().submitted();
    let unfaulted = twin.open(Policy::Report)?;
    let (_, want) = TestRig::opened(&unfaulted, twin_log.slot())?;
    let entry_at = 4 * u64::from(TestRig::BLOCK);
    let reads: Vec<u64> = twin
        .io()
        .since(n)
        .filter(|s| {
            let (k, _, off) = s.describe();
            k == Kind::Read && off == Some(entry_at)
        })
        .map(|s| s.number() - n)
        .collect();
    eprintln!("R4b reads of entry at {reads:?}");
    let (mut rig, log) = unconfirmed()?;
    rig.power_loss();
    let n = rig.io().submitted();
    // The one read of the entry fails once: the place is read again.
    rig.io_mut()
        .inner_mut()
        .place_disk_fault(n + reads[0] + 1, PlacedFault::Fail);
    let events = rig.open(Policy::Report)?;
    eprintln!("R4b events: {events:?}");
    // The fault fell on the read of the entry.
    let faulted = rig.io().at(n + reads[0]).map(|s| {
        let (kind, _, off) = s.describe();
        (kind, off)
    });
    assert_eq!(faulted, Some((Kind::Read, Some(entry_at))));
    assert_eq!(rig.io_mut().inner_mut().disk_fault_counters().placed_fail(), 1);
    assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
    // The failed read was followed by another of the same place.
    let again = rig
        .io()
        .since(n)
        .filter(|s| {
            let (k, _, off) = s.describe();
            k == Kind::Read && off == Some(entry_at)
        })
        .count();
    assert!(
        again > reads.len(),
        "reads of the entry: {again}, unfaulted {reads:?}"
    );
    // And the log is judged as the opening without the fault judged it.
    let (_, got) = TestRig::opened(&events, log.slot())?;
    assert_eq!(
        (got.prefix(), got.held(), got.missing()),
        (want.prefix(), want.held(), want.missing()),
        "{got:?} against {want:?}"
    );
    Ok(())
}
