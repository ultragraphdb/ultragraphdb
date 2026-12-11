// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The tests of which copy an opening takes (`src/types/logs/logs_copies.rs`, contract C7, C8).

use crate::utils_test::copies::{closed_with_records, damage, open_noting};
use crate::utils_test::must::must;
use crate::utils_test::probe;
use crate::utils_test::probe::{
    ENTRY_AT, TABLE_AT, close, closed, forge, newest_table, place_of, written,
};
use crate::utils_test::review::close_settled;
use longshore_common::io::{Io, Op};
use longshore_common::sim::PlacedFault;
use longshore_file::check::Kind;
use ultragraphdb_tool_bdd::{TestError, TestResult};
use ultragraphdb_transactions_wal::{
    Copies, Event, Log, LogClass, Part, Policy, TestRig, WalSizes,
};

/// Bytes of a block of the rig's pool.
const BLOCK: u32 = TestRig::BLOCK;

// From `units/copies.rs`:
// Two copies of every block beside the chunks (contract C7, C8, W11):
// damage to one is outlasted, and the opening that finds it writes the
// damaged copy again from the other; damage to both is reported, never
// silent. The header lost in both copies refuses the pool as no pool; a
// table block lost in both makes its slots unreadable and leaves the
// other blocks' logs; a record lost in both is reported with the log, its
// area empty, until its user sets one again.

/// Two logs of one class in the table's first block, one of another in
/// its second, each with an entry; closed.
fn two_blocks() -> TestResult<(TestRig, [Log; 3])> {
    let class = |logs| LogClass::new(logs, 2 * BLOCK, 6 * u64::from(BLOCK)).with_chunks(2);
    let sizes = WalSizes::new(8 * u64::from(BLOCK), 6)
        .with_class(class(2))
        .with_class(class(1));
    let mut rig = TestRig::new(sizes)?;
    must(
        rig.call(|logs, io, x| logs.create(io, x, "/pool")),
        "create",
    )?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    let mut logs = Vec::new();
    for (of, identity) in [(0, 7), (0, 8), (1, 9)] {
        let log = must(rig.call(|set, io, x| set.add(io, x, of, identity)), "add")?;
        assert_eq!(rig.settle()?, vec![Event::Added { log }]);
        let _: u64 = rig.append(log, 100, 1)?;
        let _: Vec<Event> = rig.settle()?;
        logs.push(log);
    }
    close(&mut rig)?;
    assert_eq!(logs.iter().map(|l| l.slot()).collect::<Vec<_>>(), [0, 1, 2]);
    Ok((rig, [logs[0], logs[1], logs[2]]))
}

#[test]
fn a_table_block_lost_in_both_copies_leaves_its_slots_unreadable() -> TestResult {
    let (mut rig, [_, _, other]) = two_blocks()?;
    damage(&mut rig, Part::Table(0, 0))?;
    damage(&mut rig, Part::Table(1, 0))?;
    let (events, _) = open_noting(&mut rig)?;
    for slot in [0, 1] {
        assert!(events.contains(&Event::Unreadable { slot }), "{events:?}");
        let held = events
            .iter()
            .any(|e| matches!(e, Event::Opened { log, .. } if log.slot() == slot));
        assert!(!held, "slot {slot} holds no log: {events:?}");
    }
    let (log, report) = TestRig::opened(&events, other.slot())?;
    assert_eq!((report.prefix(), report.held()), (1, false), "{report:?}");
    assert_eq!(report.table(), Copies::Two);
    // The slots take logs again, and the free chunks hold them.
    let again = rig.add(70)?;
    assert_eq!(again.slot(), 0);
    assert_eq!(rig.append(again, 100, 2)?, 1);
    assert_eq!(rig.append(log, 100, 2)?, 2);
    let _: Vec<Event> = rig.settle()?;
    Ok(())
}

