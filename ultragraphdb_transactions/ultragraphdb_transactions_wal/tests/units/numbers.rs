// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Numbers read from the disk at their end (the bounds table: barrier
//! numbers are not reached by counting, but a block may bear any). A
//! table block or a record whose number is the highest there is does not
//! verify, as no set wrote it, and its other copy is read; and a number
//! one below it makes nothing overflow.

use super::probe::{self, TABLE_AT, forge};
use super::rig::{BLOCK, Rig, opened};
use longshore_common::io::{Io, Op};
use longshore_file::check::{fail, must};
use ultragraphdb_transactions_wal::{Copies, Event, Log, Policy};

/// The first block of slot 0's record, in copy 0 and in copy 1: after the
/// header and the table's one block, on either side of the chunks.
const RECORD_AT: [u64; 2] = [2, 70];

/// The eight bytes at `at` of the block the set wrote last among
/// `blocks`, as it staged it, and that block.
fn last_written(rig: &mut Rig, blocks: [u64; 2], at: usize) -> (u64, u64) {
    let block = u64::from(BLOCK);
    let last = rig
        .io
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
        fail(format_args!("no block of {blocks:?} was written"))
    };
    let from = off as usize + at;
    let mut number = [0u8; 8];
    number.copy_from_slice(&rig.io.buf(buf)[from..from + 8]);
    (u64::from_le_bytes(number), written)
}

/// Make the eight bytes at `at` of block `block`, which hold `now`, hold
/// `then`, with the block's checksum made right.
fn renumber(rig: &mut Rig, block: u64, at: usize, now: u64, then: u64) {
    let flips = (now ^ then).to_le_bytes();
    let changes: Vec<(usize, u8)> = flips
        .iter()
        .enumerate()
        .filter(|(_, bits)| **bits != 0)
        .map(|(i, bits)| (at + i, *bits))
        .collect();
    forge(rig, block, &changes);
}

// The table's newest block says a barrier numbered `u64::MAX` wrote it.
// No set did: the block is one that does not verify, the log is found
// through the other copy and held for that, and nothing overflows.
#[test]
fn a_table_block_numbered_with_the_highest_number_does_not_verify() {
    // The ceiling itself (`1 << 63`) is as far beyond what a set writes.
    for highest in [1u64 << 63, u64::MAX] {
        table_numbered(highest);
    }
}

/// [`a_table_block_numbered_with_the_highest_number_does_not_verify`],
/// with the number `highest`.
fn table_numbered(highest: u64) {
    let (mut rig, log) = probe::closed(3);
    let (number, block) = last_written(&mut rig, TABLE_AT, 8);
    assert!(number > 0 && number < 100, "{number}");
    renumber(&mut rig, block, 8, number, highest);
    let events = rig.open(Policy::Report);
    let (held, report) = opened(&events, log.slot());
    assert_eq!(events.last(), Some(&Event::Ready));
    assert_eq!(report.table(), Copies::One, "{report:?}");
    assert_eq!((report.prefix(), report.held()), (3, true), "{report:?}");
    // Its user takes the log as it was found, and it goes on: the copy
    // read showed op 3 as its target, and not yet as flushed.
    must(
        rig.logs.truncate(&mut rig.io, &mut rig.x, held, 3),
        "truncate",
    );
    let resolved = [
        Event::Truncated { log: held },
        Event::Flushed { log: held, op: 3 },
    ];
    assert_eq!(rig.settle(), resolved);
    assert_eq!(rig.append(held, 100, 4), 4);
    let _: Vec<Event> = rig.settle();
    let reopened = rig.reopen(Policy::Report);
    let (_, whole) = opened(&reopened, log.slot());
    assert_eq!((whole.prefix(), whole.held()), (4, false), "{whole:?}");
    assert_eq!(whole.table(), Copies::Two);
}

// A number just below the ceiling (`1 << 63`) is accepted, goes on without
// overflowing, and what it flushes survives reopening (numbers at or above the
// ceiling are rejected as corrupt so a barrier never writes an unreadable
// number).
#[test]
fn barriers_go_on_from_a_number_next_to_the_highest() {
    let (mut rig, log) = probe::closed(3);
    let (number, block) = last_written(&mut rig, TABLE_AT, 8);
    renumber(&mut rig, block, 8, number, (1u64 << 63) - 3);
    let events = rig.open(Policy::Report);
    let (again, report) = opened(&events, log.slot());
    assert_eq!((report.prefix(), report.held()), (3, false), "{report:?}");
    assert_eq!(rig.append(again, 100, 4), 4);
    rig.drive();
    let flushed = [
        Event::Landed { log: again, op: 4 },
        Event::Flushed { log: again, op: 4 },
    ];
    assert_eq!(rig.drain(), flushed);
    let reopened = rig.reopen(Policy::Report);
    let (_, whole) = opened(&reopened, log.slot());
    assert_eq!((whole.prefix(), whole.held()), (4, false), "{whole:?}");
}

