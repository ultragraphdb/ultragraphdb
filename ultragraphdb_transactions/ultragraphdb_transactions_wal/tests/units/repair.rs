// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Repairs and holds (contract C7): a held log repaired from a copy of
//! what it lost, the walk going on from it; an entry that cannot be the
//! lost one refused; a corrupt entry of an open log repaired in place; a
//! hold for a table block surviving the block's rewriting.

use super::probe::{ENTRY_AT, forge, newest_table, repair_with, unconfirmed};
use super::rig::{BLOCK, Rig, opened};
use longshore_common::io::Io;
use longshore_file::check::{fail, must};
use ultragraphdb_transactions_wal::{
    Copies, Event, Format, Log, Plain, Policy, RefusedError, WalError,
};

/// The `sum` of op `op` of `log`, read from the pool.
fn sum_of(rig: &mut Rig, log: Log, op: u64) -> u128 {
    let extent = match rig.x.take() {
        Some(e) => e,
        None => fail(format_args!("no extent left to read into")),
    };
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
    let _: bool = must(rig.x.release(extent), "release");
    sum
}

/// A pool whose log holds ops 1 to 5 of 100 bytes, each filled with its
/// op, closed; op `lost` then damaged on the disk.
fn damaged(lost: u64) -> (Rig, Log) {
    let (mut rig, log) = Rig::with_log();
    for fill in 1..=5 {
        let _: u64 = rig.append(log, 100, fill);
    }
    let _: Vec<Event> = rig.settle();
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    let _: Vec<Event> = rig.settle();
    // The log's first chunk is the pool's first; an entry a block.
    let at = (4 + lost - 1) * u64::from(BLOCK) + 90;
    must(
        rig.io.inner_mut().corrupt_medium_bit("/pool", at, 2),
        "a bit",
    );
    (rig, log)
}

#[test]
fn a_held_log_is_repaired_and_the_walk_goes_on_over_what_is_intact() {
    let (mut rig, log) = damaged(3);
    let events = rig.open(Policy::Report);
    let (held, report) = opened(&events, log.slot());
    assert_eq!((report.prefix(), report.missing()), (2, Some((3, 5))));
    let parent = sum_of(&mut rig, held, 2);
    // Not the next op: refused.
    let (wrong, spans) = rig.sealed(100, 4, 4, parent);
    assert_eq!(
        rig.logs.repair(&mut rig.io, &mut rig.x, held, &spans),
        Err(RefusedError::chain())
    );
    let _: bool = must(rig.x.release(wrong), "release");
    // The entry a peer holds: op 3 as it was sealed.
    let (extent, same) = rig.sealed(100, 3, 3, parent);
    assert_eq!(
        rig.logs.repair(&mut rig.io, &mut rig.x, held, &same),
        Ok(())
    );
    let _: bool = must(rig.x.release(extent), "release");
    // Ops 4 and 5 are intact beyond it: the prefix reaches the target,
    // and the hold ends.
    assert_eq!(
        rig.settle(),
        vec![Event::Repaired {
            log: held,
            prefix: 5
        }]
    );
    assert_eq!(rig.append(held, 100, 6), 6);
    let _: Vec<Event> = rig.settle();
    let next = rig.reopen(Policy::Report);
    let (_, whole) = opened(&next, log.slot());
    assert_eq!((whole.prefix(), whole.held()), (6, false));
}

#[test]
fn an_entry_that_cannot_be_the_lost_one_is_refused_at_the_tables_end() {
    let (mut rig, log) = damaged(5);
    let events = rig.open(Policy::Report);
    let (held, report) = opened(&events, log.slot());
    assert_eq!((report.prefix(), report.missing()), (4, Some((5, 5))));
    let parent = sum_of(&mut rig, held, 4);
    // Op 5 with other bytes chains to op 4, and is not the op 5 the table
    // names by its checksum.
    let (other, spans) = rig.sealed(100, 9, 5, parent);
    assert_eq!(
        rig.logs.repair(&mut rig.io, &mut rig.x, held, &spans),
        Err(RefusedError::chain())
    );
    let _: bool = must(rig.x.release(other), "release");
    let (extent, same) = rig.sealed(100, 5, 5, parent);
    assert_eq!(
        rig.logs.repair(&mut rig.io, &mut rig.x, held, &same),
        Ok(())
    );
    let _: bool = must(rig.x.release(extent), "release");
    assert_eq!(
        rig.settle(),
        vec![Event::Repaired {
            log: held,
            prefix: 5
        }]
    );
}

