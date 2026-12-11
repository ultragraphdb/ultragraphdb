// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Holds (contract C7, C13): what holds a log besides a short prefix, what
//! a held log's entry in the table is while it is held and once it is
//! removed, and the table block opening writes over a copy it could not
//! read.

use super::probe::{
    TABLE_AT, block_of, close, closed, entry_written, fill, flip, newest_table, try_append,
    unconfirmed,
};
use super::rig::{BLOCK, Rig, limits, opened, sizes};
use longshore_common::sim::PlacedFault;
use longshore_file::check::{Kind, must};
use ultragraphdb_transactions_wal::{
    Copies, Event, Extents, LogClass, Logs, Policy, RefusedError, WalConfig, WalSizes,
};

// C7: opening writes a table block over the copy of it that did not verify.
#[test]
fn a_table_block_read_from_one_copy_is_written_over_the_other_by_opening() {
    let mut rig = Rig::new(sizes());
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    close(&mut rig);
    flip(&mut rig, TABLE_AT[0], 200, 5);
    // The copy lost may have held a log added since: no slot is vouched
    // for. No entry of the block changes, and the block is written.
    let events = rig.open(Policy::Report);
    let lost = [0, 1].map(|slot| Event::Unreadable { slot });
    assert_eq!(events, vec![lost[0], lost[1], Event::Ready]);
    assert_eq!(rig.reopen(Policy::Report), vec![Event::Ready]);
}

// C7, W12: so it does where every log of the block bears its mark already.
#[test]
fn a_marked_logs_table_block_is_written_over_a_copy_lost_since() {
    let (mut rig, log) = closed(1);
    flip(&mut rig, TABLE_AT[0], 200, 5);
    let events = rig.open(Policy::Report);
    let (_, report) = opened(&events, log.slot());
    assert!(report.held() && report.table() == Copies::One, "{report:?}");
    close(&mut rig);
    // The copy that bears the mark is the one written last: the other is
    // lost now.
    let older = TABLE_AT[usize::from(newest_table(&rig) == TABLE_AT[0])];
    flip(&mut rig, older, 200, 5);
    let again = rig.open(Policy::Report);
    let (_, marked) = opened(&again, log.slot());
    assert!(marked.held() && marked.table() == Copies::One, "{marked:?}");
    let next = rig.reopen(Policy::Report);
    let (_, still) = opened(&next, log.slot());
    assert!(still.held(), "{still:?}");
    assert_eq!(still.table(), Copies::Two, "{still:?}");
}

/// The set of `rig` anew, planned with durable writes: for a pool that a
/// set with group syncs wrote.
fn with_durable_writes(rig: &mut Rig) {
    let durable = sizes().with_durable_writes(true);
    let (limits, config) = must(WalConfig::plan(limits(), durable), "the plan");
    let mut x = Extents::new(limits.aligned(0), limits.aligned_buffers());
    rig.logs = must(Logs::new(config, &limits, &mut x), "the set");
    rig.x = x;
    rig.config = config;
}

// C7: a held log's table entry stays as it was read, but for the mark.
#[test]
fn a_held_logs_entry_stays_as_it_was_read_under_durable_writes() {
    let (mut rig, log) = unconfirmed(0, 1);
    flip(&mut rig, block_of(1), 70, 0);
    rig.power_loss();
    // A set that writes every entry with `flushed` at its target.
    with_durable_writes(&mut rig);
    let events = rig.open(Policy::Report);
    let (_, report) = opened(&events, log.slot());
    assert!(report.held(), "{report:?}");
    assert_eq!((report.flushed(), report.target()), (0, 1));
    assert_eq!((report.missing(), report.unjudged()), (None, Some((1, 1))));
    // The marking barrier wrote the entry: its op is unjudged still, not
    // one the table shows flushed and the disk lost.
    for policy in [Policy::Report, Policy::Alone] {
        let next = rig.reopen(policy);
        let (_, again) = opened(&next, log.slot());
        assert_eq!((again.flushed(), again.target()), (0, 1), "{again:?}");
        assert_eq!((again.missing(), again.unjudged()), (None, Some((1, 1))));
        assert_eq!(again.held(), policy == Policy::Report, "{again:?}");
    }
}

// C13: a log with ops missing below `F` stays held under `Policy::Alone`.
#[test]
fn a_log_alone_with_ops_missing_stays_held() {
    let (mut rig, log) = closed(5);
    flip(&mut rig, block_of(3), 90, 2);
    for round in 0..2 {
        let events = rig.open(Policy::Alone);
        let (held, report) = opened(&events, log.slot());
        assert!(report.held(), "round {round}: {report:?}");
        assert_eq!((report.prefix(), report.target()), (2, 5), "{report:?}");
        assert_eq!(
            (report.missing(), report.corrupt()),
            (Some((3, 5)), Some(3))
        );
        assert_eq!(try_append(&mut rig, held, 9), Err(RefusedError::held()));
        close(&mut rig);
    }
    let events = rig.open(Policy::Alone);
    let (held, _) = opened(&events, log.slot());
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, held, 2), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Truncated { log: held }]);
    assert_eq!(try_append(&mut rig, held, 9), Ok(3));
}

