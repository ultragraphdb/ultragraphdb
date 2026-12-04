// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What the independent review of the opening and repair code found, each
//! as the test that reproduced it: a transient read failure at opening,
//! the write-again pass, a hold resolved above its entry's `flushed`, a
//! close under a repair, barrier numbers against a record's `born`, a
//! chunk named twice, an unreadable block next to an intact entry, and
//! the rest. They are kept as the reviewer wrote them, prints included,
//! which is why the module is excused from the lints of style.
use super::rig::{opened, Rig, BLOCK};
use longshore_common::io::Io;
use longshore_common::sim::{DiskFaults, PlacedFault};
use longshore_file::check::{must, Kind};
use longshore_wal::{Copies, Event, Log, LogClass, Policy, WalSizes};

fn close(rig: &mut Rig) -> Vec<Event> {
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    rig.settle()
}

/// R1: barrier numbers do not go on above a record's born.
#[test]
fn r1_born_collision_gives_a_new_log_an_old_record() {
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
    let (_, report) = opened(&events, 0);
    eprintln!("R2: {report:?}");
    assert!(
        !report.held() && report.table() == Copies::Two,
        "{report:?}"
    );
}

/// R2b: one transient read error on a record copy: the newest record is replaced by the older.
#[test]
fn r2b_one_failed_read_of_a_record_copy_reverts_the_record() {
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
    // find which record copy read to fail: do a clean open first to learn op numbers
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
    eprintln!("R2b reads: {reads:?}");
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
        let (l, report) = opened(&events, 0);
        eprintln!(
            "R2b fail read of block {target}: {report:?} record={:?}",
            rig.logs.record(l).map(|b| b.to_vec())
        );
        let _ = close(&mut rig);
        let events = rig.open(Policy::Report);
        let (l, report) = opened(&events, 0);
        eprintln!(
            "R2b   next open: {report:?} record={:?}",
            rig.logs.record(l).map(|b| b.to_vec())
        );
        let _ = close(&mut rig);
    }
}

/// R5: a failed sync of opening's barrier.
#[test]
fn r5_a_failed_sync_in_openings_barrier() {
    let (mut rig, log) = Rig::with_log();
    let _: u64 = rig.append(log, 100, 1);
    rig.land_together();
    rig.logs.poll(&mut rig.io, &mut rig.x);
    rig.land_together();
    rig.land_together();
    assert_eq!(rig.logs.flushed(log), Ok(1));
    rig.power_loss();
    // dry run to count ops
    let n = rig.io.submitted();
    let events = rig.open(Policy::Report);
    assert_eq!(events.last(), Some(&Event::Ready));
    let mut syncs = Vec::new();
    for s in rig.io.since(n) {
        if s.describe().0 == Kind::Sync {
            syncs.push(s.number() - n);
        }
    }
    eprintln!("R5 syncs at {syncs:?}");
}

fn unconfirmed() -> (Rig, Log) {
    unconfirmed_of(100)
}

fn unconfirmed_of(size: u32) -> (Rig, Log) {
    let (mut rig, log) = Rig::with_log();
    let _: u64 = rig.append(log, size, 1);
    rig.land_together();
    rig.logs.poll(&mut rig.io, &mut rig.x);
    rig.land_together();
    rig.land_together();
    assert_eq!(rig.logs.flushed(log), Ok(1));
    (rig, log)
}

/// R5b: fail the sync of opening's marking/confirming barrier.
#[test]
fn r5b_failed_barrier_sync_while_opening_reports_poisoned_too() {
    let (mut rig, _log) = unconfirmed();
    rig.power_loss();
    // learn the op numbers on a twin
    let (mut twin, _l) = unconfirmed();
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
    eprintln!("R5b syncs at {syncs:?}");
    assert_eq!(syncs.len(), 2, "settle sync, barrier sync");
    let n = rig.io.submitted();
    rig.io
        .inner_mut()
        .place_disk_fault(n + syncs[1] + 1, PlacedFault::Fail);
    let events = rig.open(Policy::Report);
    eprintln!("R5b events: {events:?}");
    assert!(matches!(events[..], [Event::Failed(_)]), "{events:?}");
}