#[test]
fn a_repair_holds_across_a_power_loss() {
    let (mut rig, log) = damaged(2);
    let events = rig.open(Policy::Report);
    let (held, _) = opened(&events, log.slot());
    let parent = sum_of(&mut rig, held, 1);
    let (extent, same) = rig.sealed(100, 2, 2, parent);
    assert_eq!(
        rig.logs.repair(&mut rig.io, &mut rig.x, held, &same),
        Ok(())
    );
    let _: bool = must(rig.x.release(extent), "release");
    assert_eq!(
        rig.settle(),
        vec![Event::Repaired {
            log: held,
            prefix: 5
        }]
    );
    rig.power_loss();
    let next = rig.open(Policy::Report);
    let (_, whole) = opened(&next, log.slot());
    assert_eq!((whole.prefix(), whole.held()), (5, false));
}

#[test]
fn a_corrupt_entry_of_an_open_log_is_repaired_in_place() {
    let (mut rig, log) = Rig::with_log();
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 100, fill);
    }
    let _: Vec<Event> = rig.settle();
    let parent = sum_of(&mut rig, log, 1);
    let at = 5 * u64::from(BLOCK) + 90;
    must(
        rig.io.inner_mut().corrupt_medium_bit("/pool", at, 2),
        "a bit",
    );
    let extent = match rig.x.take() {
        Some(e) => e,
        None => fail(format_args!("no extent")),
    };
    must(
        rig.logs
            .read(&mut rig.io, &mut rig.x, log, 2, (extent, 0, BLOCK)),
        "read",
    );
    let corrupt = Event::Read {
        log,
        op: 2,
        result: Err(WalError::corrupt(2)),
    };
    assert_eq!(rig.settle(), vec![corrupt]);
    let _: bool = must(rig.x.release(extent), "release");
    // Another entry for the op is not the one the log holds.
    let (other, spans) = rig.sealed(100, 9, 2, parent);
    assert_eq!(
        rig.logs.repair(&mut rig.io, &mut rig.x, log, &spans),
        Err(RefusedError::chain())
    );
    let _: bool = must(rig.x.release(other), "release");
    let (copy, same) = rig.sealed(100, 2, 2, parent);
    assert_eq!(rig.logs.repair(&mut rig.io, &mut rig.x, log, &same), Ok(()));
    let _: bool = must(rig.x.release(copy), "release");
    // The log takes appends while its entry is repaired.
    assert_eq!(rig.append(log, 100, 4), 4);
    let events = rig.settle();
    assert!(
        events.contains(&Event::Repaired { log, prefix: 2 }),
        "{events:?}"
    );
    assert!(
        events.contains(&Event::Flushed { log, op: 4 }),
        "{events:?}"
    );
    let _: u128 = sum_of(&mut rig, log, 2);
    let next = rig.reopen(Policy::Report);
    let (_, whole) = opened(&next, log.slot());
    assert_eq!((whole.prefix(), whole.held()), (4, false));
}

#[test]
fn a_hold_for_a_table_block_survives_the_blocks_rewriting() {
    let (mut rig, a) = Rig::with_log();
    let b = rig.add(8);
    let _: u64 = rig.append(a, 100, 1);
    let _: u64 = rig.append(b, 100, 1);
    let _: Vec<Event> = rig.settle();
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    let _: Vec<Event> = rig.settle();
    // Copy 0 of the one table block is the pool's second block.
    must(
        rig.io
            .inner_mut()
            .corrupt_medium_bit("/pool", u64::from(BLOCK) + 200, 5),
        "a bit",
    );
    let events = rig.open(Policy::Report);
    let (held_a, report_a) = opened(&events, a.slot());
    let (held_b, report_b) = opened(&events, b.slot());
    for report in [report_a, report_b] {
        assert!(report.held(), "{report:?}");
        assert_eq!(report.table(), Copies::One);
        assert_eq!(
            (report.prefix(), report.missing(), report.unjudged()),
            (1, None, None)
        );
    }
    // One of them is resolved by its user: a barrier writes the block.
    assert_eq!(
        rig.logs.truncate(&mut rig.io, &mut rig.x, held_b, 1),
        Ok(())
    );
    // The copy read shows its entry as the target alone: accepted at its
    // prefix, the log reports it flushed.
    let flushed = Event::Flushed { log: held_b, op: 1 };
    let resolved = vec![Event::Truncated { log: held_b }, flushed];
    assert_eq!(rig.settle(), resolved);
    let (extent, spans) = rig.entry(100, 2);
    let refused = rig.logs.append(&mut rig.io, &mut rig.x, held_a, &spans);
    assert_eq!(refused, Err(RefusedError::held()));
    assert_eq!(
        rig.logs.append(&mut rig.io, &mut rig.x, held_b, &spans),
        Ok(2)
    );
    let _: bool = must(rig.x.release(extent), "release");
    let _: Vec<Event> = rig.settle();
    // Both copies of the block verify now; the other log is held still.
    let next = rig.reopen(Policy::Report);
    let (_, still) = opened(&next, a.slot());
    assert!(still.held(), "{still:?}");
    assert_eq!(still.table(), Copies::Two);
    let (_, free) = opened(&next, b.slot());
    assert_eq!((free.held(), free.prefix()), (false, 2));
}

