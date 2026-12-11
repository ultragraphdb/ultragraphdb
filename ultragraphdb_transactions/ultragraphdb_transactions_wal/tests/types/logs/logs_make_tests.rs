// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The tests of creating a pool (`src/types/logs/logs_make.rs`, contract C4).

use crate::utils_test::must::must;
use crate::utils_test::plan::class;
use crate::utils_test::probe::{fill, try_append, written};
use crate::utils_test::review::close;
use crate::utils_test::wide::Wide;
use longshore_common::io::{Completion, Completions, Io, Token};
use longshore_common::io::extents::Extent;
use longshore_common::sim::PlacedFault;
use longshore_file::{FileError, Span};
use longshore_file::check::Kind;
use ultragraphdb_tool_bdd::{Context, TestError, TestResult};
use ultragraphdb_transactions_wal::{Event, Extents, Format, Limits, Log, LogClass, Logs, Plain, Policy, RefusedError, TestRig, WalConfig, WalError, WalSizes};

// From `units/create.rs`:
// Creating a pool (contract C4).
#[test]
fn a_pool_is_created_and_closed() -> TestResult {
    let mut rig = TestRig::new(TestRig::sizes())?;
    assert_eq!(rig.call(|logs, io, x| logs.create(io, x, "/pool")), Ok(()));
    assert_eq!(
        rig.call(|logs, io, x| logs.create(io, x, "/other")),
        Err(RefusedError::not_open()),
        "a set makes one pool at a time"
    );
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    assert_eq!(rig.call(|logs, io, x| logs.close(io, x)), Ok(()));
    assert_eq!(rig.settle()?, vec![Event::Closed]);
    assert_eq!(
        rig.call(|logs, io, x| logs.close(io, x)),
        Err(RefusedError::not_open())
    );
    Ok(())
}

#[test]
fn a_pool_is_not_created_over_a_file() -> TestResult {
    let mut rig = TestRig::new(TestRig::sizes())?;
    assert_eq!(rig.call(|logs, io, x| logs.create(io, x, "/pool")), Ok(()));
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    assert_eq!(rig.call(|logs, io, x| logs.close(io, x)), Ok(()));
    assert_eq!(rig.settle()?, vec![Event::Closed]);
    assert_eq!(rig.call(|logs, io, x| logs.create(io, x, "/pool")), Ok(()));
    let failed = Event::Failed(WalError::file(FileError::Exists));
    assert_eq!(rig.settle()?, vec![failed]);
    // The set is empty again, and makes a pool elsewhere.
    assert_eq!(rig.call(|logs, io, x| logs.create(io, x, "/pool-2")), Ok(()));
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    Ok(())
}

#[test]
fn the_table_and_the_records_are_synced_before_the_header_is_written() -> TestResult {
    let mut rig = TestRig::new(TestRig::sizes())?;
    assert_eq!(rig.call(|logs, io, x| logs.create(io, x, "/pool")), Ok(()));
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    let bytes = rig.config().pool_bytes();
    let ops: Vec<_> = rig.io().since(0).map(|s| s.describe()).collect();
    let pool = ops
        .iter()
        .find_map(|&(kind, slot, _)| (kind == Kind::Open).then_some(slot))
        .context("the pool's open")?;
    let of_pool: Vec<_> = ops.iter().filter(|o| o.1 == pool).collect();
    let kinds: Vec<Kind> = of_pool.iter().map(|o| o.0).collect();
    let first_sync = kinds
        .iter()
        .position(|&k| k == Kind::Sync)
        .context("a sync of the fill")?;
    // Before the first sync: the open, the reserve, writes that cover the
    // whole file once, and then the set's own blocks but the header.
    let block = u64::from(TestRig::BLOCK);
    let mut covered = 0u64;
    let mut own = Vec::new();
    for (kind, _, off) in of_pool[..first_sync].iter().copied() {
        match kind {
            Kind::Open | Kind::Reserve => {}
            Kind::Write if covered < bytes => {
                assert_eq!(*off, Some(covered), "the fill is in order, without gaps");
                covered = (covered + u64::from(TestRig::EXTENT)).min(bytes);
            }
            Kind::Write => own.push(off.map(|o| o / block)),
            Kind::Close
            | Kind::Read
            | Kind::WriteSpans
            | Kind::Sync
            | Kind::Punch
            | Kind::Status
            | Kind::Rename
            | Kind::Unlink
            | Kind::Mkdir
            | Kind::Other => return Err(TestError::new(format!("{kind:?} before the fill was synced"))),
        }
    }
    assert_eq!(covered, bytes, "the whole pool is written through");
    // One table block and two logs: copy 0 of each before the chunks, in
    // blocks 1 to 3; copy 1 after the 64 blocks of chunks, in blocks 69 to
    // 71. Both copies of the table, then both of each record.
    let expected = [1, 69, 2, 70, 3, 71].map(Some);
    assert_eq!(own, expected, "the table and the records, not the header");
    // After it: the header's two copies, on either side of the chunks,
    // then a second sync.
    let after: Vec<_> = of_pool[first_sync + 1..]
        .iter()
        .map(|o| (o.0, o.2))
        .collect();
    let headers = vec![
        (Kind::Write, Some(0)),
        (Kind::Write, Some(68 * block)),
        (Kind::Sync, None),
    ];
    assert_eq!(after, headers);
    Ok(())
}

