// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The bounds a call meets at run time (contract C9, C12, *Bounds*), each
//! just inside, exactly at and just outside: the ops a read takes and the
//! memory it reads into, a record's area, a log's entries quota, the entry
//! writes in flight, the classes and identities `add` takes, and the
//! length of a path. A refusal is typed, submits nothing and keeps no
//! hold (C12, W7).

use super::probe::fill;
use super::rig::{BLOCK, Rig, opened, sizes};
use longshore_common::io::Io;
use longshore_file::check::must;
use ultragraphdb_transactions_wal::{
    Event, Format, LogClass, Plain, Policy, RefusedError, WalSizes,
};

// C9: a read takes an op from the log's beginning to its last, landed,
// into memory of at least the blocks the entry fills.
#[test]
fn a_read_takes_the_ops_from_the_beginning_to_the_last() {
    let (mut rig, log) = Rig::with_log();
    fill(&mut rig, log, 3);
    assert_eq!(rig.append(log, 2 * BLOCK, 4), 4);
    let _: Vec<Event> = rig.settle();
    assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, log, 1), Ok(()));
    assert_eq!(rig.settle(), [Event::Trimmed { log }]);
    let (into, _) = rig.entry(100, 0);
    let wide = (into, 0, 2 * BLOCK);
    // Op 5 appended, its write not yet complete: `Busy`.
    assert_eq!(rig.append(log, 100, 5), 5);
    let before = rig.submitted();
    let early = rig.logs.read(&mut rig.io, &mut rig.x, log, 5, wide);
    assert_eq!(early, Err(RefusedError::busy()));
    assert_eq!(rig.submitted(), before);
    let _: Vec<Event> = rig.settle();
    // (op, into, refusal or size read): op 0, the trimmed op 1, the
    // beginning, op 4 of two blocks into a byte less than two blocks and
    // into two, the last, beyond it, the highest number.
    let cases = [
        (0, wide, Err(RefusedError::range())),
        (1, wide, Err(RefusedError::range())),
        (2, wide, Ok(100)),
        (4, (into, 0, 2 * BLOCK - 1), Err(RefusedError::too_large())),
        (4, wide, Ok(2 * BLOCK)),
        (5, wide, Ok(100)),
        (6, wide, Err(RefusedError::range())),
        (u64::MAX, wide, Err(RefusedError::range())),
    ];
    for (op, range, expected) in cases {
        let sent = rig.submitted();
        let asked = rig.logs.read(&mut rig.io, &mut rig.x, log, op, range);
        match expected {
            Err(refusal) => {
                assert_eq!(asked, Err(refusal), "op {op}");
                assert_eq!(rig.submitted(), sent, "op {op}");
                assert_eq!(rig.logs.usage().reads(), 0, "op {op}");
                assert_eq!(rig.x.holds(into), Some(1), "op {op}: no hold kept");
            }
            Ok(size) => {
                assert_eq!(asked, Ok(()), "op {op}");
                rig.drive();
                let read = Event::Read {
                    log,
                    op,
                    result: Ok(size),
                };
                assert_eq!(rig.drain(), [read], "op {op}");
            }
        }
    }
    let _: bool = must(rig.x.release(into), "release");
}

// C8, *Bounds*: a record's area is from empty to a block less 48 bytes,
// 4,048 with blocks of 4,096; each is durable whole and read back as set.
#[test]
fn a_record_takes_an_area_from_empty_to_what_a_block_leaves() {
    let (mut rig, log) = Rig::with_log();
    for len in [3usize, 0, 1, 4047, 4048, 0] {
        let area: Vec<u8> = (0..len)
            .map(|i| u8::try_from(i % 7).unwrap_or(0) + 1)
            .collect();
        let set = rig.logs.set_record(&mut rig.io, &mut rig.x, log, &area);
        assert_eq!(set, Ok(()), "{len}");
        assert_eq!(rig.settle(), [Event::RecordSet { log }], "{len}");
        assert_eq!(rig.logs.record(log), Ok(&area[..]), "{len}");
    }
    for len in [4049, 4096, 1 << 20] {
        let before = rig.submitted();
        let area = vec![9u8; len];
        let refused = rig.logs.set_record(&mut rig.io, &mut rig.x, log, &area);
        assert_eq!(refused, Err(RefusedError::too_large()), "{len}");
        assert_eq!(rig.submitted(), before, "{len}");
        assert_eq!(rig.logs.record(log), Ok(&b""[..]), "{len}");
    }
    let events = rig.reopen(Policy::Report);
    let (again, _) = opened(&events, log.slot());
    assert_eq!(rig.logs.record(again), Ok(&b""[..]), "the last set, empty");
}

/// A set whose logs hold at most `entries` entries each, in quotas of
/// four chunks of eight blocks; a log of it.
fn with_entries(entries: u32) -> (Rig, ultragraphdb_transactions_wal::Log) {
    let class = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK))
        .with_chunks(4)
        .with_entries(entries);
    let mut rig = Rig::new(WalSizes::new(8 * u64::from(BLOCK), 8).with_class(class));
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), [Event::Ready]);
    let log = rig.add(7);
    (rig, log)
}

