// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The tests of a log's record (`src/types/logs/logs_area.rs`, contract C8).

use crate::utils_test::full_area::full;
use crate::utils_test::must::must;
use crate::utils_test::review::{close_settled, opened_unread};
use longshore_common::io::{Completions, Io};
use longshore_common::sim::DiskFaults;
use longshore_file::check::Kind;
use ultragraphdb_tool_bdd::{TestError, TestResult};
use ultragraphdb_transactions_wal::{
    Copies, Event, Log, Policy, RefusedError, TestRig, WalError, WalErrorEnum,
};

/// Bytes of a block of the rig's pool.
const BLOCK: u32 = TestRig::BLOCK;

// From `units/area.rs`:
// The size of a record's area (contract C8): what a block leaves beside
// the record's own 40 bytes and its checksum. A record of exactly that
// is written whole and found again; one byte more is refused.

#[test]
fn a_record_of_the_whole_area_is_kept_across_a_close() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    // 4,096 less 40 of the record's own and 8 of its checksum.
    assert_eq!(BLOCK, 4096);
    assert_eq!(rig.logs().record_max(), 4048);
    assert_eq!(rig.config().record_area(), 4048);
    let area = full(4048);
    assert_eq!(
        rig.call(|logs, io, x| logs.set_record(io, x, log, &area)),
        Ok(())
    );
    assert_eq!(rig.logs().record(log), Ok(&[][..]), "not durable yet");
    assert_eq!(rig.settle()?, vec![Event::RecordSet { log }]);
    assert_eq!(rig.logs().record(log), Ok(&area[..]));
    let over = full(4049);
    let before = rig.submitted();
    assert_eq!(
        rig.call(|logs, io, x| logs.set_record(io, x, log, &over)),
        Err(RefusedError::too_large())
    );
    assert_eq!(rig.submitted(), before);
    assert_eq!(rig.logs().record(log), Ok(&area[..]));
    let events = rig.reopen(Policy::Report)?;
    let (again, report) = TestRig::opened(&events, log.slot())?;
    assert_eq!(report.record(), Copies::Two, "{report:?}");
    assert_eq!(rig.logs().record(again), Ok(&area[..]));
    // And as the second copy, which the next record is written to.
    let mut next = area;
    next.reverse();
    assert_eq!(
        rig.call(|logs, io, x| logs.set_record(io, x, again, &next)),
        Ok(())
    );
    assert_eq!(rig.settle()?, vec![Event::RecordSet { log: again }]);
    let reopened = rig.reopen(Policy::Report)?;
    let (last, _) = TestRig::opened(&reopened, log.slot())?;
    assert_eq!(rig.logs().record(last), Ok(&next[..]));
    Ok(())
}

// From `units/change.rs`:
// Changes of a log's entry in the table (contract C10), records (C8),
// reads (C9), closing (C12) and poisoning (C11).

#[test]
fn a_record_is_durable_by_a_barrier_and_reads_back() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    assert_eq!(rig.logs().record(log), Ok(&[][..]));
    let wide = vec![0u8; rig.logs().record_max() as usize + 1];
    assert_eq!(
        rig.call(|logs, io, x| logs.set_record(io, x, log, &wide)),
        Err(RefusedError::too_large())
    );
    assert_eq!(
        rig.call(|logs, io, x| logs.set_record(io, x, log, b"view 3")),
        Ok(())
    );
    assert_eq!(
        rig.call(|logs, io, x| logs.set_record(io, x, log, b"view 4")),
        Err(RefusedError::busy())
    );
    assert_eq!(rig.logs().record(log), Ok(&[][..]), "not durable yet");
    assert_eq!(rig.settle()?, vec![Event::RecordSet { log }]);
    assert_eq!(rig.logs().record(log), Ok(&b"view 3"[..]));
    assert_eq!(
        rig.call(|logs, io, x| logs.set_record(io, x, log, b"view 4, mode fast")),
        Ok(())
    );
    assert_eq!(rig.settle()?, vec![Event::RecordSet { log }]);
    assert_eq!(rig.logs().record(log), Ok(&b"view 4, mode fast"[..]));
    Ok(())
}