// The same of a record: its own number, and the `born` it bears, which
// is a barrier's.
#[test]
fn a_record_numbered_with_the_highest_number_does_not_verify() {
    // The ceiling itself (`1 << 63`), and the highest number there is.
    let cases = [8, 24]
        .into_iter()
        .flat_map(|at| [(at, 1u64 << 63), (at, u64::MAX)]);
    for (at, highest) in cases {
        let (mut rig, log) = Rig::with_log();
        must(
            rig.logs.set_record(&mut rig.io, &mut rig.x, log, b"a word"),
            "record",
        );
        assert_eq!(rig.settle(), vec![Event::RecordSet { log }]);
        probe::close(&mut rig);
        let (number, block) = last_written(&mut rig, RECORD_AT, at);
        assert_eq!(number, 1, "the first record, of the first log");
        renumber(&mut rig, block, at, number, highest);
        let events = rig.open(Policy::Report);
        let (again, report) = opened(&events, log.slot());
        assert_eq!(events.last(), Some(&Event::Ready));
        // The copy creating left is no log's: the area is empty, and the
        // report says one copy was all there was.
        assert_eq!(report.record(), Copies::One, "{report:?}");
        assert!(!report.held(), "a record holds no log: {report:?}");
        assert_eq!(rig.logs.record(again), Ok(&[][..]));
        // A record is set again, and found.
        must(
            rig.logs.set_record(&mut rig.io, &mut rig.x, again, b"anew"),
            "record",
        );
        assert_eq!(rig.settle(), vec![Event::RecordSet { log: again }]);
        let reopened = rig.reopen(Policy::Report);
        let (last, found) = opened(&reopened, log.slot());
        assert_eq!(found.record(), Copies::Two, "{found:?}");
        assert_eq!(rig.logs.record(last), Ok(&b"anew"[..]));
    }
}

/// The `born` of the log in `slot` as the last table block written since
/// the `from`-th operation has it.
fn born_of(rig: &mut Rig, from: u64, slot: u32) -> u64 {
    let entry = probe::entry_written(rig, from, slot);
    let mut born = [0u8; 8];
    born.copy_from_slice(&entry[16..24]);
    u64::from_le_bytes(born)
}

// C7, C8: the set's barrier numbers go on above every record's `born`.
// With both copies of the table lost, nothing else holds the numbers up:
// a log added to the slot again is born above the earlier log's, and an
// opening does not take that log's record for its own.
#[test]
fn barriers_go_on_above_a_records_born() {
    let (mut rig, first) = Rig::with_log();
    // Barriers enough that the numbers of a set that forgot them would
    // come to the `born` of the slot's next log.
    probe::fill(&mut rig, first, 4);
    assert_eq!(rig.logs.remove(&mut rig.io, &mut rig.x, first), Ok(()));
    let _: Vec<Event> = rig.settle();
    let log = rig.add(8);
    assert_eq!(log.slot(), 0);
    must(
        rig.logs.set_record(&mut rig.io, &mut rig.x, log, b"old"),
        "record",
    );
    assert_eq!(rig.settle(), vec![Event::RecordSet { log }]);
    probe::close(&mut rig);
    let (born, _) = last_written(&mut rig, RECORD_AT, 24);
    for block in TABLE_AT {
        probe::flip(&mut rig, block, 200, 3);
    }
    let events = rig.open(Policy::Report);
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
        let fresh = rig.add(100 + round);
        assert_eq!(fresh.slot(), 0);
        let now = born_of(&mut rig, from, 0);
        if now >= born {
            let again = rig.reopen(Policy::Report);
            let (found, _) = opened(&again, 0);
            assert_eq!(rig.logs.record(found), Ok(&b""[..]), "born {now}");
            return;
        }
        if (born - now) % 2 == 1 && !stepped {
            // A log of the other slot.
            let _: Log = rig.add(200);
            stepped = true;
        }
        assert_eq!(rig.logs.remove(&mut rig.io, &mut rig.x, fresh), Ok(()));
        let _: Vec<Event> = rig.settle();
    }
    fail(format_args!("no log was born at {born}"));
}
