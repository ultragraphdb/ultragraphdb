// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The tests of reading an entry (`src/types/logs/logs_read.rs`, contract C9).

use crate::utils_test::flight::{give, settle_keeping};
use crate::utils_test::must::must;
use crate::utils_test::probe::{CHUNKS, close, closed, fill, written};
use crate::utils_test::read_back::read;
use longshore_common::io::{Completion, Io};
use longshore_common::sim::{DiskFaults, PlacedFault};
use longshore_file::FileError;
use longshore_file::check::{Kind, Submitted};
use ultragraphdb_tool_bdd::{Context, TestError, TestResult};
use ultragraphdb_transactions_wal::{Event, Extents, Format, Log, LogClass, Part, Plain, Policy, RefusedError, TestRig, WalError, WalErrorEnum, WalSizes, part_at};

// From `units/change.rs`:
// Changes of a log's entry in the table (contract C10), records (C8),
// reads (C9), closing (C12) and poisoning (C11).
#[test]
fn an_entry_reads_back_verified_and_a_flipped_bit_is_reported() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    assert_eq!(rig.append(log, 5000, 2)?, 1);
    assert_eq!(rig.append(log, 300, 3)?, 2);
    let (extent, _) = rig.entry(100, 0)?;
    let into = (extent, 0, 2 * TestRig::BLOCK);
    let early = rig.call(|logs, io, x| logs.read(io, x, log, 2, into));
    assert_eq!(
        early,
        Err(RefusedError::busy()),
        "its write has not completed"
    );
    let none = rig.call(|logs, io, x| logs.read(io, x, log, 3, into));
    assert_eq!(none, Err(RefusedError::range()));
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    let _: Vec<Event> = rig.settle()?;
    let (result, bytes) = read(&mut rig, log, 1)?;
    assert_eq!(result, Ok(5000));
    assert!(bytes[64..5000].iter().all(|&b| b == 2));
    assert_eq!(read(&mut rig, log, 2)?.0, Ok(300));
    // Op 1 lies at the start of the first chunk: block 4 of the pool.
    let at = 4 * u64::from(TestRig::BLOCK) + 1000;
    must(
        rig.io_mut().inner_mut().corrupt_medium_bit("/pool", at, 3),
        "a bit",
    )?;
    assert_eq!(read(&mut rig, log, 1)?.0, Err(WalError::corrupt(1)));
    assert_eq!(
        read(&mut rig, log, 2)?.0,
        Ok(300),
        "a failed read poisons nothing"
    );
    Ok(())
}

// From `units/events.rs`:
// Events (contract C12): every accepted operation reported exactly once
// and as its own, none lost by not being pulled, none of an op its log
// no longer holds; and the edges the first review of this code found.
#[test]
fn a_read_is_refused_while_as_many_wait_to_be_told() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    let _: u64 = rig.append(log, 100, 1)?;
    let _: Vec<Event> = rig.settle()?;
    let (extent, _) = rig.entry(100, 0)?;
    let into = (extent, 0, TestRig::BLOCK);
    // Four reads are planned; none of their events is taken.
    for _ in 0..4 {
        assert_eq!(rig.call(|logs, io, x| logs.read(io, x, log, 1, into)), Ok(()));
        rig.drive()?;
    }
    assert_eq!(
        rig.call(|logs, io, x| logs.read(io, x, log, 1, into)),
        Err(RefusedError::busy())
    );
    let events = rig.drain();
    let read = Event::Read {
        log,
        op: 1,
        result: Ok(100),
    };
    assert_eq!(events, [read; 4]);
    assert_eq!(rig.call(|logs, io, x| logs.read(io, x, log, 1, into)), Ok(()));
    let _: Vec<Event> = rig.settle()?;
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    Ok(())
}

#[test]
fn a_read_of_an_entry_its_log_dropped_meanwhile_is_gone() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    let _: u64 = rig.append(log, 100, 1)?;
    let _: u64 = rig.append(log, 100, 2)?;
    let _: Vec<Event> = rig.settle()?;
    let (extent, _) = rig.entry(100, 0)?;
    assert_eq!(
        rig.call(|logs, io, x| logs.read(io, x, log, 2, (extent, 0, TestRig::BLOCK))),
        Ok(())
    );
    assert_eq!(rig.call(|logs, io, x| logs.truncate(io, x, log, 1)), Ok(()));
    let events = rig.settle()?;
    let gone = Event::Read {
        log,
        op: 2,
        result: Err(WalError::gone()),
    };
    // The read first (C12: the reads' events before the logs'), once.
    assert_eq!(events, [gone, Event::Truncated { log }]);
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    Ok(())
}