// From `units/limits.rs`:
// The bounds a call meets at run time (contract C9, C12, *Bounds*), each
// just inside, exactly at and just outside: the ops a read takes and the
// memory it reads into, a record's area, a log's entries quota, the entry
// writes in flight, the classes and identities `add` takes, and the
// length of a path. A refusal is typed, submits nothing and keeps no
// hold (C12, W7).

// C8, *Bounds*: a record's area is from empty to a block less 48 bytes,
// 4,048 with blocks of 4,096; each is durable whole and read back as set.
#[test]
fn a_record_takes_an_area_from_empty_to_what_a_block_leaves() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    for len in [3usize, 0, 1, 4047, 4048, 0] {
        let area: Vec<u8> = (0..len)
            .map(|i| u8::try_from(i % 7).unwrap_or(0) + 1)
            .collect();
        let set = rig.call(|logs, io, x| logs.set_record(io, x, log, &area));
        assert_eq!(set, Ok(()), "{len}");
        assert_eq!(rig.settle()?, [Event::RecordSet { log }], "{len}");
        assert_eq!(rig.logs().record(log), Ok(&area[..]), "{len}");
    }
    for len in [4049, 4096, 1 << 20] {
        let before = rig.submitted();
        let area = vec![9u8; len];
        let refused = rig.call(|logs, io, x| logs.set_record(io, x, log, &area));
        assert_eq!(refused, Err(RefusedError::too_large()), "{len}");
        assert_eq!(rig.submitted(), before, "{len}");
        assert_eq!(rig.logs().record(log), Ok(&b""[..]), "{len}");
    }
    let events = rig.reopen(Policy::Report)?;
    let (again, _) = TestRig::opened(&events, log.slot())?;
    assert_eq!(
        rig.logs().record(again),
        Ok(&b""[..]),
        "the last set, empty"
    );
    Ok(())
}

// From `units/records.rs`:
// A record across a crash (contract C8, W5): `set_record` writes the copy
// that does not hold the newest record, and its operation completes when
// a barrier's sync has covered it. So a power loss, a process's exit or
// a failed sync while one is in flight leaves the record that was durable
// or the new one, each whole, never a mix: the copy that holds the old
// one is not written. A write torn within its block by a power loss does
// not verify, and the old record is read from its one copy. What an
// opening reports of the record it has made durable (C7): a second power
// loss finds the same, and the opening has written the torn copy again.

/// The record that was durable, and the one being set.
const OLD: &[u8] = b"view 3, durable";

const NEW: &[u8] = b"view 4, being set";

/// Where a crash falls in the write of a record.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Cut {
    /// `set_record` taken, its write submitted and not carried out.
    Asked,
    /// Its write landed, and the barrier's sync submitted and not
    /// carried out.
    Landed,
    /// The sync done on the disk, and not yet heard by the set.
    Synced,
    /// `RecordSet` reported.
    Reported,
}

/// A log whose record `OLD` is durable, on a disk of sectors of `sector`
/// bytes whose choices follow `seed`, with a `set_record` of `NEW` taken
/// as far as `cut`.
fn setting(seed: u64, sector: u32, cut: Cut) -> TestResult<(TestRig, Log)> {
    let mut rig = TestRig::on_disk(TestRig::sizes(), seed, sector)?;
    must(
        rig.call(|logs, io, x| logs.create(io, x, "/pool")),
        "create",
    )?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    let log = rig.add(7)?;
    must(
        rig.call(|logs, io, x| logs.set_record(io, x, log, OLD)),
        "set",
    )?;
    assert_eq!(rig.settle()?, vec![Event::RecordSet { log }]);
    let n = rig.submitted();
    must(
        rig.call(|logs, io, x| logs.set_record(io, x, log, NEW)),
        "set",
    )?;
    assert_eq!(rig.count(n, Kind::Write), 1, "the record's write");
    if cut == Cut::Asked {
        return Ok((rig, log));
    }
    // The write lands; the poll starts the barrier, a sync alone.
    rig.land_together()?;
    rig.call(|logs, io, x| logs.poll(io, x));
    assert_eq!(rig.count(n, Kind::Sync), 1, "the barrier's sync");
    if cut == Cut::Synced {
        // The sync is carried out; the set does not hear of it.
        let mut done = Completions::new(8);
        must(rig.io_mut().tick(true, &mut done), "tick")?;
        assert_eq!(rig.io().outstanding(), 0);
    }
    if cut == Cut::Reported {
        assert_eq!(rig.settle()?, vec![Event::RecordSet { log }]);
        assert_eq!(rig.logs().record(log), Ok(NEW));
    } else {
        assert_eq!(rig.logs().record(log), Ok(OLD), "not durable yet");
    }
    Ok((rig, log))
}

