// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The review's findings on opening: reads that fail once, the pass that
//! writes again what it read, syncs that fail, an unreadable block next
//! to an intact entry, nothing read beyond the target, and the set's own
//! events not taken.

use super::super::rig::{BLOCK, Rig, opened};

use super::{close, unconfirmed, unconfirmed_of};
use longshore_common::sim::{DiskFaults, PlacedFault};
use longshore_file::FileError;
use longshore_file::check::{Kind, must};
use ultragraphdb_transactions_wal::WalErrorEnum;
use ultragraphdb_transactions_wal::{Copies, Event, Policy, WalError};

/// R2: one transient read error on a table block copy holds every log of it.
#[test]
fn r2_one_failed_read_of_a_table_copy_holds_the_logs() {
    let (mut rig, log) = Rig::with_log();
    let _ = rig.append(log, 100, 1);
    let _ = rig.settle();
    let _ = close(&mut rig);
    let n = rig.io.submitted();
    // open, header 0, header 1, table copy 0
    rig.io
        .inner_mut()
        .place_disk_fault(n + 4, PlacedFault::Fail);
    let events = rig.open(Policy::Report);
    let s = rig.io.at(n + 3).map(|s| s.describe());
    eprintln!("R2 faulted op: {s:?}");
    // The fault fell on the read of table copy 0, block 1.
    let faulted = s.map(|(kind, _, off)| (kind, off));
    assert_eq!(faulted, Some((Kind::Read, Some(u64::from(BLOCK)))));
    assert_eq!(rig.io.inner_mut().disk_fault_counters().placed_fail(), 1);
    let (_, report) = opened(&events, 0);
    eprintln!("R2: {report:?}");
    assert!(
        !report.held() && report.table() == Copies::Two,
        "{report:?}"
    );
}

/// The syncs of an opening of a log [`unconfirmed`] left, after a power
/// loss, counted from the opening's first operation: the one after its
/// writing again of what it read, and the one of its barrier.
fn openings_syncs() -> Vec<u64> {
    let (mut twin, _) = unconfirmed();
    twin.power_loss();
    let n = twin.io.submitted();
    let events = twin.open(Policy::Report);
    assert_eq!(events.last(), Some(&Event::Ready));
    let syncs: Vec<u64> = twin
        .io
        .since(n)
        .filter(|s| s.describe().0 == Kind::Sync)
        .map(|s| s.number() - n)
        .collect();
    assert_eq!(syncs.len(), 2, "settle sync, barrier sync");
    syncs
}

/// An opening whose sync `which` (0, after the writing again; 1, of its
/// barrier) fails reports `Failed` alone, poisons nothing and leaves the
/// set empty; the next opening finds the log as the power loss left it.
fn a_failed_sync_while_opening(which: usize) {
    let syncs = openings_syncs();
    let (mut rig, log) = unconfirmed();
    rig.power_loss();
    let n = rig.io.submitted();
    rig.io
        .inner_mut()
        .place_disk_fault(n + syncs[which] + 1, PlacedFault::Fail);
    let events = rig.open(Policy::Report);
    assert!(
        matches!(
            events[..],
            [Event::Failed(WalError(WalErrorEnum::File(
                FileError::SyncFailed { .. }
            )))]
        ),
        "{events:?}"
    );
    let events = rig.open(Policy::Report);
    assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
    let (again, report) = opened(&events, log.slot());
    assert_eq!((report.prefix(), report.held()), (1, false), "{report:?}");
    assert_eq!(rig.logs.flushed(again), Ok(1));
}

/// R5: a failed sync of opening's writing again of what it read (the
/// sync before its barrier): the opening fails, and the next finds the
/// log whole.
#[test]
fn r5_a_failed_sync_after_openings_writing_again_fails_it() {
    a_failed_sync_while_opening(0);
}

/// R5b: a failed sync of opening's barrier, which marks the holds and
/// confirms: the opening fails, reporting nothing `Poisoned`, and the
/// next finds the log whole.
#[test]
fn r5b_a_failed_barrier_sync_while_opening_fails_it_and_poisons_nothing() {
    a_failed_sync_while_opening(1);
}