// From `units/flight.rs`:
// What the set does while an operation it submitted is, to it, still in
// flight (contract C4, C6, C8, C9, C10, C12): the backend carries the
// operation out, and the test keeps its completion back from the set
// until it chooses. A change waits for the log's entry writes; a read
// of an entry its log dropped meanwhile is gone; a record that lands
// under a sync waits for the next; `flushed` rises while later writes
// are out; a chunk dropped under a barrier is not freed by it; and a
// change waits for the last one's event to be taken.
// C9: a read of an op its log truncated and appended again while the read
// was in flight is gone: never the old entry returned as good.
#[test]
fn a_read_of_an_op_truncated_and_appended_again_meanwhile_is_gone() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    fill(&mut rig, log, 2)?;
    let extent = (rig.x_mut().take()).context("an extent to read into")?;
    let into = (extent, 0, 2 * TestRig::BLOCK);
    must(rig.call(|logs, io, x| logs.read(io, x, log, 2, into)), "read")?;
    let (_, kept) = settle_keeping(&mut rig, |s| s.describe().0 == Kind::Read)?;
    assert_eq!(kept.len(), 1, "the read");
    assert_eq!(rig.call(|logs, io, x| logs.truncate(io, x, log, 1)), Ok(()));
    assert_eq!(rig.settle()?, vec![Event::Truncated { log }]);
    assert_eq!(rig.append(log, 100, 9)?, 2);
    let _: Vec<Event> = rig.settle()?;
    let events = give(&mut rig, kept);
    let result = events.iter().find_map(|e| {
        if let Event::Read { op: 2, result, .. } = *e {
            Some(result)
        } else {
            None
        }
    });
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    // The log dropped op 2 while the read was in flight: `Gone` (C9),
    // whatever entry has its number since.
    let gone = Event::Read {
        log,
        op: 2,
        result: Err(WalError::gone()),
    };
    assert_eq!(events, [gone], "{result:?}");
    Ok(())
}

// From `units/limits.rs`:
// The bounds a call meets at run time (contract C9, C12, *Bounds*), each
// just inside, exactly at and just outside: the ops a read takes and the
// memory it reads into, a record's area, a log's entries quota, the entry
// writes in flight, the classes and identities `add` takes, and the
// length of a path. A refusal is typed, submits nothing and keeps no
// hold (C12, W7).
// C9: a read takes an op from the log's beginning to its last, landed,
// into memory of at least the blocks the entry fills.
#[test]
fn a_read_takes_the_ops_from_the_beginning_to_the_last() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    fill(&mut rig, log, 3)?;
    assert_eq!(rig.append(log, 2 * TestRig::BLOCK, 4)?, 4);
    let _: Vec<Event> = rig.settle()?;
    assert_eq!(rig.call(|logs, io, x| logs.trim(io, x, log, 1)), Ok(()));
    assert_eq!(rig.settle()?, [Event::Trimmed { log }]);
    let (into, _) = rig.entry(100, 0)?;
    let wide = (into, 0, 2 * TestRig::BLOCK);
    // Op 5 appended, its write not yet complete: `Busy`.
    assert_eq!(rig.append(log, 100, 5)?, 5);
    let before = rig.submitted();
    let early = rig.call(|logs, io, x| logs.read(io, x, log, 5, wide));
    assert_eq!(early, Err(RefusedError::busy()));
    assert_eq!(rig.submitted(), before);
    let _: Vec<Event> = rig.settle()?;
    // (op, into, refusal or size read): op 0, the trimmed op 1, the
    // beginning, op 4 of two blocks into a byte less than two blocks and
    // into two, the last, beyond it, the highest number.
    let cases = [
        (0, wide, Err(RefusedError::range())),
        (1, wide, Err(RefusedError::range())),
        (2, wide, Ok(100)),
        (4, (into, 0, 2 * TestRig::BLOCK - 1), Err(RefusedError::too_large())),
        (4, wide, Ok(2 * TestRig::BLOCK)),
        (5, wide, Ok(100)),
        (6, wide, Err(RefusedError::range())),
        (u64::MAX, wide, Err(RefusedError::range())),
    ];
    for (op, range, expected) in cases {
        let sent = rig.submitted();
        let asked = rig.call(|logs, io, x| logs.read(io, x, log, op, range));
        match expected {
            Err(refusal) => {
                assert_eq!(asked, Err(refusal), "op {op}");
                assert_eq!(rig.submitted(), sent, "op {op}");
                assert_eq!(rig.logs().usage().reads(), 0, "op {op}");
                assert_eq!(rig.x().holds(into), Some(1), "op {op}: no hold kept");
            }
            Ok(size) => {
                assert_eq!(asked, Ok(()), "op {op}");
                rig.drive()?;
                let read = Event::Read {
                    log,
                    op,
                    result: Ok(size),
                };
                assert_eq!(rig.drain(), [read], "op {op}");
            }
        }
    }
    let _: bool = must(rig.x_mut().release(into), "release")?;
    Ok(())
}