#[test]
fn power_lost_while_creating_leaves_an_empty_set() -> TestResult {
    let mut rig = TestRig::new(TestRig::sizes())?;
    assert_eq!(rig.call(|logs, io, x| logs.create(io, x, "/pool")), Ok(()));
    rig.turn()?;
    rig.io_mut().inner_mut().power_loss();
    rig.io_mut().lost();
    rig.call(|logs, _, x| logs.lost(x));
    assert_eq!(rig.settle()?, vec![]);
    assert_eq!(
        rig.call(|logs, io, x| logs.close(io, x)),
        Err(RefusedError::not_open())
    );
    // Nothing of the lost creation is held: the next one has every slot.
    assert_eq!(rig.call(|logs, io, x| logs.create(io, x, "/pool-2")), Ok(()));
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    Ok(())
}

// C4: a pool is made whole or not at all; a disk with no room for it
// refuses the reservation, and what is left is no pool.
#[test]
fn a_pool_the_disk_has_no_room_for_is_not_created() -> TestResult {
    // The simulated disk holds files of up to 1 MiB; this pool is 2 MiB.
    let class = LogClass::new(2, 2 * TestRig::BLOCK, 6 * u64::from(TestRig::BLOCK)).with_chunks(4);
    let large = WalSizes::new(8 * u64::from(TestRig::BLOCK), 64).with_class(class);
    let mut rig = TestRig::new(large)?;
    assert!(rig.config().pool_bytes() > 1 << 20);
    must(rig.call(|logs, io, x| logs.create(io, x, "/pool")), "create")?;
    let events = rig.settle()?;
    let no_room = Event::Failed(WalError::file(FileError::NoSpace));
    assert_eq!(events, vec![no_room]);
    // Whatever the attempt left of the file, it has no header.
    let opened = rig.open(Policy::Report)?;
    assert_eq!(opened, vec![Event::Failed(WalError::not_a_pool())]);
    Ok(())
}

/// What opening a pool just created and closed reports, its writes all
/// whole or, with `short`, the `short`-th file operation cut short.
fn created_then_opened(short: Option<u64>) -> TestResult<Vec<Event>> {
    let mut rig = TestRig::new(TestRig::sizes())?;
    if let Some(at) = short {
        rig.io_mut()
            .inner_mut()
            .place_disk_fault(at, PlacedFault::ShortWrite);
    }
    must(rig.call(|logs, io, x| logs.create(io, x, "/pool")), "create")?;
    assert_eq!(rig.settle()?, vec![Event::Ready], "op {short:?} cut short");
    if short.is_some() {
        let cut = rig.io_mut().inner_mut().disk_fault_counters().short_write();
        assert_eq!(cut, 1, "op {short:?} is no write");
    }
    must(rig.call(|logs, io, x| logs.close(io, x)), "close")?;
    assert_eq!(rig.settle()?, vec![Event::Closed]);
    Ok(rig.open(Policy::Report)?)
}

// C4: a write of creating that the disk cuts short, of the zeros, a table
// block, a record or a header, is finished by the file layer before it is
// reported: the pool reported ready opens as one created without a fault.
#[test]
fn a_write_of_creating_cut_short_is_finished_whole() -> TestResult {
    let mut clean = TestRig::new(TestRig::sizes())?;
    must(
        clean.call(|logs, io, x| logs.create(io, x, "/pool")),
        "create",
    )?;
    assert_eq!(clean.settle()?, vec![Event::Ready]);
    let writes: Vec<u64> = clean
        .io()
        .since(0)
        .enumerate()
        .filter(|(_, s)| s.describe().0 == Kind::Write)
        .map(|(i, _)| i as u64 + 1)
        .collect();
    // The zeros' writes, two copies of a table block, two of each of two
    // records, and two of the header.
    assert!(writes.len() > 8, "{writes:?}");
    let whole = created_then_opened(None)?;
    for at in writes {
        assert_eq!(created_then_opened(Some(at))?, whole, "op {at} cut short");
    }
    Ok(())
}