/// R4: the entry is read once while opening, and written again from the
/// buffer it was verified in. A bit flipped in that read fails its
/// verification, the place is read again, and nothing flipped is written
/// back: the entry reads whole after the opening and after a power loss.
#[test]
fn r4_a_flipped_read_is_read_again_and_never_written_back() {
    let (mut rig, log) = unconfirmed_of(BLOCK);
    rig.power_loss();
    must(
        rig.logs
            .open(&mut rig.io, &mut rig.x, "/pool", Policy::Report),
        "open",
    );
    let entry_at = 4 * u64::from(BLOCK);
    let mut seen = 0;
    let mut armed = false;
    let mut events = Vec::new();
    for _ in 0..200 {
        let before = rig.io.submitted();
        rig.turn();
        events.append(&mut rig.events);
        if armed {
            rig.io.inner_mut().set_disk_faults(DiskFaults::NONE);
            armed = false;
        }
        let subs: Vec<_> = rig.io.since(before).map(|s| s.describe()).collect();
        for (k, _, off) in subs {
            if k == Kind::Read && off == Some(entry_at) {
                seen += 1;
                if seen == 1 {
                    rig.io
                        .inner_mut()
                        .set_disk_faults(DiskFaults::NONE.with_bit_flip(1_000_000));
                    armed = true;
                }
            }
        }
        if events
            .iter()
            .any(|e| matches!(e, Event::Ready | Event::Failed(_)))
        {
            break;
        }
    }
    eprintln!(
        "R4 events: {events:?}, reads of the entry: {seen}, flips: {:?}",
        rig.io.inner().disk_fault_counters()
    );
    // The flip fell on the entry's read, and the place was read again.
    assert_eq!(rig.io.inner().disk_fault_counters().bit_flip(), 1);
    assert_eq!(
        seen, 2,
        "the entry read again after its read failed to verify"
    );
    let (again, report) = opened(&events, log.slot());
    assert!(!report.held());
    let (extent, _) = rig.entry(100, 0);
    must(
        rig.logs
            .read(&mut rig.io, &mut rig.x, again, 1, (extent, 0, BLOCK)),
        "read",
    );
    let read = rig.settle();
    let _ = rig.x.release(extent);
    rig.power_loss();
    let next = rig.open(Policy::Report);
    let (_, after) = opened(&next, log.slot());
    assert!(
        !after.held() && after.prefix() == report.prefix(),
        "{after:?}"
    );
    assert!(
        matches!(read[..], [Event::Read { result: Ok(_), .. }]),
        "an entry opening reported is corrupt: {read:?}"
    );
}

/// R4b: a failed read in the write-again pass fails opening. Gone: the
/// place is read again, and the log is found as it is without the fault.
#[test]
fn r4b_a_failed_read_in_the_write_again_pass_fails_opening() {
    let (mut twin, twin_log) = unconfirmed();
    twin.power_loss();
    let n = twin.io.submitted();
    let unfaulted = twin.open(Policy::Report);
    let (_, want) = opened(&unfaulted, twin_log.slot());
    let entry_at = 4 * u64::from(BLOCK);
    let reads: Vec<u64> = twin
        .io
        .since(n)
        .filter(|s| {
            let (k, _, off) = s.describe();
            k == Kind::Read && off == Some(entry_at)
        })
        .map(|s| s.number() - n)
        .collect();
    eprintln!("R4b reads of entry at {reads:?}");
    let (mut rig, log) = unconfirmed();
    rig.power_loss();
    let n = rig.io.submitted();
    // The one read of the entry fails once: the place is read again.
    rig.io
        .inner_mut()
        .place_disk_fault(n + reads[0] + 1, PlacedFault::Fail);
    let events = rig.open(Policy::Report);
    eprintln!("R4b events: {events:?}");
    // The fault fell on the read of the entry.
    let faulted = rig.io.at(n + reads[0]).map(|s| {
        let (kind, _, off) = s.describe();
        (kind, off)
    });
    assert_eq!(faulted, Some((Kind::Read, Some(entry_at))));
    assert_eq!(rig.io.inner_mut().disk_fault_counters().placed_fail(), 1);
    assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
    // The failed read was followed by another of the same place.
    let again = rig
        .io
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
    let (_, got) = opened(&events, log.slot());
    assert_eq!(
        (got.prefix(), got.held(), got.missing()),
        (want.prefix(), want.held(), want.missing()),
        "{got:?} against {want:?}"
    );
}

