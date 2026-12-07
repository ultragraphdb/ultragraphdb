// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Two copies of every block beside the chunks (contract C7, C8, W11):
//! damage to one is outlasted, and the opening that finds it writes the
//! damaged copy again from the other; damage to both is reported, never
//! silent. The header lost in both copies refuses the pool as no pool; a
//! table block lost in both makes its slots unreadable and leaves the
//! other blocks' logs; a record lost in both is reported with the log, its
//! area empty, until its user sets one again.

use super::probe::{close, closed, flip, forge, newest_table, place_of, written, ENTRY_AT};
use super::rig::{opened, Rig, BLOCK};
use longshore_file::check::{must, Kind};
use longshore_wal::raw::Part;
use longshore_wal::{Copies, Event, Log, LogClass, Policy, WalError, WalSizes};

/// Damage copy `copy` of `part` on the medium: one bit of its body.
fn damage(rig: &mut Rig, part: Part) {
    let block = place_of(rig, part);
    flip(rig, block, 100, 3);
}

/// Open the pool, which must open; what it reported, and the blocks it
/// wrote while opening.
fn open_noting(rig: &mut Rig) -> (Vec<Event>, Vec<u64>) {
    let from = rig.submitted();
    let events = rig.open(Policy::Report);
    assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
    (events, written(rig, from, Kind::Write))
}

/// A closed pool whose log holds three ops and was given the record
/// `old`, then `new`: the first set writes copy 1, the second copy 0
/// (C8).
fn closed_with_records() -> (Rig, Log) {
    let (mut rig, log) = Rig::with_log();
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 100, fill);
    }
    let _: Vec<Event> = rig.settle();
    for area in [&b"old"[..], b"new"] {
        must(
            rig.logs.set_record(&mut rig.io, &mut rig.x, log, area),
            "set",
        );
        assert_eq!(rig.settle(), vec![Event::RecordSet { log }]);
    }
    close(&mut rig);
    (rig, log)
}

/// Two logs of one class in the table's first block, one of another in
/// its second, each with an entry; closed.
fn two_blocks() -> (Rig, [Log; 3]) {
    let class = |logs| LogClass::new(logs, 2 * BLOCK, 6 * u64::from(BLOCK)).with_chunks(2);
    let sizes = WalSizes::new(8 * u64::from(BLOCK), 6)
        .with_class(class(2))
        .with_class(class(1));
    let mut rig = Rig::new(sizes);
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    let mut logs = Vec::new();
    for (of, identity) in [(0, 7), (0, 8), (1, 9)] {
        let log = must(rig.logs.add(&mut rig.io, &mut rig.x, of, identity), "add");
        assert_eq!(rig.settle(), vec![Event::Added { log }]);
        let _: u64 = rig.append(log, 100, 1);
        let _: Vec<Event> = rig.settle();
        logs.push(log);
    }
    close(&mut rig);
    assert_eq!(logs.iter().map(|l| l.slot()).collect::<Vec<_>>(), [0, 1, 2]);
    (rig, [logs[0], logs[1], logs[2]])
}

#[test]
fn a_pool_that_lost_both_copies_of_its_header_is_no_pool() {
    let (mut rig, _) = closed(3);
    damage(&mut rig, Part::Header(0));
    damage(&mut rig, Part::Header(1));
    let events = rig.open(Policy::Report);
    assert_eq!(events, vec![Event::Failed(WalError::NotAPool)]);
}

#[test]
fn a_header_copy_damaged_is_written_again_by_the_opening() {
    for copy in [0, 1] {
        let (mut rig, log) = closed(3);
        damage(&mut rig, Part::Header(copy));
        let (events, wrote) = open_noting(&mut rig);
        let (_, report) = opened(&events, log.slot());
        assert_eq!((report.prefix(), report.held()), (3, false), "{report:?}");
        let at = place_of(&rig, Part::Header(copy));
        assert!(wrote.contains(&at), "copy {copy} at {at}: {wrote:?}");
        close(&mut rig);
        // Only the copy written again is left: the pool opens by it.
        damage(&mut rig, Part::Header(1 - copy));
        let (next, _) = open_noting(&mut rig);
        assert_eq!(opened(&next, log.slot()).1.prefix(), 3);
    }
}

#[test]
fn a_table_block_lost_in_both_copies_leaves_its_slots_unreadable() {
    let (mut rig, [_, _, other]) = two_blocks();
    damage(&mut rig, Part::Table(0, 0));
    damage(&mut rig, Part::Table(1, 0));
    let (events, _) = open_noting(&mut rig);
    for slot in [0, 1] {
        assert!(events.contains(&Event::Unreadable { slot }), "{events:?}");
        let held = events
            .iter()
            .any(|e| matches!(e, Event::Opened { log, .. } if log.slot() == slot));
        assert!(!held, "slot {slot} holds no log: {events:?}");
    }
    let (log, report) = opened(&events, other.slot());
    assert_eq!((report.prefix(), report.held()), (1, false), "{report:?}");
    assert_eq!(report.table(), Copies::Two);
    // The slots take logs again, and the free chunks hold them.
    let again = rig.add(70);
    assert_eq!(again.slot(), 0);
    assert_eq!(rig.append(again, 100, 2), 1);
    assert_eq!(rig.append(log, 100, 2), 2);
    let _: Vec<Event> = rig.settle();
}