/// End the process: what it wrote stays, synced or not; what was in
/// flight had no effect.
fn exit(rig: &mut TestRig) {
    rig.io_mut().inner_mut().process_exit();
    rig.io_mut().lost();
    rig.call(|logs, _, x| logs.lost(x));
    rig.events_mut().clear();
}

/// Open the pool: the record its log is found with, and from how many
/// copies it was read.
fn found(rig: &mut TestRig) -> TestResult<(Vec<u8>, Copies)> {
    let events = rig.open(Policy::Report)?;
    assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
    let (log, report) = TestRig::opened(&events, 0)?;
    assert!(!report.held(), "{report:?}");
    let record = must(rig.logs().record(log), "the record")?.to_vec();
    Ok((record, report.record()))
}

/// What an opening reported is durable: the power lost again, the same
/// record is found, now from two copies; and so after a close.
fn kept_as_found(rig: &mut TestRig, record: &[u8]) -> TestResult {
    rig.power_loss();
    assert_eq!(found(rig)?, (record.to_vec(), Copies::Two), "after a loss");
    let events = rig.reopen(Policy::Report)?;
    let (log, report) = TestRig::opened(&events, 0)?;
    assert_eq!(report.record(), Copies::Two);
    assert_eq!(rig.logs().record(log), Ok(record));
    Ok(())
}

/// The outcomes of a power loss at `cut` over the first 32 seeds of a disk
/// of sectors of `sector` bytes, each held to what follows it.
fn after_power_losses(sector: u32, cut: Cut) -> TestResult<Vec<(Vec<u8>, Copies)>> {
    let mut seen = Vec::new();
    for seed in 1..=32 {
        let (mut rig, _) = setting(seed, sector, cut)?;
        rig.power_loss();
        let outcome = found(&mut rig)?;
        kept_as_found(&mut rig, &outcome.0)?;
        if !seen.contains(&outcome) {
            seen.push(outcome);
        }
    }
    Ok(seen)
}

#[test]
fn a_record_not_yet_written_is_the_old_one_after_a_power_loss() -> TestResult {
    for sector in [512, BLOCK] {
        let seen = after_power_losses(sector, Cut::Asked)?;
        assert_eq!(seen, vec![(OLD.to_vec(), Copies::Two)], "sector {sector}");
    }
    Ok(())
}

#[test]
fn a_record_written_and_not_synced_is_the_old_or_the_new_one_whole() -> TestResult {
    // A block is written whole or not at all: either record, from two
    // copies.
    let seen = after_power_losses(BLOCK, Cut::Landed)?;
    for outcome in [(NEW.to_vec(), Copies::Two), (OLD.to_vec(), Copies::Two)] {
        assert!(
            seen.contains(&outcome),
            "{outcome:?} over the seeds: {seen:?}"
        );
    }
    assert_eq!(seen.len(), 2, "nothing else: {seen:?}");
    // Sectors an eighth of the block: the copy being written may be torn,
    // and does not verify; the old record is read from its one copy.
    let torn = after_power_losses(512, Cut::Landed)?;
    let allowed = [
        (NEW.to_vec(), Copies::Two),
        (OLD.to_vec(), Copies::Two),
        (OLD.to_vec(), Copies::One),
    ];
    for outcome in &torn {
        assert!(allowed.contains(outcome), "{outcome:?}");
    }
    assert!(torn.contains(&(OLD.to_vec(), Copies::One)), "{torn:?}");
    Ok(())
}