// *Bounds*: a log whose beginning to end holds its entries quota refuses
// an append with `Full` until a trim, though its chunk has room.
#[test]
fn a_log_at_its_entries_quota_is_full_until_it_trims() {
    for entries in [1u8, 4] {
        let (mut rig, log) = with_entries(u32::from(entries));
        fill(&mut rig, log, entries);
        let (extent, spans) = rig.entry(100, 9);
        let before = rig.submitted();
        let full = rig.logs.append(&mut rig.io, &mut rig.x, log, &spans);
        assert_eq!(full, Err(RefusedError::full()), "{entries}");
        assert_eq!(rig.submitted(), before, "{entries}");
        assert_eq!(rig.logs.usage().chunks_free(), 7, "one chunk, with room");
        assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, log, 1), Ok(()));
        assert_eq!(rig.settle(), [Event::Trimmed { log }]);
        let next = u64::from(entries) + 1;
        let taken = rig.logs.append(&mut rig.io, &mut rig.x, log, &spans);
        assert_eq!(taken, Ok(next), "{entries}");
        let _: bool = must(rig.x.release(extent), "release");
        // At the quota again.
        let _: Vec<Event> = rig.settle();
        let (more, again) = rig.entry(100, 10);
        let refused = rig.logs.append(&mut rig.io, &mut rig.x, log, &again);
        assert_eq!(refused, Err(RefusedError::full()), "{entries}");
        let _: bool = must(rig.x.release(more), "release");
    }
}

// *Bounds*: entry writes in flight, over every log, up to `with_writes`;
// one more is `Busy`, and taken once one has completed.
#[test]
fn entry_writes_in_flight_are_at_most_those_planned() {
    let mut rig = Rig::new(sizes().with_writes(2));
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), [Event::Ready]);
    let (a, b) = (rig.add(7), rig.add(8));
    assert_eq!(rig.append(a, 100, 1), 1);
    assert_eq!(rig.append(b, 100, 1), 1);
    assert_eq!(rig.logs.usage().writes(), 2);
    for log in [a, b] {
        let (extent, spans) = rig.entry(100, 2);
        let before = rig.submitted();
        let busy = rig.logs.append(&mut rig.io, &mut rig.x, log, &spans);
        assert_eq!(busy, Err(RefusedError::busy()));
        assert_eq!(rig.submitted(), before);
        assert_eq!(rig.x.holds(extent), Some(1), "no hold kept");
        let _: bool = must(rig.x.release(extent), "release");
    }
    assert_eq!(rig.logs.last(a), Ok(1));
    rig.land_together();
    assert_eq!(rig.logs.usage().writes(), 0);
    assert_eq!(rig.append(a, 100, 2), 2);
    assert_eq!(rig.append(b, 100, 2), 2);
    let _: Vec<Event> = rig.settle();
    assert_eq!((rig.logs.flushed(a), rig.logs.flushed(b)), (Ok(2), Ok(2)));
}

// C10, C12: `add` takes a class there is, and any identity no log of the
// set has: 0 and the highest too, each sealed into its entries.
#[test]
fn add_takes_the_classes_there_are_and_any_identity() {
    let (mut rig, first) = Rig::with_log();
    for class in [1, u32::MAX] {
        let refused = rig.logs.add(&mut rig.io, &mut rig.x, class, 9);
        assert_eq!(refused, Err(RefusedError::range()), "class {class}");
    }
    must(rig.logs.remove(&mut rig.io, &mut rig.x, first), "remove");
    assert_eq!(rig.settle(), [Event::Removed { log: first }]);
    let (zero, top) = (rig.add(0), rig.add(u64::MAX));
    let before = rig.submitted();
    for identity in [0, u64::MAX] {
        let refused = rig.logs.add(&mut rig.io, &mut rig.x, 0, identity);
        assert_eq!(refused, Err(RefusedError::range()), "{identity} twice");
    }
    assert_eq!(rig.submitted(), before);
    for log in [zero, top] {
        assert_eq!(rig.append(log, 100, 1), 1);
    }
    let _: Vec<Event> = rig.settle();
    let events = rig.reopen(Policy::Report);
    for (log, identity) in [(zero, 0), (top, u64::MAX)] {
        let (again, report) = opened(&events, log.slot());
        assert_eq!((report.prefix(), report.held()), (1, false), "{identity}");
        let (into, _) = rig.entry(100, 0);
        must(
            rig.logs
                .read(&mut rig.io, &mut rig.x, again, 1, (into, 0, BLOCK)),
            "read",
        );
        let _: Vec<Event> = rig.settle();
        let header = &rig.io.buf(into.buf())[..Plain::HEADER];
        assert_eq!(Plain::log(header), identity);
        let _: bool = must(rig.x.release(into), "release");
    }
}

// The file set keeps a path of `(small buffer − 256) / 2 − 1` bytes
// (`docs/file.md`): 383 with small buffers of 1,024. One byte more is
// `BadPath`; 383 is taken, by `create` and by `open`. The path names
// `/pool` with its leading slashes repeated, which the disk takes as
// one, so that it is the set's length alone that is tried.
#[test]
fn a_path_of_the_longest_length_is_taken() {
    let mut rig = Rig::new(sizes());
    let longest = format!("{}pool", "/".repeat(379));
    let over = format!("/{longest}");
    assert_eq!((longest.len(), over.len()), (383, 384));
    let bad = rig.logs.create(&mut rig.io, &mut rig.x, &over);
    assert_eq!(bad, Err(RefusedError::bad_path()));
    assert_eq!(rig.submitted(), 0);
    assert_eq!(rig.logs.create(&mut rig.io, &mut rig.x, &longest), Ok(()));
    assert_eq!(rig.settle(), [Event::Ready]);
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    assert_eq!(rig.settle(), [Event::Closed]);
    let refused = rig
        .logs
        .open(&mut rig.io, &mut rig.x, &over, Policy::Report);
    assert_eq!(refused, Err(RefusedError::bad_path()));
    let taken = rig
        .logs
        .open(&mut rig.io, &mut rig.x, &longest, Policy::Report);
    assert_eq!(taken, Ok(()));
    assert_eq!(rig.settle(), [Event::Ready]);
    // The pool it made is the one `/pool` names.
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    assert_eq!(rig.settle(), [Event::Closed]);
    assert_eq!(rig.open(Policy::Report), [Event::Ready]);
}