#[test]
fn a_table_copy_damaged_holds_its_logs_and_is_written_again() -> TestResult {
    for copy in [0, 1] {
        let (mut rig, [a, b, other]) = two_blocks()?;
        damage(&mut rig, Part::Table(copy, 0))?;
        let (events, wrote) = open_noting(&mut rig)?;
        let at = place_of(&rig, Part::Table(copy, 0))?;
        assert!(wrote.contains(&at), "copy {copy} at {at}: {wrote:?}");
        for log in [a, b] {
            let (log, report) = TestRig::opened(&events, log.slot())?;
            assert!(report.held() && report.table() == Copies::One, "{report:?}");
            // Its user takes it as found.
            must(
                rig.call(|logs, io, x| logs.truncate(io, x, log, report.prefix())),
                "truncate",
            )?;
            let _: Vec<Event> = rig.settle()?;
        }
        let (_, whole) = TestRig::opened(&events, other.slot())?;
        assert!(!whole.held() && whole.table() == Copies::Two, "{whole:?}");
        let next = rig.reopen(Policy::Report)?;
        for slot in [0, 1, 2] {
            let (_, now) = TestRig::opened(&next, slot)?;
            assert!(!now.held() && now.table() == Copies::Two, "{now:?}");
        }
    }
    Ok(())
}

#[test]
fn a_record_lost_in_both_copies_is_reported_until_one_is_set() -> TestResult {
    let (mut rig, log) = closed_with_records()?;
    damage(&mut rig, Part::Record(0, log.slot()))?;
    damage(&mut rig, Part::Record(1, log.slot()))?;
    for _ in 0..2 {
        let (events, _) = open_noting(&mut rig)?;
        let (found, report) = TestRig::opened(&events, 0)?;
        assert!(!report.held(), "a record holds no log: {report:?}");
        assert_eq!(report.record(), Copies::None, "{report:?}");
        assert_eq!(rig.logs().record(found), Ok(&b""[..]));
        close(&mut rig)?;
    }
    let events = rig.open(Policy::Report)?;
    let (found, _) = TestRig::opened(&events, 0)?;
    let from = rig.submitted();
    must(
        rig.call(|logs, io, x| logs.set_record(io, x, found, b"anew")),
        "set",
    )?;
    assert_eq!(rig.settle()?, vec![Event::RecordSet { log: found }]);
    // Neither copy was read, so both are written (C8), copy 0 first:
    // both verify at the next opening and at the one after.
    let places = [0, 1]
        .into_iter()
        .map(|copy| place_of(&rig, Part::Record(copy, found.slot())))
        .collect::<TestResult<Vec<u64>>>()?;
    let wrote = written(&rig, from, Kind::Write);
    assert_eq!(wrote, places.to_vec());
    for copies in [Copies::Two, Copies::Two] {
        let next = rig.reopen(Policy::Report)?;
        let (now, report) = TestRig::opened(&next, 0)?;
        assert_eq!(report.record(), copies, "{report:?}");
        assert_eq!(rig.logs().record(now), Ok(&b"anew"[..]));
    }
    Ok(())
}

// C7, Layouts: an entry of the table whose numbers do not keep the plan's
// bounds makes its copy one that does not verify, though its checksum
// holds: the log is read from the other copy, and held for it.
#[test]
fn a_table_copy_with_an_entry_out_of_bounds_does_not_verify() -> TestResult {
    let (mut rig, log) = closed(3)?;
    let newest = newest_table(&rig)?;
    // The beginning's op, 1, made 0; the block's checksum made to hold.
    forge(&mut rig, newest, &[(ENTRY_AT + 24, 0x01)])?;
    let events = rig.open(Policy::Report)?;
    assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
    let there = events
        .iter()
        .any(|e| matches!(e, Event::Opened { log: l, .. } if l.slot() == log.slot()));
    assert!(there, "the log vanished without a report: {events:?}");
    let (_, report) = TestRig::opened(&events, log.slot())?;
    assert_eq!(report.table(), Copies::One, "{report:?}");
    assert!(report.held(), "{report:?}");
    Ok(())
}