#[test]
fn a_record_its_sync_covered_is_the_new_one_after_a_power_loss() -> TestResult {
    for cut in [Cut::Synced, Cut::Reported] {
        for sector in [512, BLOCK] {
            let seen = after_power_losses(sector, cut)?;
            assert_eq!(seen, vec![(NEW.to_vec(), Copies::Two)], "{cut:?}");
        }
    }
    Ok(())
}

#[test]
fn a_process_exit_keeps_a_record_whose_write_landed() -> TestResult {
    for (cut, record) in [
        (Cut::Asked, OLD),
        (Cut::Landed, NEW),
        (Cut::Synced, NEW),
        (Cut::Reported, NEW),
    ] {
        let (mut rig, _) = setting(11, 512, cut)?;
        exit(&mut rig);
        assert_eq!(found(&mut rig)?, (record.to_vec(), Copies::Two), "{cut:?}");
        kept_as_found(&mut rig, record)?;
    }
    Ok(())
}

/// A log whose record `OLD` is durable, and whose `set_record` of `NEW`
/// was written and its sync failed: the set is poisoned, and shows the
/// record its user was told is durable.
fn poisoned_while_setting(seed: u64) -> TestResult<TestRig> {
    let (mut rig, log) = setting(seed, 512, Cut::Asked)?;
    let always = DiskFaults::NONE.with_sync_fail(1_000_000);
    rig.io_mut().inner_mut().set_disk_faults(always);
    let events = rig.settle()?;
    let poisoned = events
        .iter()
        .any(|e| matches!(e, Event::Poisoned(WalError(WalErrorEnum::File(_)))));
    assert!(poisoned, "{events:?}");
    assert!(events.contains(&Event::Dropped { log }), "{events:?}");
    assert!(!events.contains(&Event::RecordSet { log }), "{events:?}");
    assert_eq!(rig.logs().record(log), Ok(OLD));
    rig.io_mut().inner_mut().set_disk_faults(DiskFaults::NONE);
    Ok(rig)
}

#[test]
fn a_record_under_a_failed_sync_poisons_the_set_and_is_found_whole() -> TestResult {
    // The set closed: its write completed and the sync failed, so it may
    // be read, not durable; opening makes durable what it reports.
    let mut rig = poisoned_while_setting(11)?;
    must(rig.call(|logs, io, x| logs.close(io, x)), "close")?;
    assert_eq!(rig.settle()?, vec![Event::Closed]);
    let (record, copies) = found(&mut rig)?;
    assert_eq!(copies, Copies::Two);
    if record != OLD && record != NEW {
        return Err(TestError::new(format!(
            "a record that was never set: {record:?}"
        )));
    }
    kept_as_found(&mut rig, &record)?;
    // The power lost after the failure in place of a close: either record
    // whole, or the old one from one copy if the write was torn.
    let allowed = [
        (NEW.to_vec(), Copies::Two),
        (OLD.to_vec(), Copies::Two),
        (OLD.to_vec(), Copies::One),
    ];
    for seed in 1..=16 {
        let mut lost = poisoned_while_setting(seed)?;
        lost.power_loss();
        let outcome = found(&mut lost)?;
        assert!(allowed.contains(&outcome), "seed {seed}: {outcome:?}");
        kept_as_found(&mut lost, &outcome.0)?;
    }
    Ok(())
}

// From `units/review/records.rs`:
// The review's findings on records: barrier numbers against a record's
// `born`, a read of a record copy that fails once, and a record lost in
// both copies.

/// R1: a log added to a slot found unreadable has an empty record, then
/// and at the next opening. The defect the reviewer suspected, barrier
/// numbers that do not go on above a record's `born`, this does not
/// reach: the table copy read holds a number above that `born`.
/// `numbers::barriers_go_on_above_a_records_born` loses both copies of
/// the table and brings a new log's `born` to the record's.
#[test]
#[expect(
    clippy::let_underscore_untyped,
    clippy::shadow_unrelated,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
