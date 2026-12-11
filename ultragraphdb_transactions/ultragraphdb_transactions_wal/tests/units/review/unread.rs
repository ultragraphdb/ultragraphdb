// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The review's findings on a record or a table block neither of whose
//! copies an opening could read (C7, C8): the bytes on the disk may still
//! be whole, and an older copy must not win at a later opening over what
//! the set wrote since.

use super::super::rig::{BLOCK, Rig, opened};
use super::close;
use longshore_common::sim::PlacedFault;
use longshore_file::check::{Kind, fail, must};
use ultragraphdb_transactions_wal::{Copies, Event, Log, Policy};

/// A pool made by `setup`, closed, then opened with every read of the
/// blocks `blocks` failing; what that opening reported. Each failed read
/// is read once more, so the faults are found one run at a time on a
/// pool made again the same way.
fn opened_unread(setup: fn() -> Rig, blocks: &[u64]) -> (Rig, Vec<Event>) {
    let mut failing: Vec<u64> = Vec::new();
    for _ in 0..16 {
        let mut rig = setup();
        let n = rig.io.submitted();
        for &rel in &failing {
            rig.io
                .inner_mut()
                .place_disk_fault(n + rel + 1, PlacedFault::Fail);
        }
        let events = rig.open(Policy::Report);
        let next = rig.io.since(n).find(|s| {
            let (kind, _, off) = s.describe();
            let rel = s.number() - n;
            kind == Kind::Read
                && !failing.contains(&rel)
                && off.is_some_and(|o| blocks.contains(&(o / u64::from(BLOCK))))
        });
        match next {
            Some(s) => failing.push(s.number() - n),
            None => {
                assert!(failing.len() >= 2 * blocks.len(), "{failing:?}");
                return (rig, events);
            }
        }
    }
    fail(format_args!("the reads of {blocks:?} were not all failed"))
}

/// A log whose record was set twice, "one" into copy 1 and "two" into
/// copy 0, which then holds the higher number; closed.
fn two_records() -> Rig {
    let (mut rig, log) = Rig::with_log();
    for area in [&b"one"[..], &b"two"[..]] {
        must(
            rig.logs.set_record(&mut rig.io, &mut rig.x, log, area),
            "set",
        );
        assert!(rig.settle().contains(&Event::RecordSet { log }));
    }
    let _ = close(&mut rig);
    rig
}

/// A record set after an opening that read neither copy is the record
/// every later opening finds: `RecordSet` said it was durable (C8).
#[test]
fn a_record_set_after_neither_copy_was_read_is_kept() {
    // Slot 0's record: block 2 (copy 0) and block 70 (copy 1).
    let (mut rig, events) = opened_unread(two_records, &[2, 70]);
    let (log, report) = opened(&events, 0);
    assert_eq!(report.record(), Copies::None, "{report:?}");
    must(
        rig.logs.set_record(&mut rig.io, &mut rig.x, log, b"new"),
        "set",
    );
    assert!(rig.settle().contains(&Event::RecordSet { log }));
    let events = rig.reopen(Policy::Report);
    let (log, report) = opened(&events, 0);
    assert_eq!(report.record(), Copies::Two, "{report:?}");
    assert_eq!(rig.logs.record(log), Ok(&b"new"[..]));
}

/// A log of identity 7 with entries appended, so that both copies of its
/// table block hold numbers above its `born`; closed.
fn appended() -> Rig {
    let (mut rig, log): (Rig, Log) = Rig::with_log();
    for fill in 1..=4 {
        let _ = rig.append(log, 2 * BLOCK, fill);
        let _ = rig.settle();
    }
    let _ = close(&mut rig);
    rig
}

/// A table block neither of whose copies an opening read is written in
/// both by the barrier that heals it: a later opening finds the slot as
/// the set wrote it, empty, and not the log an older copy still names.
#[test]
fn a_table_block_healed_after_neither_copy_was_read_is_the_one_found() {
    // The table block: block 1 (copy 0) and block 69 (copy 1).
    let (mut rig, events) = opened_unread(appended, &[1, 69]);
    assert!(
        events.contains(&Event::Unreadable { slot: 0 }),
        "{events:?}"
    );
    let events = rig.reopen(Policy::Report);
    let found = events
        .iter()
        .any(|e| matches!(e, Event::Opened { log, .. } if log.slot() == 0));
    assert!(!found, "{events:?}");
    assert!(
        !events.contains(&Event::Unreadable { slot: 0 }),
        "{events:?}"
    );
}