// From `units/mutants/copies.rs`:
// Which copy of a block an opening takes when both verify with one
// number, as creating leaves them (`copies.rs`): copy 0, whichever copy
// was read first. Opening writes the copy it took again, in place, so
// the place it writes says which it took.

/// A pool just made, with no log and no barrier since: every block
/// beside the chunks has two copies of one number. Opened after a power
/// loss with the `fail`-th operation of the opening failed, if any; the
/// blocks it wrote.
fn fresh_opened(fail: Option<u64>) -> TestResult<(TestRig, Vec<u64>)> {
    let mut rig = TestRig::new(TestRig::sizes())?;
    must(
        rig.call(|logs, io, x| logs.create(io, x, "/pool")),
        "create",
    )?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    rig.power_loss();
    let n = rig.submitted();
    if let Some(at) = fail {
        rig.io_mut()
            .inner_mut()
            .place_disk_fault(n + at, PlacedFault::Fail);
    }
    let events = rig.open(Policy::Report)?;
    assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
    if let Some(at) = fail {
        assert_eq!(rig.io().inner().disk_fault_counters().placed_fail(), 1);
        let failed = rig.io().at(n + at - 1).map(|s| s.describe());
        let block = failed
            .and_then(|(_, _, off)| off)
            .map(|o| o / u64::from(rig.block()));
        let parts = [
            Part::Table(0, 0),
            Part::Table(1, 0),
            Part::Record(0, 0),
            Part::Record(1, 0),
        ]
        .into_iter()
        .map(|p| place_of(&rig, p))
        .collect::<TestResult<Vec<u64>>>()?;
        assert!(block.is_some_and(|b| parts.contains(&b)), "{failed:?}");
    }
    let wrote = written(&rig, n, Kind::Write);
    Ok((rig, wrote))
}

/// Of a table block, and of a record, whose copies have one number, copy
/// 0 is taken, whichever copy's read was failed and read again after the
/// other's. The opening writes copy 0 again and not copy 1.
#[test]
fn of_two_copies_with_one_number_copy_0_is_taken() -> TestResult {
    // The opening's operations: the file, the header's two copies, the
    // table block's two, then the records' (slot 0's copy 0 first).
    let cases = [
        (None, "in order"),
        (Some(4), "the table's copy 0 read again"),
        (Some(5), "the table's copy 1 read again"),
        (Some(6), "slot 0's record's copy 0 read again"),
        (Some(7), "slot 0's record's copy 1 read again"),
    ];
    for (fail, what) in cases {
        let (rig, wrote) = fresh_opened(fail)?;
        for part in [Part::Table(0, 0), Part::Record(0, 0)] {
            let at = place_of(&rig, part)?;
            assert!(wrote.contains(&at), "{what}: {part:?} at {at}: {wrote:?}");
        }
        for part in [Part::Table(1, 0), Part::Record(1, 0)] {
            let at = place_of(&rig, part)?;
            assert!(!wrote.contains(&at), "{what}: {part:?} at {at}: {wrote:?}");
        }
    }
    Ok(())
}

// From `units/numbers.rs`:
// Numbers read from the disk at their end (the bounds table: barrier
// numbers are not reached by counting, but a block may bear any). A
// table block or a record whose number is the highest there is does not
// verify, as no set wrote it, and its other copy is read; and a number
// one below it makes nothing overflow.

/// The first block of slot 0's record, in copy 0 and in copy 1: after the
/// header and the table's one block, on either side of the chunks.
const RECORD_AT: [u64; 2] = [2, 70];