// From `units/misread.rs`:
// Reads the disk takes from the wrong place and reports done (W11):
// bytes that were written and that verify by themselves, but are not
// what lies where the set asked. An entry is known by its op, its
// parent and its log's identity, and a block of the table by its place,
// so neither is taken for another.
/// A pool on a disk whose sector is the pool's block, so that a read
/// taken from elsewhere often brings exactly another entry; its log
/// holds ops 1 to 6, each in a block of its own.
fn six_entries(seed: u64) -> TestResult<(TestRig, ultragraphdb_transactions_wal::Log)> {
    let mut rig = TestRig::on_disk(TestRig::sizes(), seed, TestRig::BLOCK)?;
    must(rig.call(|logs, io, x| logs.create(io, x, "/pool")), "create")?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    let log = rig.add(7)?;
    fill(&mut rig, log, 6)?;
    Ok((rig, log))
}

// W11: no entry is returned that is not the one asked for.
#[test]
fn a_read_taken_from_elsewhere_is_never_another_entry() -> TestResult {
    let mut others = 0;
    for seed in 1..=40 {
        let (mut rig, log) = six_entries(seed)?;
        let (extent, _) = rig.entry(100, 0)?;
        let into = (extent, 0, TestRig::BLOCK);
        for op in 1..=6u64 {
            let next = rig.submitted();
            rig.io_mut()
                .inner_mut()
                .place_disk_fault(next + 1, PlacedFault::MisdirectedRead);
            let noted = rig.io().inner().misdirected_read_count();
            assert_eq!(
                rig.call(|logs, io, x| logs.read(io, x, log, op, into)),
                Ok(())
            );
            let corrupt = Event::Read {
                log,
                op,
                result: Err(WalError::corrupt(op)),
            };
            assert_eq!(rig.settle()?, vec![corrupt], "seed {seed}, op {op}");
            // Where it was taken from: a block of the log's chunk holds
            // another of its entries, whole and verifying.
            let (from, _) = rig.io().inner().misdirected_read(noted).unwrap_or((0, 0));
            let block = from / u64::from(TestRig::BLOCK);
            let chunk = part_at(&rig.config(), block) == Some(Part::Chunk(0));
            others += u32::from(chunk && from % u64::from(TestRig::BLOCK) == 0);
            // The entry itself is unharmed: read again, it is there.
            assert_eq!(
                rig.call(|logs, io, x| logs.read(io, x, log, op, into)),
                Ok(())
            );
            let read = rig.settle()?;
            assert!(
                matches!(
                    read[..],
                    [Event::Read {
                        result: Ok(100),
                        ..
                    }]
                ),
                "seed {seed}, op {op}: {read:?}"
            );
            assert_eq!(rig.io_mut().buf(extent.buf())[64], u8::try_from(op).unwrap_or(0));
        }
        let _: bool = must(rig.x_mut().release(extent), "release")?;
    }
    assert!(others > 20, "another entry was brought {others} times");
    Ok(())
}
