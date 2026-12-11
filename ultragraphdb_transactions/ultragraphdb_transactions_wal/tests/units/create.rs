// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Creating a pool (contract C4).

use super::formats::Wide;
use super::rig::{BLOCK, Rig, limits, sizes};
use longshore_common::io::{Completions, Io};
use longshore_common::sim::PlacedFault;
use longshore_file::FileError;
use longshore_file::check::{Kind, must};
use ultragraphdb_transactions_wal::{
    Event, Extents, Format, Limits, LogClass, Logs, Plain, Policy, RefusedError, WalConfig,
    WalError, WalSizes,
};

#[test]
fn a_pool_is_created_and_closed() {
    let mut rig = Rig::new(sizes());
    assert_eq!(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), Ok(()));
    assert_eq!(
        rig.logs.create(&mut rig.io, &mut rig.x, "/other"),
        Err(RefusedError::not_open()),
        "a set makes one pool at a time"
    );
    assert_eq!(rig.settle(), vec![Event::Ready]);
    assert_eq!(rig.logs.close(&mut rig.io, &mut rig.x), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Closed]);
    assert_eq!(
        rig.logs.close(&mut rig.io, &mut rig.x),
        Err(RefusedError::not_open())
    );
}

#[test]
fn a_pool_is_not_created_over_a_file() {
    let mut rig = Rig::new(sizes());
    assert_eq!(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Ready]);
    assert_eq!(rig.logs.close(&mut rig.io, &mut rig.x), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Closed]);
    assert_eq!(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), Ok(()));
    let failed = Event::Failed(WalError::file(FileError::Exists));
    assert_eq!(rig.settle(), vec![failed]);
    // The set is empty again, and makes a pool elsewhere.
    assert_eq!(rig.logs.create(&mut rig.io, &mut rig.x, "/pool-2"), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Ready]);
}

#[test]
fn the_table_and_the_records_are_synced_before_the_header_is_written() {
    let mut rig = Rig::new(sizes());
    assert_eq!(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Ready]);
    let bytes = rig.config.pool_bytes();
    let ops: Vec<_> = rig.io.since(0).map(|s| s.describe()).collect();
    let pool = ops
        .iter()
        .find_map(|&(kind, slot, _)| (kind == Kind::Open).then_some(slot))
        .expect("the pool's open");
    let of_pool: Vec<_> = ops.iter().filter(|o| o.1 == pool).collect();
    let kinds: Vec<Kind> = of_pool.iter().map(|o| o.0).collect();
    let first_sync = kinds
        .iter()
        .position(|&k| k == Kind::Sync)
        .expect("a sync of the fill");
    // Before the first sync: the open, the reserve, writes that cover the
    // whole file once, and then the set's own blocks but the header.
    let block = u64::from(BLOCK);
    let mut covered = 0u64;
    let mut own = Vec::new();
    for (kind, _, off) in of_pool[..first_sync].iter().copied() {
        match kind {
            Kind::Open | Kind::Reserve => {}
            Kind::Write if covered < bytes => {
                assert_eq!(*off, Some(covered), "the fill is in order, without gaps");
                covered = (covered + u64::from(super::rig::EXTENT)).min(bytes);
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
            | Kind::Other => panic!("{kind:?} before the fill was synced"),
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
}

#[test]
fn power_lost_while_creating_leaves_an_empty_set() {
    let mut rig = Rig::new(sizes());
    assert_eq!(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), Ok(()));
    rig.turn();
    rig.io.inner_mut().power_loss();
    rig.io.lost();
    rig.logs.lost(&mut rig.x);
    assert_eq!(rig.settle(), vec![]);
    assert_eq!(
        rig.logs.close(&mut rig.io, &mut rig.x),
        Err(RefusedError::not_open())
    );
    // Nothing of the lost creation is held: the next one has every slot.
    assert_eq!(rig.logs.create(&mut rig.io, &mut rig.x, "/pool-2"), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Ready]);
}

// C4: a pool is made whole or not at all; a disk with no room for it
// refuses the reservation, and what is left is no pool.
#[test]
fn a_pool_the_disk_has_no_room_for_is_not_created() {
    // The simulated disk holds files of up to 1 MiB; this pool is 2 MiB.
    let class = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK)).with_chunks(4);
    let large = WalSizes::new(8 * u64::from(BLOCK), 64).with_class(class);
    let mut rig = Rig::new(large);
    assert!(rig.config.pool_bytes() > 1 << 20);
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    let events = rig.settle();
    let no_room = Event::Failed(WalError::file(FileError::NoSpace));
    assert_eq!(events, vec![no_room]);
    // Whatever the attempt left of the file, it has no header.
    let opened = rig.open(Policy::Report);
    assert_eq!(opened, vec![Event::Failed(WalError::not_a_pool())]);
}