/// The eight bytes at `at` of the block the set wrote last among
/// `blocks`, as it staged it, and that block.
fn last_written(rig: &mut TestRig, blocks: [u64; 2], at: usize) -> TestResult<(u64, u64)> {
    let block = u64::from(BLOCK);
    let last = rig
        .io()
        .since(0)
        .filter_map(|s| {
            if let Op::FileWrite {
                buf, off, file_off, ..
            } = s.op()
            {
                blocks
                    .contains(&(file_off / block))
                    .then_some((file_off / block, buf, off))
            } else {
                None
            }
        })
        .last();
    let Some((written, buf, off)) = last else {
        return Err(TestError::new(format!(
            "no block of {blocks:?} was written"
        )));
    };
    let from = off as usize + at;
    let mut number = [0u8; 8];
    number.copy_from_slice(&rig.io_mut().buf(buf)[from..from + 8]);
    Ok((u64::from_le_bytes(number), written))
}

/// Make the eight bytes at `at` of block `block`, which hold `now`, hold
/// `then`, with the block's checksum made right.
fn renumber(rig: &mut TestRig, block: u64, at: usize, now: u64, then: u64) -> TestResult {
    let flips = (now ^ then).to_le_bytes();
    let changes: Vec<(usize, u8)> = flips
        .iter()
        .enumerate()
        .filter(|(_, bits)| **bits != 0)
        .map(|(i, bits)| (at + i, *bits))
        .collect();
    forge(rig, block, &changes)?;
    Ok(())
}

// The table's newest block says a barrier numbered `u64::MAX` wrote it.
// No set did: the block is one that does not verify, the log is found
// through the other copy and held for that, and nothing overflows.
#[test]
fn a_table_block_numbered_with_the_highest_number_does_not_verify() -> TestResult {
    // The ceiling itself (`1 << 63`) is as far beyond what a set writes.
    for highest in [1u64 << 63, u64::MAX] {
        table_numbered(highest)?;
    }
    Ok(())
}

/// [`a_table_block_numbered_with_the_highest_number_does_not_verify`],
/// with the number `highest`.
fn table_numbered(highest: u64) -> TestResult {
    let (mut rig, log) = probe::closed(3)?;
    let (number, block) = last_written(&mut rig, TABLE_AT, 8)?;
    assert!(number > 0 && number < 100, "{number}");
    renumber(&mut rig, block, 8, number, highest)?;
    let events = rig.open(Policy::Report)?;
    let (held, report) = TestRig::opened(&events, log.slot())?;
    assert_eq!(events.last(), Some(&Event::Ready));
    assert_eq!(report.table(), Copies::One, "{report:?}");
    assert_eq!((report.prefix(), report.held()), (3, true), "{report:?}");
    // Its user takes the log as it was found, and it goes on: the copy
    // read showed op 3 as its target, and not yet as flushed.
    must(
        rig.call(|logs, io, x| logs.truncate(io, x, held, 3)),
        "truncate",
    )?;
    let resolved = [
        Event::Truncated { log: held },
        Event::Flushed { log: held, op: 3 },
    ];
    assert_eq!(rig.settle()?, resolved);
    assert_eq!(rig.append(held, 100, 4)?, 4);
    let _: Vec<Event> = rig.settle()?;
    let reopened = rig.reopen(Policy::Report)?;
    let (_, whole) = TestRig::opened(&reopened, log.slot())?;
    assert_eq!((whole.prefix(), whole.held()), (4, false), "{whole:?}");
    assert_eq!(whole.table(), Copies::Two);
    Ok(())
}

// A number just below the ceiling (`1 << 63`) is accepted, goes on without
// overflowing, and what it flushes survives reopening (numbers at or above the
// ceiling are rejected as corrupt so a barrier never writes an unreadable
// number).
#[test]
fn barriers_go_on_from_a_number_next_to_the_highest() -> TestResult {
    let (mut rig, log) = probe::closed(3)?;
    let (number, block) = last_written(&mut rig, TABLE_AT, 8)?;
    renumber(&mut rig, block, 8, number, (1u64 << 63) - 3)?;
    let events = rig.open(Policy::Report)?;
    let (again, report) = TestRig::opened(&events, log.slot())?;
    assert_eq!((report.prefix(), report.held()), (3, false), "{report:?}");
    assert_eq!(rig.append(again, 100, 4)?, 4);
    rig.drive()?;
    let flushed = [
        Event::Landed { log: again, op: 4 },
        Event::Flushed { log: again, op: 4 },
    ];
    assert_eq!(rig.drain(), flushed);
    let reopened = rig.reopen(Policy::Report)?;
    let (_, whole) = TestRig::opened(&reopened, log.slot())?;
    assert_eq!((whole.prefix(), whole.held()), (4, false), "{whole:?}");
    Ok(())
}