/// R4: a bit flipped in the read of the write-again pass is written to the disk.
#[test]
fn r4_write_again_writes_what_it_read_unverified() {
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
                if seen == 2 {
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
    let (again, report) = opened(&events, log.slot());
    eprintln!("R4 report {report:?}");
    assert!(!report.held());
    let (extent, _) = rig.entry(100, 0);
    must(
        rig.logs
            .read(&mut rig.io, &mut rig.x, again, 1, (extent, 0, BLOCK)),
        "read",
    );
    let read = rig.settle();
    eprintln!("R4 read: {read:?}");
    let _ = rig.x.release(extent);
    rig.power_loss();
    let next = rig.open(Policy::Report);
    eprintln!("R4 next opening: {next:?}");
    assert!(
        matches!(read[..], [Event::Read { result: Ok(_), .. }]),
        "an entry opening reported is corrupt: {read:?}"
    );
}

/// R4b: a failed read in the write-again pass fails opening.
#[test]
fn r4b_a_failed_read_in_the_write_again_pass_fails_opening() {
    let (mut twin, _l) = unconfirmed();
    twin.power_loss();
    let n = twin.io.submitted();
    let _ = twin.open(Policy::Report);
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
    let (mut rig, _log) = unconfirmed();
    rig.power_loss();
    let n = rig.io.submitted();
    // The one read of the entry fails once: the place is read again.
    rig.io
        .inner_mut()
        .place_disk_fault(n + reads[0] + 1, PlacedFault::Fail);
    let events = rig.open(Policy::Report);
    eprintln!("R4b events: {events:?}");
    assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
}

fn two_classes() -> WalSizes {
    let class = LogClass::new(1, 2 * BLOCK, 6 * u64::from(BLOCK)).with_chunks(2);
    WalSizes::new(8 * u64::from(BLOCK), 4)
        .with_class(class)
        .with_class(class)
}

/// R3: a chunk named twice by two logs neither in doubt.
#[test]
fn r3_a_conflict_found_in_the_first_pass_empties_both_chains() {
    let mut rig = Rig::new(two_classes());
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    let a = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 7), "add");
    let _ = rig.settle();
    let b = must(rig.logs.add(&mut rig.io, &mut rig.x, 1, 7 + 1), "add");
    let _ = rig.settle();
    assert_eq!((a.slot(), b.slot()), (0, 1));
    for fill in 1..=5 {
        let _ = rig.append(a, 2 * BLOCK, fill);
        let _ = rig.settle();
    }
    // A: chunks [0, 1]. Its truncation's table write is lost in silence.
    let n = rig.io.submitted();
    rig.io
        .inner_mut()
        .place_disk_fault(n + 1, PlacedFault::LostSilent);
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, a, 4), Ok(()));
    let ev = rig.settle();
    assert_eq!(ev, vec![Event::Truncated { log: a }]);
    eprintln!("R3 lost op: {:?}", rig.io.at(n).map(|s| s.describe()));
    // B: fills chunk 2, goes on in 3, trims 2 away, fills 3, and takes chunk 1.
    // identity 8 entries: Rig::entry seals with the log's identity on append.
    for fill in 1..=5 {
        let _ = rig.append(b, 2 * BLOCK, fill);
        let _ = rig.settle();
    }
    assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, b, 4), Ok(()));
    let _ = rig.settle();
    for fill in 6..=9 {
        let _ = rig.append(b, 2 * BLOCK, fill);
        let _ = rig.settle();
    }
    assert_eq!(rig.logs.last(b), Ok(9));
    let _ = close(&mut rig);
    let events = rig.open(Policy::Report);
    eprintln!("R3 open: {events:?}");
    let (a2, ra) = opened(&events, 0);
    let (b2, rb) = opened(&events, 1);
    assert!(ra.held() && ra.conflict() && rb.held() && rb.conflict());
    eprintln!(
        "R3 A prefix {} (contract: 4), B prefix {} (contract: 8)",
        ra.prefix(),
        rb.prefix()
    );
    // quota leak: reset A and count what it can append
    let t = rig.logs.truncate(&mut rig.io, &mut rig.x, a2, 4);
    eprintln!("R3 truncate(A, 4) = {t:?}");
    if t.is_ok() {
        let _ = rig.settle();
    } else {
        assert_eq!(rig.logs.reset(&mut rig.io, &mut rig.x, a2, 5, 0), Ok(()));
        let ev = rig.settle();
        eprintln!("R3 reset: {ev:?}");
    }
    assert_eq!(rig.logs.remove(&mut rig.io, &mut rig.x, b2), Ok(()));
    let ev = rig.settle();
    eprintln!("R3 remove B: {ev:?}");
    let mut taken = 0;
    for fill in 1..=8u8 {
        let (extent, spans) = rig.entry(2 * BLOCK, fill);
        let r = rig.logs.append(&mut rig.io, &mut rig.x, a2, &spans);
        let _ = rig.x.release(extent);
        let _ = rig.settle();
        if r.is_ok() {
            taken += 1
        } else {
            eprintln!("R3 append {fill}: {r:?}");
            break;
        }
    }
    eprintln!(
        "R3 A appended {taken} two-block entries after its reset (a quota of 2 chunks holds 8)"
    );
    assert_eq!((ra.prefix(), rb.prefix()), (4, 8));
}