// From `units/limits.rs`:
// The bounds a call meets at run time (contract C9, C12, *Bounds*), each
// just inside, exactly at and just outside: the ops a read takes and the
// memory it reads into, a record's area, a log's entries quota, the entry
// writes in flight, the classes and identities `add` takes, and the
// length of a path. A refusal is typed, submits nothing and keeps no
// hold (C12, W7).
// The file set keeps a path of `(small buffer − 256) / 2 − 1` bytes
// (`docs/file.md`): 383 with small buffers of 1,024. One byte more is
// `BadPath`; 383 is taken, by `create` and by `open`. The path names
// `/pool` with its leading slashes repeated, which the disk takes as
// one, so that it is the set's length alone that is tried.
#[test]
fn a_path_of_the_longest_length_is_taken() -> TestResult {
    let mut rig = TestRig::new(TestRig::sizes())?;
    let longest = format!("{}pool", "/".repeat(379));
    let over = format!("/{longest}");
    assert_eq!((longest.len(), over.len()), (383, 384));
    let bad = rig.call(|logs, io, x| logs.create(io, x, &over));
    assert_eq!(bad, Err(RefusedError::bad_path()));
    assert_eq!(rig.submitted(), 0);
    assert_eq!(rig.call(|logs, io, x| logs.create(io, x, &longest)), Ok(()));
    assert_eq!(rig.settle()?, [Event::Ready]);
    must(rig.call(|logs, io, x| logs.close(io, x)), "close")?;
    assert_eq!(rig.settle()?, [Event::Closed]);
    let refused = rig.call(|logs, io, x| logs.open(io, x, &over, Policy::Report));
    assert_eq!(refused, Err(RefusedError::bad_path()));
    let taken = rig.call(|logs, io, x| logs.open(io, x, &longest, Policy::Report));
    assert_eq!(taken, Ok(()));
    assert_eq!(rig.settle()?, [Event::Ready]);
    // The pool it made is the one `/pool` names.
    must(rig.call(|logs, io, x| logs.close(io, x)), "close")?;
    assert_eq!(rig.settle()?, [Event::Closed]);
    assert_eq!(rig.open(Policy::Report)?, [Event::Ready]);
    Ok(())
}

// From `units/room.rs`:
// The backend short of room (the outcome table's row "`Full` … tries
// again"): an operation the set has taken and the backend has no room
// for now is kept, tried again from the next `poll`, and completes. No
// call of its user's is needed, and none is refused for it.
// The same of a pool's creation and of an opening, whose every step is
// the set's own: with room for one operation at a time, and none at all
// every other turn, both come through.
#[test]
fn a_pool_is_made_and_opened_with_room_for_one_operation_a_turn() -> TestResult {
    let mut rig = TestRig::new(TestRig::sizes())?;
    must(rig.call(|logs, io, x| logs.create(io, x, "/pool")), "create")?;
    let squeeze = |set: &mut TestRig| {
        let mut events = Vec::new();
        for turn in 0..10_000u32 {
            set.io_mut().set_room(Some(turn % 2));
            set.turn();
            events.append(&mut set.drain());
            let done = [Event::Ready, Event::Closed];
            if events.last().is_some_and(|e| done.contains(e)) {
                break;
            }
        }
        set.io_mut().set_room(None);
        events
    };
    assert_eq!(squeeze(&mut rig), vec![Event::Ready]);
    assert!(rig.io_mut().refused() > 0);
    let log = rig.add(7)?;
    let _: u64 = rig.append(log, 100, 1)?;
    let _: Vec<Event> = rig.settle()?;
    must(rig.call(|logs, io, x| logs.close(io, x)), "close")?;
    assert_eq!(squeeze(&mut rig), vec![Event::Closed]);
    let refused = rig.io_mut().refused();
    must(
        rig.call(|logs, io, x| logs.open(io, x, "/pool", Policy::Report)),
        "open",
    )?;
    let events = squeeze(&mut rig);
    assert!(rig.io_mut().refused() > refused);
    let (again, report) = TestRig::opened(&events, 0)?;
    assert_eq!((report.prefix(), report.held()), (1, false));
    assert_eq!(events.last(), Some(&Event::Ready));
    assert_eq!(rig.logs().flushed(again), Ok(1));
    Ok(())
}

// From `units/surface.rs`:
// What the set's calls refuse at once (contract C12): each refusal
// typed, with nothing submitted and nothing held, and the call taken
// once what was wrong is put right.
#[test]
fn a_path_is_neither_empty_nor_longer_than_the_set_keeps() -> TestResult {
    let mut rig = TestRig::new(TestRig::sizes())?;
    let bad = Err(RefusedError::bad_path());
    assert_eq!(rig.call(|logs, io, x| logs.create(io, x, "")), bad);
    let opening = rig.call(|logs, io, x| logs.open(io, x, "", Policy::Report));
    assert_eq!(opening, bad);
    // A small buffer of 1,024 bytes keeps a path of 383.
    let long = "/".repeat(384);
    assert_eq!(rig.call(|logs, io, x| logs.create(io, x, &long)), bad);
    let too_long = rig.call(|logs, io, x| logs.open(io, x, &long, Policy::Report));
    assert_eq!(too_long, bad);
    // A path ends where its first NUL is: one within it names another.
    assert_eq!(rig.call(|logs, io, x| logs.create(io, x, "/po\0ol")), bad);
    assert_eq!(rig.submitted(), 0, "nothing was submitted");
    // The set is as it was: it takes a pool.
    must(rig.call(|logs, io, x| logs.create(io, x, "/pool")), "create")?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    Ok(())
}