/// A set with one log of one flushed entry, closed, and a bit flipped in
/// copy `copy` of its table block: the log is found held through the
/// other copy.
fn held_through_one_copy(copy: u64) -> (Rig, Log, ultragraphdb_transactions_wal::Report) {
    let (mut rig, log) = Rig::with_log();
    let _: u64 = rig.append(log, 100, 1);
    let _: Vec<Event> = rig.settle();
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    let _: Vec<Event> = rig.settle();
    // The table's one block is the second block of each copy of the
    // pool's own blocks, which lie on either side of the chunks.
    let chunks = 8 * u64::from(super::rig::CHUNK_BLOCKS) * u64::from(BLOCK);
    let side = (rig.config.pool_bytes() - chunks) / 2;
    let at = copy * (side + chunks) + u64::from(BLOCK) + 200;
    must(
        rig.io.inner_mut().corrupt_medium_bit("/pool", at, 5),
        "a bit",
    );
    let events = rig.open(Policy::Report);
    let (held, report) = opened(&events, log.slot());
    assert!(report.held() && report.table() == Copies::One, "{report:?}");
    (rig, held, report)
}

#[test]
fn a_held_log_truncated_above_its_tables_flushed_is_flushed_to_its_end() {
    // One copy of the block shows the entry flushed, the one a barrier
    // wrote before it shows it as its target alone: whichever is lost,
    // the log its user accepts at its prefix reports that prefix flushed.
    let mut below = 0;
    for copy in 0..2 {
        let (mut rig, log, report) = held_through_one_copy(copy);
        assert_eq!((report.prefix(), report.target()), (1, 1), "{report:?}");
        below += u32::from(report.flushed() < report.prefix());
        assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, log, 1), Ok(()));
        let events = rig.settle();
        assert!(events.contains(&Event::Truncated { log }), "{events:?}");
        assert_eq!(rig.logs.flushed(log), Ok(1), "copy {copy}: {events:?}");
        let reported = events.contains(&Event::Flushed { log, op: 1 });
        assert_eq!(reported, report.flushed() < 1, "copy {copy}: {events:?}");
    }
    assert_eq!(below, 1, "one copy shows the entry as its target alone");
}

// C7: a repair at `t` is the entry the table names by its `sum` and by its
// place: with the right `sum`, one that would end elsewhere is refused.
#[test]
fn a_repair_at_the_target_that_would_end_elsewhere_is_refused() {
    let (mut rig, log) = unconfirmed(4, 1);
    rig.power_loss();
    // `t`'s place, block 5 of the first chunk, made block 6: op 5 ends
    // where the table no longer says it does.
    let newest = newest_table(&rig);
    forge(&mut rig, newest, &[(ENTRY_AT + 112, 0x03)]);
    let events = rig.open(Policy::Report);
    let (held, report) = opened(&events, log.slot());
    assert!(report.held(), "{report:?}");
    assert_eq!((report.prefix(), report.flushed()), (4, 4), "{report:?}");
    assert_eq!(report.unjudged(), Some((5, 5)), "{report:?}");
    let parent = sum_of(&mut rig, held, 4);
    // Op 5 as it was appended: its `sum` is `t`'s.
    let same = repair_with(&mut rig, held, (100, 5), 5, parent);
    assert_eq!(same, Err(RefusedError::chain()));
}