fn damaged(lost: u64) -> (Rig, Log) {
    let (mut rig, log) = Rig::with_log();
    for fill in 1..=5 {
        let _: u64 = rig.append(log, 100, fill);
    }
    let _: Vec<Event> = rig.settle();
    let _ = close(&mut rig);
    let at = (4 + lost - 1) * u64::from(BLOCK) + 90;
    must(
        rig.io.inner_mut().corrupt_medium_bit("/pool", at, 2),
        "a bit",
    );
    (rig, log)
}

fn sum_of(rig: &mut Rig, log: Log, op: u64) -> u128 {
    use longshore_wal::{Format, Plain};
    let extent = rig.x.take().unwrap();
    must(
        rig.logs
            .read(&mut rig.io, &mut rig.x, log, op, (extent, 0, BLOCK)),
        "read",
    );
    let events = rig.settle();
    assert!(
        matches!(events[..], [Event::Read { result: Ok(_), .. }]),
        "{events:?}"
    );
    let sum = Plain::sum(&rig.io.buf(extent.buf())[..64]);
    let _ = rig.x.release(extent);
    sum
}

/// R6a: close right after a held log's repair was accepted.
#[test]
fn r6a_a_close_after_a_held_logs_repair() {
    let (mut rig, log) = damaged(3);
    let events = rig.open(Policy::Report);
    let (held, _) = opened(&events, log.slot());
    let parent = sum_of(&mut rig, held, 2);
    let (extent, same) = rig.sealed(100, 3, 3, parent);
    assert_eq!(
        rig.logs.repair(&mut rig.io, &mut rig.x, held, &same),
        Ok(())
    );
    let _ = rig.x.release(extent);
    let n = rig.io.submitted();
    let events = close(&mut rig);
    let kinds: Vec<_> = rig
        .io
        .since(n.saturating_sub(1))
        .map(|s| s.describe().0)
        .collect();
    eprintln!("R6a events after close: {events:?}; ops from the repair's write on: {kinds:?}");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::Repaired { .. } | Event::Dropped { .. })),
        "an accepted repair reports once: {events:?}"
    );
}