/// R9: an unreadable sector in the entry after an intact one.
#[test]
fn r9_an_unreadable_block_takes_the_entry_before_it_too() {
    let (mut rig, log) = Rig::with_log();
    for fill in 1..=5 {
        let _: u64 = rig.append(log, 100, fill);
    }
    let _ = rig.settle();
    // make op 3's block unreadable: a read of it fails and the sector stays bad
    let extent = rig.x.take().unwrap();
    rig.io
        .inner_mut()
        .set_disk_faults(DiskFaults::NONE.with_read_error(1_000_000));
    must(
        rig.logs
            .read(&mut rig.io, &mut rig.x, log, 3, (extent, 0, BLOCK)),
        "read",
    );
    let ev = rig.settle();
    rig.io.inner_mut().set_disk_faults(DiskFaults::NONE);
    eprintln!("R9 read of op 3: {ev:?}");
    // op 2 itself reads
    must(
        rig.logs
            .read(&mut rig.io, &mut rig.x, log, 2, (extent, 0, BLOCK)),
        "read",
    );
    let ev = rig.settle();
    eprintln!("R9 read of op 2: {ev:?}");
    let _ = rig.x.release(extent);
    let _ = close(&mut rig);
    let events = rig.open(Policy::Report);
    let (_, report) = opened(&events, 0);
    eprintln!("R9 {report:?} missing {:?}", report.missing());
    assert_eq!(report.prefix(), 2, "op 2 is intact");
}

/// R11: nothing beyond t is read.
#[test]
fn r11_nothing_beyond_the_target_is_read() {
    let (mut rig, log) = Rig::with_log();
    for fill in 1..=5 {
        let _: u64 = rig.append(log, 2 * BLOCK, fill);
        let _: Vec<Event> = rig.settle();
    }
    let _: u64 = rig.append(log, 100, 6);
    rig.land_together(); // op 6 written, no table block names it
    rig.power_loss();
    let n = rig.io.submitted();
    let events = rig.open(Policy::Report);
    let (_, report) = opened(&events, 0);
    // chunk 0 = blocks 4..12 (ops 1-4), chunk 1 = blocks 12..20: op 5 at 12..14, op 6 at 14
    let mut worst = 0u64;
    for s in rig.io.since(n) {
        if let (Kind::Read, _, Some(off)) = s.describe()
            && let longshore_common::io::Op::FileRead { len, .. } = s.op()
        {
            let end = off + u64::from(len);
            if off >= 4 * u64::from(BLOCK) && off < 68 * u64::from(BLOCK) {
                worst = worst.max(end);
            }
        }
    }
    eprintln!(
        "R11 {report:?}; reads of chunks end at block {}",
        worst / u64::from(BLOCK)
    );
    // Op 5, the target, is read to its end, and nothing after it: a read
    // that matched no chunk would leave `worst` at 0.
    assert_eq!(report.prefix(), 5, "{report:?}");
    assert_eq!(worst, 14 * u64::from(BLOCK));
}

/// R13: set events beyond the queue.
#[test]
fn r13_failed_opens_not_pulled() {
    let mut rig = Rig::new(super::super::rig::sizes());
    must(
        rig.logs
            .open(&mut rig.io, &mut rig.x, "/nothing", Policy::Report),
        "open",
    );
    rig.drive();
    // Its `Failed` is not taken: the set takes no other pool meanwhile.
    let again = rig
        .logs
        .open(&mut rig.io, &mut rig.x, "/nothing", Policy::Report);
    assert_eq!(
        again,
        Err(ultragraphdb_transactions_wal::RefusedError::busy())
    );
    let events = rig.drain();
    let missing = Event::Failed(WalError::file(FileError::NotFound));
    assert_eq!(events, [missing]);
    must(
        rig.logs
            .open(&mut rig.io, &mut rig.x, "/nothing", Policy::Report),
        "open",
    );
}