// The same of a record: its own number, and the `born` it bears, which
// is a barrier's.
#[test]
fn a_record_numbered_with_the_highest_number_does_not_verify() -> TestResult {
    // The ceiling itself (`1 << 63`), and the highest number there is.
    let cases = [8, 24]
        .into_iter()
        .flat_map(|at| [(at, 1u64 << 63), (at, u64::MAX)]);
    for (at, highest) in cases {
        let (mut rig, log) = TestRig::with_log()?;
        must(
            rig.call(|logs, io, x| logs.set_record(io, x, log, b"a word")),
            "record",
        )?;
        assert_eq!(rig.settle()?, vec![Event::RecordSet { log }]);
        probe::close(&mut rig)?;
        let (number, block) = last_written(&mut rig, RECORD_AT, at)?;
        assert_eq!(number, 1, "the first record, of the first log");
        renumber(&mut rig, block, at, number, highest)?;
        let events = rig.open(Policy::Report)?;
        let (again, report) = TestRig::opened(&events, log.slot())?;
        assert_eq!(events.last(), Some(&Event::Ready));
        // The copy creating left is no log's: the area is empty, and the
        // report says one copy was all there was.
        assert_eq!(report.record(), Copies::One, "{report:?}");
        assert!(!report.held(), "a record holds no log: {report:?}");
        assert_eq!(rig.logs().record(again), Ok(&[][..]));
        // A record is set again, and found.
        must(
            rig.call(|logs, io, x| logs.set_record(io, x, again, b"anew")),
            "record",
        )?;
        assert_eq!(rig.settle()?, vec![Event::RecordSet { log: again }]);
        let reopened = rig.reopen(Policy::Report)?;
        let (last, found) = TestRig::opened(&reopened, log.slot())?;
        assert_eq!(found.record(), Copies::Two, "{found:?}");
        assert_eq!(rig.logs().record(last), Ok(&b"anew"[..]));
    }
    Ok(())
}

/// The `born` of the log in `slot` as the last table block written since
/// the `from`-th operation has it.
fn born_of(rig: &mut TestRig, from: u64, slot: u32) -> TestResult<u64> {
    let entry = probe::entry_written(rig, from, slot)?;
    let mut born = [0u8; 8];
    born.copy_from_slice(&entry[16..24]);
    Ok(u64::from_le_bytes(born))
}

// C7, C8: the set's barrier numbers go on above every record's `born`.
// With both copies of the table lost, nothing else holds the numbers up:
// a log added to the slot again is born above the earlier log's, and an
// opening does not take that log's record for its own.
#[test]
fn barriers_go_on_above_a_records_born() -> TestResult {
    let (mut rig, first) = TestRig::with_log()?;
    // Barriers enough that the numbers of a set that forgot them would
    // come to the `born` of the slot's next log.
    probe::fill(&mut rig, first, 4)?;
    assert_eq!(rig.call(|logs, io, x| logs.remove(io, x, first)), Ok(()));
    let _: Vec<Event> = rig.settle()?;
    let log = rig.add(8)?;
    assert_eq!(log.slot(), 0);
    must(
        rig.call(|logs, io, x| logs.set_record(io, x, log, b"old")),
        "record",
    )?;
    assert_eq!(rig.settle()?, vec![Event::RecordSet { log }]);
    probe::close(&mut rig)?;
    let (born, _) = last_written(&mut rig, RECORD_AT, 24)?;
    for block in TABLE_AT {
        probe::flip(&mut rig, block, 200, 3)?;
    }
    let events = rig.open(Policy::Report)?;
    assert!(
        events.contains(&Event::Unreadable { slot: 0 }),
        "{events:?}"
    );
    // Logs added to the slot and removed, until one is born at or above
    // the record's `born`; one more barrier, once, if the numbers would
    // step over it.
    let mut stepped = false;
    for round in 0..64 {
        let from = rig.submitted();
        let fresh = rig.add(100 + round)?;
        assert_eq!(fresh.slot(), 0);
        let now = born_of(&mut rig, from, 0)?;
        if now >= born {
            let again = rig.reopen(Policy::Report)?;
            let (found, _) = TestRig::opened(&again, 0)?;
            assert_eq!(rig.logs().record(found), Ok(&b""[..]), "born {now}");
            return Ok(());
        }
        if (born - now) % 2 == 1 && !stepped {
            // A log of the other slot.
            let _: Log = rig.add(200)?;
            stepped = true;
        }
        assert_eq!(rig.call(|logs, io, x| logs.remove(io, x, fresh)), Ok(()));
        let _: Vec<Event> = rig.settle()?;
    }
    Err(TestError::new(format!("no log was born at {born}")))
}