/// R6b: close right after an open log's repair was accepted.
#[test]
fn r6b_a_close_after_an_open_logs_repair() {
    let (mut rig, log) = Rig::with_log();
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 100, fill);
    }
    let _ = rig.settle();
    let parent = sum_of(&mut rig, log, 1);
    let (copy, same) = rig.sealed(100, 2, 2, parent);
    assert_eq!(rig.logs.repair(&mut rig.io, &mut rig.x, log, &same), Ok(()));
    let _ = rig.x.release(copy);
    eprintln!(
        "R6b holds after the user's release: {:?}",
        rig.x.holds(copy)
    );
    let n = rig.io.submitted();
    let events = close(&mut rig);
    let kinds: Vec<_> = rig.io.since(n).map(|s| s.describe().0).collect();
    eprintln!("R6b events after close: {events:?}; ops: {kinds:?}; holds on the entry's extent: {:?}, free extents {}", rig.x.holds(copy), rig.x.free_count());
    let reported = events
        .iter()
        .any(|e| matches!(e, Event::Repaired { .. } | Event::Dropped { .. }));
    let next = rig.open(Policy::Report);
    eprintln!("R6b next open: {next:?}; holds: {:?}", rig.x.holds(copy));
    assert!(reported, "an accepted repair reports once: {events:?}");
}

/// R8: a held log with entries above F in its prefix, resolved by a truncation at its prefix.
#[test]
fn r8_a_resolved_hold_with_a_prefix_above_flushed() {
    let (mut rig, log) = unconfirmed();
    // one copy of the table block does not verify: which one is the older? try copy 1 first
    rig.power_loss();
    must(
        rig.io
            .inner_mut()
            .corrupt_medium_bit("/pool", 69 * u64::from(BLOCK) + 200, 5),
        "a bit",
    );
    let events = rig.open(Policy::Report);
    let (held, report) = opened(&events, log.slot());
    eprintln!("R8 report {report:?}");
    if !(report.held() && report.prefix() == 1 && report.flushed() == 0) {
        eprintln!("R8: other copy needed");
        return;
    }
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, held, 1), Ok(()));
    let ev = rig.settle();
    eprintln!(
        "R8 after truncate: {ev:?}; last {:?} flushed {:?}",
        rig.logs.last(held),
        rig.logs.flushed(held)
    );
    for _ in 0..5 {
        rig.turn();
    }
    eprintln!(
        "R8 later: {:?}; last {:?} flushed {:?}",
        rig.events,
        rig.logs.last(held),
        rig.logs.flushed(held)
    );
    let n = rig.io.submitted();
    let ev = close(&mut rig);
    let kinds: Vec<_> = rig.io.since(n).map(|s| s.describe().0).collect();
    eprintln!("R8 close: {ev:?} ops {kinds:?}");
    let next = rig.open(Policy::Report);
    let (_, r) = opened(&next, log.slot());
    eprintln!("R8 next: {r:?}");
    assert_eq!(r.flushed(), 1, "a close confirms: no tail unjudged");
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
        if let (Kind::Read, _, Some(off)) = s.describe() {
            if let longshore_common::io::Op::FileRead { len, .. } = s.op() {
                let end = off + u64::from(len);
                if off >= 4 * u64::from(BLOCK) && off < 68 * u64::from(BLOCK) {
                    worst = worst.max(end);
                }
            }
        }
    }
    eprintln!(
        "R11 {report:?}; reads of chunks end at block {}",
        worst / u64::from(BLOCK)
    );
    assert!(worst <= 14 * u64::from(BLOCK));
}

/// R13: set events beyond the queue.
#[test]
fn r13_failed_opens_not_pulled() {
    let mut rig = Rig::new(super::rig::sizes());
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
    assert_eq!(again, Err(longshore_wal::Refused::Busy));
    let events = rig.drain();
    assert_eq!(events.len(), 1, "{events:?}");
    must(
        rig.logs
            .open(&mut rig.io, &mut rig.x, "/nothing", Policy::Report),
        "open",
    );
}