/// What opening a pool just created and closed reports, its writes all
/// whole or, with `short`, the `short`-th file operation cut short.
fn created_then_opened(short: Option<u64>) -> Vec<Event> {
    let mut rig = Rig::new(sizes());
    if let Some(at) = short {
        rig.io
            .inner_mut()
            .place_disk_fault(at, PlacedFault::ShortWrite);
    }
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready], "op {short:?} cut short");
    if short.is_some() {
        let cut = rig.io.inner_mut().disk_fault_counters().short_write();
        assert_eq!(cut, 1, "op {short:?} is no write");
    }
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    assert_eq!(rig.settle(), vec![Event::Closed]);
    rig.open(Policy::Report)
}

// C4: a write of creating that the disk cuts short, of the zeros, a table
// block, a record or a header, is finished by the file layer before it is
// reported: the pool reported ready opens as one created without a fault.
#[test]
fn a_write_of_creating_cut_short_is_finished_whole() {
    let mut clean = Rig::new(sizes());
    must(
        clean.logs.create(&mut clean.io, &mut clean.x, "/pool"),
        "create",
    );
    assert_eq!(clean.settle(), vec![Event::Ready]);
    let writes: Vec<u64> = clean
        .io
        .since(0)
        .enumerate()
        .filter(|(_, s)| s.describe().0 == Kind::Write)
        .map(|(i, _)| i as u64 + 1)
        .collect();
    // The zeros' writes, two copies of a table block, two of each of two
    // records, and two of the header.
    assert!(writes.len() > 8, "{writes:?}");
    let whole = created_then_opened(None);
    for at in writes {
        assert_eq!(created_then_opened(Some(at)), whole, "op {at} cut short");
    }
}

/// A pool of the rig's sizes, made and closed; and the backend's limits.
fn made() -> (Rig, Limits) {
    let mut rig = Rig::new(sizes());
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    assert_eq!(rig.settle(), vec![Event::Closed]);
    let (planned, _) = must(WalConfig::plan(limits(), sizes()), "the plan");
    (rig, planned)
}

/// What a set of the format `F` and of `other` sizes reports when it
/// opens the pool of `rig`, on the same backend, the rig's own set idle;
/// closed again if it opened.
fn opened_as<F: Format>(rig: &mut Rig, planned: Limits, other: WalSizes) -> Vec<Event> {
    let (again, config) = must(WalConfig::plan(limits(), other), "the plan");
    let shape = |l: &Limits| (l.aligned_buffers(), l.ops_max(), l.files_max());
    assert_eq!(shape(&again), shape(&planned), "the same backend takes it");
    let mut x = Extents::new(again.aligned(0), again.aligned_buffers());
    let mut set = must(Logs::<F>::new(config, &again, &mut x), "the set");
    must(
        set.open(&mut rig.io, &mut x, "/pool", Policy::Report),
        "open",
    );
    let mut events = Vec::new();
    let mut out = Completions::new(64);
    for _ in 0..10_000 {
        let wait = rig.io.outstanding() > 0;
        must(rig.io.tick(wait, &mut out), "tick");
        while let Some(c) = out.pop() {
            let _: bool = set.on_completion(&mut rig.io, &mut x, c);
        }
        set.poll(&mut rig.io, &mut x);
        while let Some(e) = set.next_event() {
            if e == Event::Ready {
                must(set.close(&mut rig.io, &mut x), "close");
            }
            events.push(e);
        }
        let done = [Event::Closed, Event::Failed(WalError::mismatch())];
        let ended = events.last().is_some_and(|e| done.contains(e));
        if ended && rig.io.outstanding() == 0 {
            break;
        }
    }
    events
}

// C7, C11: a pool whose header does not match the plan or the format of
// the set that opens it fails to open with `Mismatch`, and is left as it
// was: its own set opens it.
#[test]
fn a_pool_of_another_plan_or_format_is_a_mismatch() {
    let (mut rig, planned) = made();
    let mismatch = vec![Event::Failed(WalError::mismatch())];
    // Another window, another quota of entries: the header names both.
    let class = LogClass::new(2, 2 * BLOCK, 8 * u64::from(BLOCK)).with_chunks(4);
    let window = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(class);
    assert_eq!(opened_as::<Plain>(&mut rig, planned, window), mismatch);
    let fewer = sizes().classes()[0].with_entries(1023);
    let entries = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(fewer);
    assert_eq!(opened_as::<Plain>(&mut rig, planned, entries), mismatch);
    // Another format, with the same sizes.
    assert_eq!(opened_as::<Wide>(&mut rig, planned, sizes()), mismatch);
    // The same plan and format: opened, and closed.
    let same = opened_as::<Plain>(&mut rig, planned, sizes());
    assert_eq!(same, [Event::Ready, Event::Closed]);
    assert_eq!(rig.open(Policy::Report), [Event::Ready]);
}
