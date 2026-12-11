// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The review's findings on records: barrier numbers against a record's
//! `born`, a read of a record copy that fails once, and a record lost in
//! both copies.

use super::super::rig::{BLOCK, Rig, opened};
use super::close;
use longshore_common::sim::PlacedFault;
use longshore_file::check::{Kind, must};
use ultragraphdb_transactions_wal::{Copies, Event, Policy};

/// R1: a log added to a slot found unreadable has an empty record, then
/// and at the next opening. The defect the reviewer suspected, barrier
/// numbers that do not go on above a record's `born`, this does not
/// reach: the table copy read holds a number above that `born`.
/// `numbers::barriers_go_on_above_a_records_born` loses both copies of
/// the table and brings a new log's `born` to the record's.
#[test]
fn r1_a_log_added_to_an_unreadable_slot_has_an_empty_record() {
    let (mut rig, log) = Rig::with_log();
    assert_eq!(
        rig.logs.set_record(&mut rig.io, &mut rig.x, log, b"old"),
        Ok(())
    );
    let ev = rig.settle();
    assert!(ev.contains(&Event::RecordSet { log }), "{ev:?}");
    let _ = close(&mut rig);
    // table copy 1 is block 69 (4 side blocks + 64 chunk blocks + header copy 1)
    must(
        rig.io
            .inner_mut()
            .corrupt_medium_bit("/pool", 69 * u64::from(BLOCK) + 200, 3),
        "bit",
    );
    let events = rig.open(Policy::Report);
    eprintln!("R1 open: {events:?}");
    assert!(
        events.contains(&Event::Unreadable { slot: 0 }),
        "{events:?}"
    );
    let fresh = rig.add(9);
    assert_eq!(fresh.slot(), 0);
    assert_eq!(rig.logs.record(fresh), Ok(&b""[..]));
    let events = rig.reopen(Policy::Report);
    let (again, report) = opened(&events, 0);
    eprintln!("R1 reopen: {report:?} record={:?}", rig.logs.record(again));
    assert_eq!(
        rig.logs.record(again),
        Ok(&b""[..]),
        "a new log shows an earlier log's record"
    );
}

/// R2b: one transient read error on a record copy. The defect it
/// reproduced: the newest record was replaced by the older. A read that
/// fails at opening is read once more before it is judged (C7), so the
/// record is kept, from both copies, at that opening and the next.
#[test]
fn r2b_one_failed_read_of_a_record_copy_keeps_the_record() {
    let (mut rig, log) = Rig::with_log();
    for area in [&b"one"[..], &b"two"[..]] {
        assert_eq!(
            rig.logs.set_record(&mut rig.io, &mut rig.x, log, area),
            Ok(())
        );
        let _ = rig.settle();
    }
    let _ = close(&mut rig);
    let n = rig.io.submitted();
    // A clean opening first, to learn the numbers of its reads.
    let events = rig.open(Policy::Report);
    let (l, _) = opened(&events, 0);
    assert_eq!(rig.logs.record(l), Ok(&b"two"[..]));
    let mut reads = Vec::new();
    for s in rig.io.since(n) {
        let (k, _, off) = s.describe();
        if k == Kind::Read {
            reads.push((s.number() - n, off));
        }
    }
    let _ = close(&mut rig);
    // records of slot 0: block 2 (copy 0) and block 70 (copy 1)
    for target in [2u64, 70] {
        let rel = reads
            .iter()
            .find(|(_, off)| *off == Some(target * u64::from(BLOCK)))
            .map(|r| r.0);
        let Some(rel) = rel else {
            panic!("no read of block {target}")
        };
        let n = rig.io.submitted();
        rig.io
            .inner_mut()
            .place_disk_fault(n + rel + 1, PlacedFault::Fail);
        let events = rig.open(Policy::Report);
        // The fault fell on the read of that copy.
        let read = rig.io.at(n + rel).map(|s| s.describe().2);
        assert_eq!(read, Some(Some(target * u64::from(BLOCK))));
        let (l, report) = opened(&events, 0);
        assert_eq!(report.record(), Copies::Two, "block {target}: {report:?}");
        assert_eq!(rig.logs.record(l), Ok(&b"two"[..]), "block {target}");
        let _ = close(&mut rig);
        let events = rig.open(Policy::Report);
        let (l, report) = opened(&events, 0);
        assert_eq!(report.record(), Copies::Two, "block {target}: {report:?}");
        assert_eq!(rig.logs.record(l), Ok(&b"two"[..]), "block {target}");
        let _ = close(&mut rig);
    }
}

/// R7: both record copies unreadable: the area is what the staging buffer still held.
#[test]
fn r7_no_record_copy_and_a_stale_area() {
    let (mut rig, log) = Rig::with_log();
    for area in [&b"one"[..], &b"two"[..]] {
        assert_eq!(
            rig.logs.set_record(&mut rig.io, &mut rig.x, log, area),
            Ok(())
        );
        let _ = rig.settle();
    }
    let _ = close(&mut rig);
    for block in [2u64, 70] {
        must(
            rig.io
                .inner_mut()
                .corrupt_medium_bit("/pool", block * u64::from(BLOCK) + 100, 5),
            "a bit",
        );
    }
    let events = rig.open(Policy::Report);
    let (l, report) = opened(&events, 0);
    eprintln!(
        "R7: {report:?} record={:?}",
        rig.logs.record(l).map(|b| b.to_vec())
    );
    assert_eq!(report.record(), Copies::None);
    assert_eq!(
        rig.logs.record(l),
        Ok(&b""[..]),
        "record: None, with the area empty"
    );
}