fn three() -> WalSizes {
    let class = LogClass::new(1, 2 * BLOCK, 6 * u64::from(BLOCK)).with_chunks(3);
    WalSizes::new(8 * u64::from(BLOCK), 6)
        .with_class(class)
        .with_class(class)
}

/// R12: the chunks after a claimer's own cut are not kept.
#[test]
fn r12_chunks_after_a_claimers_cut_are_free() {
    let mut rig = Rig::new(three());
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    let b = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 7), "add");
    let _ = rig.settle();
    let a = must(rig.logs.add(&mut rig.io, &mut rig.x, 1, 8), "add");
    let _ = rig.settle();
    let put = |rig: &mut Rig, log: Log, n: u8| {
        for fill in 1..=n {
            let _ = rig.append(log, 2 * BLOCK, fill);
            let _ = rig.settle();
        }
    };
    put(&mut rig, b, 1); // B: chunk 0
    put(&mut rig, a, 9); // A: chunks 1, 2, 3
    let n = rig.io.submitted();
    rig.io
        .inner_mut()
        .place_disk_fault(n + 1, PlacedFault::LostSilent);
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, a, 4), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Truncated { log: a }]);
    eprintln!("R12 lost: {:?}", rig.io.at(n).map(|s| s.describe()));
    put(&mut rig, b, 8); // B: 0 full (4), 4 (4 more), 9th entry in 5
    assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, b, 4), Ok(())); // drops chunk 0
    let _ = rig.settle();
    put(&mut rig, b, 4); // fills 5 (entries 9..12); 13th takes chunk 0
    assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, b, 8), Ok(())); // drops chunk 4
    let _ = rig.settle();
    put(&mut rig, b, 4); // fills 0 (13..16); 17th takes the next free from cursor 1: chunk 2
    eprintln!("R12 B last {:?}", rig.logs.last(b));
    let w = rig.io.submitted();
    let _ = w;
    let _ = close(&mut rig);
    let events = rig.open(Policy::Report);
    eprintln!("R12 open: {events:?}");
    let (b2, rb) = opened(&events, 0);
    let (_a2, ra) = opened(&events, 1);
    assert!(ra.held() && rb.held());
    // A stays held, unresolved: its entry on disk names chunks 1, 2, 3.
    assert_eq!(
        rig.logs.reset(&mut rig.io, &mut rig.x, b2, rb.target(), 0),
        Ok(())
    );
    let _ = rig.settle();
    let n = rig.io.submitted();
    let _ = rig.append(b2, 2 * BLOCK, 1);
    let _ = rig.settle();
    let side = 5u64;
    for s in rig.io.since(n) {
        if let (Kind::WriteSpans, _, Some(off)) = s.describe() {
            let block = off / u64::from(BLOCK);
            let chunk = (block - side) / 8;
            eprintln!("R12 B's append after its reset wrote into chunk {chunk} (A's entry on disk names 1, 2, 3)");
        }
    }
}

/// R14: a hold resolved by a truncation at a prefix a window above F: appends are refused for ever.
#[test]
fn r14_a_resolved_hold_refuses_appends_with_window() {
    let (mut rig, log) = Rig::with_log();
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 2 * BLOCK, fill);
    }
    rig.land_together();
    rig.logs.poll(&mut rig.io, &mut rig.x);
    rig.land_together();
    rig.land_together();
    assert_eq!(rig.logs.flushed(log), Ok(3));
    rig.power_loss();
    must(
        rig.io
            .inner_mut()
            .corrupt_medium_bit("/pool", 69 * u64::from(BLOCK) + 200, 5),
        "a bit",
    );
    let events = rig.open(Policy::Report);
    let (held, report) = opened(&events, log.slot());
    eprintln!("R14 report {report:?}");
    if !(report.held() && report.prefix() == 3 && report.flushed() == 0) {
        // the other copy is the older
        return;
    }
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, held, 3), Ok(()));
    let resolved = rig.settle();
    assert!(
        resolved.contains(&Event::Truncated { log: held }),
        "{resolved:?}"
    );
    assert!(
        resolved.contains(&Event::Flushed { log: held, op: 3 }),
        "{resolved:?}"
    );
    let mut last = None;
    for _ in 0..5 {
        let (extent, spans) = rig.entry(2 * BLOCK, 9);
        last = Some(rig.logs.append(&mut rig.io, &mut rig.x, held, &spans));
        let _ = rig.x.release(extent);
        let ev = rig.settle();
        eprintln!(
            "R14 append: {last:?} events {ev:?} flushed {:?}",
            rig.logs.flushed(held)
        );
    }
    assert!(
        matches!(last, Some(Ok(_))),
        "the log takes no append: {last:?}"
    );
}