#[test]
fn a_table_copy_damaged_holds_its_logs_and_is_written_again() {
    for copy in [0, 1] {
        let (mut rig, [a, b, other]) = two_blocks();
        damage(&mut rig, Part::Table(copy, 0));
        let (events, wrote) = open_noting(&mut rig);
        let at = place_of(&rig, Part::Table(copy, 0));
        assert!(wrote.contains(&at), "copy {copy} at {at}: {wrote:?}");
        for log in [a, b] {
            let (log, report) = opened(&events, log.slot());
            assert!(report.held() && report.table() == Copies::One, "{report:?}");
            // Its user takes it as found.
            must(
                rig.logs
                    .truncate(&mut rig.io, &mut rig.x, log, report.prefix()),
                "truncate",
            );
            let _: Vec<Event> = rig.settle();
        }
        let (_, whole) = opened(&events, other.slot());
        assert!(!whole.held() && whole.table() == Copies::Two, "{whole:?}");
        let next = rig.reopen(Policy::Report);
        for slot in [0, 1, 2] {
            let (_, now) = opened(&next, slot);
            assert!(!now.held() && now.table() == Copies::Two, "{now:?}");
        }
    }
}

#[test]
fn a_record_lost_in_both_copies_is_reported_until_one_is_set() {
    let (mut rig, log) = closed_with_records();
    damage(&mut rig, Part::Record(0, log.slot()));
    damage(&mut rig, Part::Record(1, log.slot()));
    for _ in 0..2 {
        let (events, _) = open_noting(&mut rig);
        let (found, report) = opened(&events, 0);
        assert!(!report.held(), "a record holds no log: {report:?}");
        assert_eq!(report.record(), Copies::None, "{report:?}");
        assert_eq!(rig.logs.record(found), Ok(&b""[..]));
        close(&mut rig);
    }
    let events = rig.open(Policy::Report);
    let (found, _) = opened(&events, 0);
    let from = rig.submitted();
    must(
        rig.logs.set_record(&mut rig.io, &mut rig.x, found, b"anew"),
        "set",
    );
    assert_eq!(rig.settle(), vec![Event::RecordSet { log: found }]);
    // One copy is written. C8 says copy 0, with neither verifying; the
    // set writes copy 1 (tests/README.md, section 6). Either way the
    // other is still damaged, so the next opening reads the record from
    // one copy, and writes the other again from it. Both verify at the
    // opening after.
    let places = [0, 1].map(|copy| place_of(&rig, Part::Record(copy, found.slot())));
    let wrote = written(&rig, from, Kind::Write);
    assert!(wrote.len() == 1 && places.contains(&wrote[0]), "{wrote:?}");
    for copies in [Copies::One, Copies::Two] {
        let next = rig.reopen(Policy::Report);
        let (now, report) = opened(&next, 0);
        assert_eq!(report.record(), copies, "{report:?}");
        assert_eq!(rig.logs.record(now), Ok(&b"anew"[..]));
    }
}

#[test]
fn a_record_copy_damaged_is_written_again_by_the_opening() {
    // Copy 0 holds the newer record: with it damaged the older is read,
    // as C8 warns; with copy 1 damaged the newer.
    for (copy, area) in [(0, &b"old"[..]), (1, b"new")] {
        let (mut rig, log) = closed_with_records();
        damage(&mut rig, Part::Record(copy, log.slot()));
        let (events, wrote) = open_noting(&mut rig);
        let at = place_of(&rig, Part::Record(copy, log.slot()));
        assert!(wrote.contains(&at), "copy {copy} at {at}: {wrote:?}");
        let (again, report) = opened(&events, log.slot());
        assert!(!report.held(), "a record holds no log: {report:?}");
        assert_eq!(report.record(), Copies::One, "{report:?}");
        assert_eq!(rig.logs.record(again), Ok(area), "copy {copy}");
        // Written again from the copy read: both copies verify.
        let next = rig.reopen(Policy::Report);
        let (now, healed) = opened(&next, log.slot());
        assert_eq!(healed.record(), Copies::Two, "{healed:?}");
        assert_eq!(rig.logs.record(now), Ok(area), "copy {copy}");
    }
}

// C7, Layouts: an entry of the table whose numbers do not keep the plan's
// bounds makes its copy one that does not verify, though its checksum
// holds: the log is read from the other copy, and held for it.
#[test]
fn a_table_copy_with_an_entry_out_of_bounds_does_not_verify() {
    let (mut rig, log) = closed(3);
    let newest = newest_table(&rig);
    // The beginning's op, 1, made 0; the block's checksum made to hold.
    forge(&mut rig, newest, &[(ENTRY_AT + 24, 0x01)]);
    let events = rig.open(Policy::Report);
    assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
    let there = events
        .iter()
        .any(|e| matches!(e, Event::Opened { log: l, .. } if l.slot() == log.slot()));
    assert!(there, "the log vanished without a report: {events:?}");
    let (_, report) = opened(&events, log.slot());
    assert_eq!(report.table(), Copies::One, "{report:?}");
    assert!(report.held(), "{report:?}");
}