fn r1_a_log_added_to_an_unreadable_slot_has_an_empty_record() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    assert_eq!(
        rig.call(|logs, io, x| logs.set_record(io, x, log, b"old")),
        Ok(())
    );
    let ev = rig.settle()?;
    assert!(ev.contains(&Event::RecordSet { log }), "{ev:?}");
    let _ = close_settled(&mut rig)?;
    // table copy 1 is block 69 (4 side blocks + 64 chunk blocks + header copy 1)
    must(
        rig.io_mut()
            .inner_mut()
            .corrupt_medium_bit("/pool", 69 * u64::from(BLOCK) + 200, 3),
        "bit",
    )?;
    let events = rig.open(Policy::Report)?;
    eprintln!("R1 open: {events:?}");
    assert!(
        events.contains(&Event::Unreadable { slot: 0 }),
        "{events:?}"
    );
    let fresh = rig.add(9)?;
    assert_eq!(fresh.slot(), 0);
    assert_eq!(rig.logs().record(fresh), Ok(&b""[..]));
    let events = rig.reopen(Policy::Report)?;
    let (again, report) = TestRig::opened(&events, 0)?;
    eprintln!(
        "R1 reopen: {report:?} record={:?}",
        rig.logs().record(again)
    );
    assert_eq!(
        rig.logs().record(again),
        Ok(&b""[..]),
        "a new log shows an earlier log's record"
    );
    Ok(())
}

/// R7: both record copies unreadable: the area is what the staging buffer still held.
#[test]
#[expect(
    clippy::let_underscore_untyped,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
fn r7_no_record_copy_and_a_stale_area() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    for area in [&b"one"[..], &b"two"[..]] {
        assert_eq!(
            rig.call(|logs, io, x| logs.set_record(io, x, log, area)),
            Ok(())
        );
        let _ = rig.settle()?;
    }
    let _ = close_settled(&mut rig)?;
    for block in [2u64, 70] {
        must(
            rig.io_mut()
                .inner_mut()
                .corrupt_medium_bit("/pool", block * u64::from(BLOCK) + 100, 5),
            "a bit",
        )?;
    }
    let events = rig.open(Policy::Report)?;
    let (l, report) = TestRig::opened(&events, 0)?;
    eprintln!(
        "R7: {report:?} record={:?}",
        rig.logs().record(l).map(|b| b.to_vec())
    );
    assert_eq!(report.record(), Copies::None);
    assert_eq!(
        rig.logs().record(l),
        Ok(&b""[..]),
        "record: None, with the area empty"
    );
    Ok(())
}

// From `units/review/unread.rs`:
// The review's findings on a record or a table block neither of whose
// copies an opening could read (C7, C8): the bytes on the disk may still
// be whole, and an older copy must not win at a later opening over what
// the set wrote since.

/// A log whose record was set twice, "one" into copy 1 and "two" into
/// copy 0, which then holds the higher number; closed.
#[expect(
    clippy::let_underscore_untyped,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
fn two_records() -> TestResult<TestRig> {
    let (mut rig, log) = TestRig::with_log()?;
    for area in [&b"one"[..], &b"two"[..]] {
        must(
            rig.call(|logs, io, x| logs.set_record(io, x, log, area)),
            "set",
        )?;
        assert!(rig.settle()?.contains(&Event::RecordSet { log }));
    }
    let _ = close_settled(&mut rig)?;
    Ok(rig)
}

/// A record set after an opening that read neither copy is the record
/// every later opening finds: `RecordSet` said it was durable (C8).
#[test]
#[expect(
    clippy::shadow_unrelated,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
fn a_record_set_after_neither_copy_was_read_is_kept() -> TestResult {
    // Slot 0's record: block 2 (copy 0) and block 70 (copy 1).
    let (mut rig, events) = opened_unread(two_records, &[2, 70])?;
    let (log, report) = TestRig::opened(&events, 0)?;
    assert_eq!(report.record(), Copies::None, "{report:?}");
    must(
        rig.call(|logs, io, x| logs.set_record(io, x, log, b"new")),
        "set",
    )?;
    assert!(rig.settle()?.contains(&Event::RecordSet { log }));
    let events = rig.reopen(Policy::Report)?;
    let (log, report) = TestRig::opened(&events, 0)?;
    assert_eq!(report.record(), Copies::Two, "{report:?}");
    assert_eq!(rig.logs().record(log), Ok(&b"new"[..]));
    Ok(())
}