fn tail_of_three() -> (Rig, Log) {
    let (mut rig, log) = Rig::with_log();
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 100, fill);
    }
    rig.land_together();
    rig.logs.poll(&mut rig.io, &mut rig.x);
    rig.land_together();
    rig.land_together();
    assert_eq!(rig.logs.flushed(log), Ok(3));
    (rig, log)
}

fn repair_same(
    rig: &mut Rig,
    held: Log,
    op: u64,
    parent: u128,
) -> Result<(), longshore_wal::Refused> {
    let (extent, same) = rig.sealed(100, u8::try_from(op).unwrap(), op, parent);
    let r = rig.logs.repair(&mut rig.io, &mut rig.x, held, &same);
    let _ = rig.x.release(extent);
    r
}

fn sum_in_buf(rig: &mut Rig, op: u64, parent: u128) -> u128 {
    use longshore_wal::{Format, Plain};
    let (extent, _) = rig.sealed(100, u8::try_from(op).unwrap(), op, parent);
    let sum = Plain::sum(&rig.io.buf(extent.buf())[..64]);
    let _ = rig.x.release(extent);
    sum
}

/// TA: repairs above F in an unjudged tail.
#[test]
fn ta_repairs_above_flushed() {
    let (mut rig, log) = tail_of_three();
    must(
        rig.io
            .inner_mut()
            .corrupt_medium_bit("/pool", 5 * u64::from(BLOCK) + 90, 2),
        "a bit",
    );
    rig.power_loss();
    let events = rig.open(Policy::Report);
    let (held, report) = opened(&events, log.slot());
    eprintln!("TA report {report:?} unjudged {:?}", report.unjudged());
    let s1 = sum_in_buf(&mut rig, 1, 0);
    let s2 = sum_in_buf(&mut rig, 2, s1);
    let n = rig.io.submitted();
    assert_eq!(repair_same(&mut rig, held, 1, 0), Ok(()));
    let ev = rig.settle();
    let kinds: Vec<_> = rig
        .io
        .since(n)
        .map(|s| (s.describe().0, s.describe().2.map(|o| o / u64::from(BLOCK))))
        .collect();
    eprintln!(
        "TA repair 1: {ev:?} ops {kinds:?} last {:?} flushed {:?}",
        rig.logs.last(held),
        rig.logs.flushed(held)
    );
    // a restart finds the prefix at F again
    rig.power_loss();
    let events = rig.open(Policy::Report);
    let (held, report) = opened(&events, log.slot());
    eprintln!("TA after a power loss: {report:?}");
    assert_eq!(repair_same(&mut rig, held, 1, 0), Ok(()));
    let ev = rig.settle();
    eprintln!("TA repair 1 again: {ev:?}");
    let n = rig.io.submitted();
    assert_eq!(repair_same(&mut rig, held, 2, s1), Ok(()));
    let ev = rig.settle();
    let kinds: Vec<_> = rig
        .io
        .since(n)
        .map(|s| (s.describe().0, s.describe().2.map(|o| o / u64::from(BLOCK))))
        .collect();
    eprintln!(
        "TA repair 2: {ev:?} ops {kinds:?} last {:?} flushed {:?}",
        rig.logs.last(held),
        rig.logs.flushed(held)
    );
    let _ = s2;
    assert_eq!(rig.append(held, 100, 4), 4);
    let ev = rig.settle();
    eprintln!("TA append: {ev:?}");
    rig.power_loss();
    let events = rig.open(Policy::Report);
    let (_, report) = opened(&events, log.slot());
    eprintln!("TA end: {report:?}");
    assert_eq!(
        (report.prefix(), report.held(), report.flushed()),
        (4, false, 4)
    );
}