// C7: two logs found with one identity are held, as for a chunk named twice.
#[test]
fn two_logs_found_with_one_identity_are_both_held() {
    // A class a table block, a log a class.
    let class = LogClass::new(1, 2 * BLOCK, 6 * u64::from(BLOCK));
    let two = WalSizes::new(8 * u64::from(BLOCK), 4)
        .with_class(class)
        .with_class(class);
    let mut rig = Rig::new(two);
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    let a = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 7), "add");
    assert_eq!(rig.settle(), vec![Event::Added { log: a }]);
    fill(&mut rig, a, 1);
    // The table block that removes the log is lost in silence.
    let lost = rig.submitted();
    rig.io
        .inner_mut()
        .place_disk_fault(lost + 1, PlacedFault::LostSilent);
    assert_eq!(rig.logs.remove(&mut rig.io, &mut rig.x, a), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Removed { log: a }]);
    assert_eq!(rig.io.at(lost).map(|s| s.describe().0), Some(Kind::Write));
    // Its identity is free for a log of the other class, which owns no
    // chunk: no chunk is named twice.
    let b = must(rig.logs.add(&mut rig.io, &mut rig.x, 1, 7), "add");
    assert_eq!(rig.settle(), vec![Event::Added { log: b }]);
    let events = rig.reopen(Policy::Report);
    for (slot, prefix) in [(a.slot(), 1), (b.slot(), 0)] {
        let (held, report) = opened(&events, slot);
        assert!(report.held() && report.conflict(), "{slot}: {report:?}");
        assert_eq!((report.prefix(), report.table()), (prefix, Copies::Two));
        assert_eq!(try_append(&mut rig, held, 9), Err(RefusedError::held()));
    }
}

// Layouts, C10: a slot that holds no log is all zero, its held log's mark gone.
#[test]
fn the_entry_of_a_slot_whose_held_log_was_removed_is_all_zero() {
    let (mut rig, a) = Rig::with_log();
    let b = rig.add(8);
    for op in 1..=4 {
        let _: u64 = rig.append(a, 100, op);
        let _: u64 = rig.append(b, 100, op);
    }
    let _: Vec<Event> = rig.settle();
    close(&mut rig);
    flip(&mut rig, block_of(3), 80, 1);
    let events = rig.open(Policy::Report);
    let (held, report) = opened(&events, a.slot());
    assert!(report.held() && report.prefix() == 2, "{report:?}");
    assert_eq!(rig.logs.remove(&mut rig.io, &mut rig.x, held), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Removed { log: held }]);
    // A barrier of the log beside it writes the block both lie in.
    let from = rig.submitted();
    let (other, _) = opened(&events, b.slot());
    assert_eq!(try_append(&mut rig, other, 5), Ok(5));
    let flushed = rig.settle();
    let wanted = Event::Flushed { log: other, op: 5 };
    assert!(flushed.contains(&wanted), "{flushed:?}");
    let entry = entry_written(&mut rig, from, a.slot());
    assert!(entry.iter().all(|byte| *byte == 0), "{entry:?}");
    let beside = entry_written(&mut rig, from, b.slot());
    assert_eq!(beside[..4], [1, 0, 0, 0], "the log beside it is there");
}

// C7, W12: a log marked only for missing ops, and found whole to its
// target, opens: the first reading was at fault.
#[test]
fn a_log_marked_short_and_found_whole_opens() {
    let (mut rig, log) = closed(3);
    flip(&mut rig, block_of(2), 90, 2);
    let first = rig.open(Policy::Report);
    let (_, held) = opened(&first, log.slot());
    assert!(held.held(), "{held:?}");
    assert_eq!(held.prefix(), 1, "{held:?}");
    close(&mut rig);
    // The bit flipped back: the entry is whole again.
    flip(&mut rig, block_of(2), 90, 2);
    let again = rig.open(Policy::Report);
    let (_, whole) = opened(&again, log.slot());
    assert_eq!((whole.held(), whole.prefix()), (false, 3), "{whole:?}");
}

// C7, C10: a held log is given up by a reset only at or above its target,
// and takes no trim.
#[test]
fn a_held_log_is_reset_only_from_its_target_and_not_trimmed() {
    let (mut rig, log) = closed(5);
    flip(&mut rig, block_of(3), 90, 2);
    let events = rig.open(Policy::Report);
    let (held, report) = opened(&events, log.slot());
    assert!(report.held(), "{report:?}");
    assert_eq!((report.prefix(), report.target()), (2, 5), "{report:?}");
    let trim = rig.logs.trim(&mut rig.io, &mut rig.x, held, 1);
    assert_eq!(trim, Err(RefusedError::held()));
    for after in [2, 4] {
        let reset = rig.logs.reset(&mut rig.io, &mut rig.x, held, after, 0);
        assert_eq!(reset, Err(RefusedError::range()), "after {after}");
    }
    let reset = rig.logs.reset(&mut rig.io, &mut rig.x, held, 5, 0);
    assert_eq!(reset, Ok(()));
    assert_eq!(rig.settle(), vec![Event::Reset { log: held }]);
    assert_eq!(try_append(&mut rig, held, 9), Ok(6));
}