// From `units/review/records.rs`:
// The review's findings on records: barrier numbers against a record's
// `born`, a read of a record copy that fails once, and a record lost in
// both copies.

/// R2b: one transient read error on a record copy. The defect it
/// reproduced: the newest record was replaced by the older. A read that
/// fails at opening is read once more before it is judged (C7), so the
/// record is kept, from both copies, at that opening and the next.
#[test]
#[expect(
    clippy::let_underscore_untyped,
    clippy::shadow_unrelated,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
fn r2b_one_failed_read_of_a_record_copy_keeps_the_record() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    for area in [&b"one"[..], &b"two"[..]] {
        assert_eq!(
            rig.call(|logs, io, x| logs.set_record(io, x, log, area)),
            Ok(())
        );
        let _ = rig.settle()?;
    }
    let _ = close_settled(&mut rig)?;
    let n = rig.io().submitted();
    // A clean opening first, to learn the numbers of its reads.
    let events = rig.open(Policy::Report)?;
    let (l, _) = TestRig::opened(&events, 0)?;
    assert_eq!(rig.logs().record(l), Ok(&b"two"[..]));
    let mut reads = Vec::new();
    for s in rig.io().since(n) {
        let (k, _, off) = s.describe();
        if k == Kind::Read {
            reads.push((s.number() - n, off));
        }
    }
    let _ = close_settled(&mut rig)?;
    // records of slot 0: block 2 (copy 0) and block 70 (copy 1)
    for target in [2u64, 70] {
        let rel = reads
            .iter()
            .find(|(_, off)| *off == Some(target * u64::from(BLOCK)))
            .map(|r| r.0);
        let Some(rel) = rel else {
            return Err(TestError::new(format!("no read of block {target}")));
        };
        let n = rig.io().submitted();
        rig.io_mut()
            .inner_mut()
            .place_disk_fault(n + rel + 1, PlacedFault::Fail);
        let events = rig.open(Policy::Report)?;
        // The fault fell on the read of that copy.
        let read = rig.io().at(n + rel).map(|s| s.describe().2);
        assert_eq!(read, Some(Some(target * u64::from(BLOCK))));
        let (l, report) = TestRig::opened(&events, 0)?;
        assert_eq!(report.record(), Copies::Two, "block {target}: {report:?}");
        assert_eq!(rig.logs().record(l), Ok(&b"two"[..]), "block {target}");
        let _ = close_settled(&mut rig)?;
        let events = rig.open(Policy::Report)?;
        let (l, report) = TestRig::opened(&events, 0)?;
        assert_eq!(report.record(), Copies::Two, "block {target}: {report:?}");
        assert_eq!(rig.logs().record(l), Ok(&b"two"[..]), "block {target}");
        let _ = close_settled(&mut rig)?;
    }
    Ok(())
}