/// TB: a held log's repair whose covering sync fails; reopen; power loss; reopen.
#[test]
fn tb_a_repair_and_a_failed_sync() {
    let (mut rig, log) = damaged(3);
    let events = rig.open(Policy::Report);
    let (held, _) = opened(&events, log.slot());
    let parent = sum_of(&mut rig, held, 2);
    rig.io
        .inner_mut()
        .set_disk_faults(DiskFaults::NONE.with_sync_fail(1_000_000));
    let (extent, same) = rig.sealed(100, 3, 3, parent);
    assert_eq!(
        rig.logs.repair(&mut rig.io, &mut rig.x, held, &same),
        Ok(())
    );
    let _ = rig.x.release(extent);
    let ev = rig.settle();
    eprintln!("TB repair under a failing sync: {ev:?}");
    rig.io.inner_mut().set_disk_faults(DiskFaults::NONE);
    let ev = close(&mut rig);
    eprintln!("TB close: {ev:?}");
    let n = rig.io.submitted();
    let events = rig.open(Policy::Report);
    let (_, report) = opened(&events, log.slot());
    let kinds: Vec<_> = rig
        .io
        .since(n)
        .filter(|s| s.describe().0 == Kind::Write)
        .map(|s| s.describe().2.map(|o| o / u64::from(BLOCK)))
        .collect();
    eprintln!("TB reopened: {report:?}; writes at blocks {kinds:?}");
    rig.power_loss();
    let events = rig.open(Policy::Report);
    let (_, after) = opened(&events, log.slot());
    eprintln!("TB after a power loss: {after:?}");
    assert_eq!(
        (after.prefix(), after.held()),
        (report.prefix(), report.held())
    );
}

/// TC: the mark `repairing` found by an opening.
#[test]
fn tc_the_repairing_mark_found_at_opening() {
    let (mut rig, log) = Rig::with_log();
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 100, fill);
    }
    let _ = rig.settle();
    let parent = sum_of(&mut rig, log, 1);
    let (copy, same) = rig.sealed(100, 2, 2, parent);
    assert_eq!(rig.logs.repair(&mut rig.io, &mut rig.x, log, &same), Ok(()));
    let _ = rig.x.release(copy);
    // the mark's barrier: table write, then sync; the entry's write is then submitted
    let n = rig.io.submitted();
    for _ in 0..3 {
        rig.turn();
    }
    let kinds: Vec<_> = rig
        .io
        .since(n)
        .map(|s| (s.describe().0, s.describe().2.map(|o| o / u64::from(BLOCK))))
        .collect();
    eprintln!("TC ops before the loss: {kinds:?} events {:?}", rig.events);
    rig.power_loss();
    let n = rig.io.submitted();
    let events = rig.open(Policy::Report);
    let (again, report) = opened(&events, log.slot());
    let kinds: Vec<_> = rig
        .io
        .since(n)
        .filter(|s| matches!(s.describe().0, Kind::Write | Kind::Sync))
        .map(|s| (s.describe().0, s.describe().2.map(|o| o / u64::from(BLOCK))))
        .collect();
    eprintln!("TC reopened: {report:?}; writes {kinds:?}");
    assert!(!report.held());
    // trim is taken again: the mark is gone
    assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, again, 1), Ok(()));
    let ev = rig.settle();
    eprintln!("TC trim {ev:?}");
    let events = rig.reopen(Policy::Report);
    let (_, report) = opened(&events, log.slot());
    eprintln!("TC end: {report:?}");
    assert_eq!(
        (report.first(), report.prefix(), report.held()),
        (2, 3, false)
    );
}

/// R3b: a chunk named twice by two logs neither in doubt.
#[test]
fn r3b_the_next_opening_after_a_conflict() {
    let mut rig = Rig::new(two_classes());
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    let a = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 7), "add");
    let _ = rig.settle();
    let b = must(rig.logs.add(&mut rig.io, &mut rig.x, 1, 7 + 1), "add");
    let _ = rig.settle();
    assert_eq!((a.slot(), b.slot()), (0, 1));
    for fill in 1..=5 {
        let _ = rig.append(a, 2 * BLOCK, fill);
        let _ = rig.settle();
    }
    // A: chunks [0, 1]. Its truncation's table write is lost in silence.
    let n = rig.io.submitted();
    rig.io
        .inner_mut()
        .place_disk_fault(n + 1, PlacedFault::LostSilent);
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, a, 4), Ok(()));
    let ev = rig.settle();
    assert_eq!(ev, vec![Event::Truncated { log: a }]);
    eprintln!("R3 lost op: {:?}", rig.io.at(n).map(|s| s.describe()));
    // B: fills chunk 2, goes on in 3, trims 2 away, fills 3, and takes chunk 1.
    // identity 8 entries: Rig::entry seals with the log's identity on append.
    for fill in 1..=5 {
        let _ = rig.append(b, 2 * BLOCK, fill);
        let _ = rig.settle();
    }
    assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, b, 4), Ok(()));
    let _ = rig.settle();
    for fill in 6..=9 {
        let _ = rig.append(b, 2 * BLOCK, fill);
        let _ = rig.settle();
    }
    assert_eq!(rig.logs.last(b), Ok(9));
    let _ = close(&mut rig);
    let events = rig.open(Policy::Report);
    eprintln!("R3 open: {events:?}");
    let (a2, ra) = opened(&events, 0);
    let (b2, rb) = opened(&events, 1);
    assert!(ra.held() && ra.conflict() && rb.held() && rb.conflict());
    let _ = (a2, b2, ra, rb);
    let _ = close(&mut rig);
    let events = rig.open(Policy::Report);
    let (a3, ra) = opened(&events, 0);
    let (b3, rb) = opened(&events, 1);
    eprintln!("R3b second open: A {ra:?} B {rb:?}");
    assert_eq!(
        rig.logs.truncate(&mut rig.io, &mut rig.x, a3, ra.prefix()),
        Ok(())
    );
    assert_eq!(
        rig.logs.truncate(&mut rig.io, &mut rig.x, b3, rb.prefix()),
        Ok(())
    );
    let ev = rig.settle();
    eprintln!("R3b resolved: {ev:?}");
    // The chunk both named is kept until the set is opened again.
    let events = rig.reopen(Policy::Report);
    let (a3, ra) = opened(&events, 0);
    let (b3, rb) = opened(&events, 1);
    assert!(!ra.held() && !rb.held(), "{ra:?} {rb:?}");
    let n = rig.io.submitted();
    let ra1 = rig.append(a3, 2 * BLOCK, 9);
    let _ = rig.settle();
    let rb1 = rig.append(b3, 2 * BLOCK, 9);
    let _ = rig.settle();
    for s in rig.io.since(n) {
        if let (Kind::WriteSpans, _, Some(off)) = s.describe() {
            eprintln!(
                "R3b append wrote into chunk {}",
                (off / u64::from(BLOCK) - 5) / 8
            );
        }
    }
    eprintln!("R3b appended {ra1} {rb1}");
    let events = rig.reopen(Policy::Report);
    eprintln!("R3b third open: {events:?}");
}
