// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The tests of repairing a log (`src/types/logs/logs_repair.rs`, contract C7).

use crate::utils_test::must::must;
use crate::utils_test::probe::{
    ENTRY_AT, TABLE_AT, block_of, close, closed, fill, flip, forge, mark_written, newest_table,
    repair_with, rewritten, try_append, unconfirmed, with_wide_log, written,
};
use crate::utils_test::review::close_settled;
use longshore_common::io::Io;
use longshore_common::sim::DiskFaults;
use longshore_file::check::Kind;
use ultragraphdb_tool_bdd::{Context, TestError, TestResult};
use ultragraphdb_transactions_wal::{
    Copies, Event, Format, Log, Plain, Policy, RefusedError, TestRig, WalError,
};

/// Bytes of a block of the rig's pool.
const BLOCK: u32 = TestRig::BLOCK;

// From `units/marks.rs`:
// Marks and repairs (contract C7): the mark a repair of an open log is
// written under, the prefix a mark keeps when its log is found held
// again, the room the table gives a held log's repair, and the hold a
// last repair does not end.

/// The mark `repairing` of an entry of the table.
const REPAIRING: u32 = 8;

// C7: an open log's repair is written under the mark `repairing`.
#[test]
fn an_opening_writes_again_what_a_repair_of_an_open_log_was_writing() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    fill(&mut rig, log, 3)?;
    let parent = sum_of(&mut rig, log, 1)?;
    let from = rig.submitted();
    assert_eq!(repair_with(&mut rig, log, (100, 2), 2, parent)?, Ok(()));
    // The mark's barrier completes, and the entry's write is submitted.
    for _ in 0..20 {
        if written(&rig, from, Kind::WriteSpans).is_empty() {
            rig.turn()?;
        }
    }
    assert_eq!(written(&rig, from, Kind::WriteSpans), vec![block_of(2)]);
    assert_eq!(rig.count(from, Kind::Sync), 1);
    assert_eq!(mark_written(&mut rig, from, log.slot())?, (REPAIRING, 1));
    rig.power_loss();
    let opening = rig.submitted();
    let events = rig.open(Policy::Report)?;
    let (_, report) = TestRig::opened(&events, log.slot())?;
    assert_eq!((report.held(), report.prefix()), (false, 3), "{report:?}");
    // Its table shows op 3 flushed, and ops 2 and 3 are written all the
    // same: the sync that would have covered the repair never ran.
    assert_eq!(rewritten(&rig, opening), vec![block_of(2), block_of(3)]);
    assert_eq!(mark_written(&mut rig, opening, log.slot())?, (0, 0));
    let next = rig.submitted();
    let _: Vec<Event> = rig.reopen(Policy::Report)?;
    assert_eq!(rewritten(&rig, next), Vec::<u64>::new());
    Ok(())
}

// C7, W6: a repair that would end beyond its chunk's `used` is refused.
#[test]
fn a_repair_that_would_end_beyond_its_chunks_used_blocks_is_refused() -> TestResult {
    // Eight entries of a block fill the first chunk; op 9 opens the next.
    let (mut rig, log) = closed(9)?;
    flip(&mut rig, block_of(8), 90, 2)?;
    let events = rig.open(Policy::Report)?;
    let (held, report) = TestRig::opened(&events, log.slot())?;
    assert_eq!((report.prefix(), report.missing()), (7, Some((8, 9))));
    let parent = sum_of(&mut rig, held, 7)?;
    // An op 8 of two blocks chains to op 7, and its chunk has one left.
    let from = rig.submitted();
    let wide = (BLOCK + 100, 8);
    assert_eq!(
        repair_with(&mut rig, held, wide, 8, parent)?,
        Err(RefusedError::chain())
    );
    assert_eq!(rig.submitted(), from, "nothing is written of it");
    assert_eq!(repair_with(&mut rig, held, (100, 8), 8, parent)?, Ok(()));
    let repaired = Event::Repaired {
        log: held,
        prefix: 9,
    };
    assert_eq!(rig.settle()?, vec![repaired]);
    Ok(())
}

// C7, W6: a repair that would end beyond `t`'s place is refused.
#[test]
fn a_repair_that_would_end_beyond_the_targets_place_is_refused() -> TestResult {
    // An entry of three blocks is too large for the two before the
    // target's place, and is not op `t`.
    let (mut rig, log) = with_wide_log()?;
    fill(&mut rig, log, 5)?;
    close(&mut rig)?;
    flip(&mut rig, block_of(4), 90, 2)?;
    let events = rig.open(Policy::Report)?;
    let (held, report) = TestRig::opened(&events, log.slot())?;
    assert_eq!((report.prefix(), report.missing()), (3, Some((4, 5))));
    let parent = sum_of(&mut rig, held, 3)?;
    let from = rig.submitted();
    let wide = (2 * BLOCK + 100, 4);
    assert_eq!(
        repair_with(&mut rig, held, wide, 4, parent)?,
        Err(RefusedError::chain())
    );
    assert_eq!(rig.submitted(), from, "nothing is written of it");
    assert_eq!(repair_with(&mut rig, held, (100, 4), 4, parent)?, Ok(()));
    let repaired = Event::Repaired {
        log: held,
        prefix: 5,
    };
    assert_eq!(rig.settle()?, vec![repaired]);
    Ok(())
}

// C7, W12: its last repair does not open a log held for its table block.
#[test]
fn the_last_repair_of_a_log_held_for_its_table_block_too_leaves_it_held() -> TestResult {
    for copy in TABLE_AT {
        let (mut rig, log) = closed(5)?;
        flip(&mut rig, block_of(3), 90, 2)?;
        flip(&mut rig, copy, 200, 5)?;
        let events = rig.open(Policy::Report)?;
        let (held, report) = TestRig::opened(&events, log.slot())?;
        assert!(report.held() && report.table() == Copies::One, "{report:?}");
        assert_eq!((report.prefix(), report.target()), (2, 5), "{report:?}");
        let parent = sum_of(&mut rig, held, 2)?;
        assert_eq!(repair_with(&mut rig, held, (100, 3), 3, parent)?, Ok(()));
        let repaired = Event::Repaired {
            log: held,
            prefix: 5,
        };
        assert_eq!(rig.settle()?, vec![repaired]);
        // Whole to its target, and held: the copy of its table block that
        // was read may be the older.
        assert_eq!(try_append(&mut rig, held, 6)?, Err(RefusedError::held()));
        let next = rig.reopen(Policy::Report)?;
        let (still, whole) = TestRig::opened(&next, log.slot())?;
        assert!(whole.held(), "{whole:?}");
        assert_eq!((whole.prefix(), whole.table()), (5, Copies::Two));
        assert_eq!((whole.missing(), whole.unjudged()), (None, None));
        // Its user ends the hold.
        assert_eq!(
            rig.call(|logs, io, x| logs.truncate(io, x, still, 5)),
            Ok(())
        );
        let ended = rig.settle()?;
        assert!(
            ended.contains(&Event::Truncated { log: still }),
            "{ended:?}"
        );
        assert_eq!(try_append(&mut rig, still, 6)?, Ok(6));
    }
    Ok(())
}

// From `units/repair.rs`:
// Repairs and holds (contract C7): a held log repaired from a copy of
// what it lost, the walk going on from it; an entry that cannot be the
// lost one refused; a corrupt entry of an open log repaired in place; a
// hold for a table block surviving the block's rewriting.

/// The `sum` of op `op` of `log`, read from the pool.
fn sum_of(rig: &mut TestRig, log: Log, op: u64) -> TestResult<u128> {
    let extent = match rig.x_mut().take() {
        Some(e) => e,
        None => return Err(TestError::new(format!("no extent left to read into"))),
    };
    must(
        rig.call(|logs, io, x| logs.read(io, x, log, op, (extent, 0, BLOCK))),
        "read",
    )?;
    let events = rig.settle()?;
    assert!(
        matches!(events[..], [Event::Read { result: Ok(_), .. }]),
        "{events:?}"
    );
    let sum = Plain::sum(&rig.io_mut().buf(extent.buf())[..64]);
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    Ok(sum)
}

/// A pool whose log holds ops 1 to 5 of 100 bytes, each filled with its
/// op, closed; op `lost` then damaged on the disk.
fn damaged(lost: u64) -> TestResult<(TestRig, Log)> {
    let (mut rig, log) = TestRig::with_log()?;
    for fill in 1..=5 {
        let _: u64 = rig.append(log, 100, fill)?;
    }
    let _: Vec<Event> = rig.settle()?;
    must(rig.call(|logs, io, x| logs.close(io, x)), "close")?;
    let _: Vec<Event> = rig.settle()?;
    // The log's first chunk is the pool's first; an entry a block.
    let at = (4 + lost - 1) * u64::from(BLOCK) + 90;
    must(
        rig.io_mut().inner_mut().corrupt_medium_bit("/pool", at, 2),
        "a bit",
    )?;
    Ok((rig, log))
}

#[test]
fn a_held_log_is_repaired_and_the_walk_goes_on_over_what_is_intact() -> TestResult {
    let (mut rig, log) = damaged(3)?;
    let events = rig.open(Policy::Report)?;
    let (held, report) = TestRig::opened(&events, log.slot())?;
    assert_eq!((report.prefix(), report.missing()), (2, Some((3, 5))));
    let parent = sum_of(&mut rig, held, 2)?;
    // Not the next op: refused.
    let (wrong, spans) = rig.sealed(100, 4, 4, parent)?;
    assert_eq!(
        rig.call(|logs, io, x| logs.repair(io, x, held, &spans)),
        Err(RefusedError::chain())
    );
    let _: bool = must(rig.x_mut().release(wrong), "release")?;
    // The entry a peer holds: op 3 as it was sealed.
    let (extent, same) = rig.sealed(100, 3, 3, parent)?;
    assert_eq!(
        rig.call(|logs, io, x| logs.repair(io, x, held, &same)),
        Ok(())
    );
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    // Ops 4 and 5 are intact beyond it: the prefix reaches the target,
    // and the hold ends.
    assert_eq!(
        rig.settle()?,
        vec![Event::Repaired {
            log: held,
            prefix: 5
        }]
    );
    assert_eq!(rig.append(held, 100, 6)?, 6);
    let _: Vec<Event> = rig.settle()?;
    let next = rig.reopen(Policy::Report)?;
    let (_, whole) = TestRig::opened(&next, log.slot())?;
    assert_eq!((whole.prefix(), whole.held()), (6, false));
    Ok(())
}

#[test]
fn an_entry_that_cannot_be_the_lost_one_is_refused_at_the_tables_end() -> TestResult {
    let (mut rig, log) = damaged(5)?;
    let events = rig.open(Policy::Report)?;
    let (held, report) = TestRig::opened(&events, log.slot())?;
    assert_eq!((report.prefix(), report.missing()), (4, Some((5, 5))));
    let parent = sum_of(&mut rig, held, 4)?;
    // Op 5 with other bytes chains to op 4, and is not the op 5 the table
    // names by its checksum.
    let (other, spans) = rig.sealed(100, 9, 5, parent)?;
    assert_eq!(
        rig.call(|logs, io, x| logs.repair(io, x, held, &spans)),
        Err(RefusedError::chain())
    );
    let _: bool = must(rig.x_mut().release(other), "release")?;
    let (extent, same) = rig.sealed(100, 5, 5, parent)?;
    assert_eq!(
        rig.call(|logs, io, x| logs.repair(io, x, held, &same)),
        Ok(())
    );
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    assert_eq!(
        rig.settle()?,
        vec![Event::Repaired {
            log: held,
            prefix: 5
        }]
    );
    Ok(())
}

#[test]
fn a_repair_holds_across_a_power_loss() -> TestResult {
    let (mut rig, log) = damaged(2)?;
    let events = rig.open(Policy::Report)?;
    let (held, _) = TestRig::opened(&events, log.slot())?;
    let parent = sum_of(&mut rig, held, 1)?;
    let (extent, same) = rig.sealed(100, 2, 2, parent)?;
    assert_eq!(
        rig.call(|logs, io, x| logs.repair(io, x, held, &same)),
        Ok(())
    );
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    assert_eq!(
        rig.settle()?,
        vec![Event::Repaired {
            log: held,
            prefix: 5
        }]
    );
    rig.power_loss();
    let next = rig.open(Policy::Report)?;
    let (_, whole) = TestRig::opened(&next, log.slot())?;
    assert_eq!((whole.prefix(), whole.held()), (5, false));
    Ok(())
}

#[test]
fn a_corrupt_entry_of_an_open_log_is_repaired_in_place() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 100, fill)?;
    }
    let _: Vec<Event> = rig.settle()?;
    let parent = sum_of(&mut rig, log, 1)?;
    let at = 5 * u64::from(BLOCK) + 90;
    must(
        rig.io_mut().inner_mut().corrupt_medium_bit("/pool", at, 2),
        "a bit",
    )?;
    let extent = match rig.x_mut().take() {
        Some(e) => e,
        None => return Err(TestError::new(format!("no extent"))),
    };
    must(
        rig.call(|logs, io, x| logs.read(io, x, log, 2, (extent, 0, BLOCK))),
        "read",
    )?;
    let corrupt = Event::Read {
        log,
        op: 2,
        result: Err(WalError::corrupt(2)),
    };
    assert_eq!(rig.settle()?, vec![corrupt]);
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    // Another entry for the op is not the one the log holds.
    let (other, spans) = rig.sealed(100, 9, 2, parent)?;
    assert_eq!(
        rig.call(|logs, io, x| logs.repair(io, x, log, &spans)),
        Err(RefusedError::chain())
    );
    let _: bool = must(rig.x_mut().release(other), "release")?;
    let (copy, same) = rig.sealed(100, 2, 2, parent)?;
    assert_eq!(
        rig.call(|logs, io, x| logs.repair(io, x, log, &same)),
        Ok(())
    );
    let _: bool = must(rig.x_mut().release(copy), "release")?;
    // The log takes appends while its entry is repaired.
    assert_eq!(rig.append(log, 100, 4)?, 4);
    let events = rig.settle()?;
    assert!(
        events.contains(&Event::Repaired { log, prefix: 2 }),
        "{events:?}"
    );
    assert!(
        events.contains(&Event::Flushed { log, op: 4 }),
        "{events:?}"
    );
    let _: u128 = sum_of(&mut rig, log, 2)?;
    let next = rig.reopen(Policy::Report)?;
    let (_, whole) = TestRig::opened(&next, log.slot())?;
    assert_eq!((whole.prefix(), whole.held()), (4, false));
    Ok(())
}

// C7: a repair at `t` is the entry the table names by its `sum` and by its
// place: with the right `sum`, one that would end elsewhere is refused.
#[test]
fn a_repair_at_the_target_that_would_end_elsewhere_is_refused() -> TestResult {
    let (mut rig, log) = unconfirmed(4, 1)?;
    rig.power_loss();
    // `t`'s place, block 5 of the first chunk, made block 6: op 5 ends
    // where the table no longer says it does.
    let newest = newest_table(&rig)?;
    forge(&mut rig, newest, &[(ENTRY_AT + 112, 0x03)])?;
    let events = rig.open(Policy::Report)?;
    let (held, report) = TestRig::opened(&events, log.slot())?;
    assert!(report.held(), "{report:?}");
    assert_eq!((report.prefix(), report.flushed()), (4, 4), "{report:?}");
    assert_eq!(report.unjudged(), Some((5, 5)), "{report:?}");
    let parent = sum_of(&mut rig, held, 4)?;
    // Op 5 as it was appended: its `sum` is `t`'s.
    let same = repair_with(&mut rig, held, (100, 5), 5, parent)?;
    assert_eq!(same, Err(RefusedError::chain()));
    Ok(())
}

// From `units/review/repairs.rs`:
// The review's findings on repairs: a close right after a repair was
// taken, repairs above `F`, a repair under a failed sync, and the mark
// `repairing` found by an opening.

#[expect(
    clippy::let_underscore_untyped,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
fn reviewed_damaged(lost: u64) -> TestResult<(TestRig, Log)> {
    let (mut rig, log) = TestRig::with_log()?;
    for fill in 1..=5 {
        let _: u64 = rig.append(log, 100, fill)?;
    }
    let _: Vec<Event> = rig.settle()?;
    let _ = close_settled(&mut rig)?;
    let at = (4 + lost - 1) * u64::from(BLOCK) + 90;
    must(
        rig.io_mut().inner_mut().corrupt_medium_bit("/pool", at, 2),
        "a bit",
    )?;
    Ok((rig, log))
}

#[expect(
    clippy::let_underscore_must_use,
    clippy::let_underscore_untyped,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
fn reviewed_sum_of(rig: &mut TestRig, log: Log, op: u64) -> TestResult<u128> {
    use ultragraphdb_transactions_wal::{Format, Plain};
    let extent = rig.x_mut().take().context("an extent")?;
    must(
        rig.call(|logs, io, x| logs.read(io, x, log, op, (extent, 0, BLOCK))),
        "read",
    )?;
    let events = rig.settle()?;
    assert!(
        matches!(events[..], [Event::Read { result: Ok(_), .. }]),
        "{events:?}"
    );
    let sum = Plain::sum(&rig.io_mut().buf(extent.buf())[..64]);
    let _ = rig.x_mut().release(extent);
    Ok(sum)
}

/// R6a: close right after a held log's repair was accepted.
#[test]
#[expect(
    clippy::let_underscore_must_use,
    clippy::let_underscore_untyped,
    clippy::shadow_unrelated,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
fn r6a_a_close_after_a_held_logs_repair() -> TestResult {
    let (mut rig, log) = reviewed_damaged(3)?;
    let events = rig.open(Policy::Report)?;
    let (held, _) = TestRig::opened(&events, log.slot())?;
    let parent = reviewed_sum_of(&mut rig, held, 2)?;
    let (extent, same) = rig.sealed(100, 3, 3, parent)?;
    assert_eq!(
        rig.call(|logs, io, x| logs.repair(io, x, held, &same)),
        Ok(())
    );
    let _ = rig.x_mut().release(extent);
    let n = rig.io().submitted();
    let events = close_settled(&mut rig)?;
    let kinds: Vec<_> = rig
        .io()
        .since(n.saturating_sub(1))
        .map(|s| s.describe().0)
        .collect();
    eprintln!(
        "R6a events after close_settled: {events:?}; ops from the repair's write on: {kinds:?}"
    );
    // An accepted repair reports exactly once (W7): the close's barrier
    // covers it, and ops 4 and 5 lie intact beyond it, so the prefix is
    // the target; then the close.
    let repaired = Event::Repaired {
        log: held,
        prefix: 5,
    };
    assert_eq!(events, [repaired, Event::Closed], "{events:?}");
    Ok(())
}

/// R6b: close right after an open log's repair was accepted.
#[test]
#[expect(
    clippy::let_underscore_must_use,
    clippy::let_underscore_untyped,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
fn r6b_a_close_after_an_open_logs_repair() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 100, fill)?;
    }
    let _ = rig.settle()?;
    let parent = reviewed_sum_of(&mut rig, log, 1)?;
    let (copy, same) = rig.sealed(100, 2, 2, parent)?;
    assert_eq!(
        rig.call(|logs, io, x| logs.repair(io, x, log, &same)),
        Ok(())
    );
    let _ = rig.x_mut().release(copy);
    eprintln!(
        "R6b holds after the user's release: {:?}",
        rig.x().holds(copy)
    );
    let n = rig.io().submitted();
    let events = close_settled(&mut rig)?;
    let kinds: Vec<_> = rig.io().since(n).map(|s| s.describe().0).collect();
    eprintln!(
        "R6b events after close_settled: {events:?}; ops: {kinds:?}; holds on the entry's extent: {:?}, free extents {}",
        rig.x().holds(copy),
        rig.x().free_count()
    );
    let next = rig.open(Policy::Report)?;
    eprintln!("R6b next open: {next:?}; holds: {:?}", rig.x().holds(copy));
    // Exactly once (W7): the repair of an open log reports its op.
    let repaired = Event::Repaired { log, prefix: 2 };
    assert_eq!(events, [repaired, Event::Closed], "{events:?}");
    Ok(())
}

fn tail_of_three() -> TestResult<(TestRig, Log)> {
    let (mut rig, log) = TestRig::with_log()?;
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 100, fill)?;
    }
    rig.land_together()?;
    rig.call(|logs, io, x| logs.poll(io, x));
    rig.land_together()?;
    rig.land_together()?;
    assert_eq!(rig.logs().flushed(log), Ok(3));
    Ok((rig, log))
}

#[expect(
    clippy::let_underscore_must_use,
    clippy::let_underscore_untyped,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
fn repair_same(
    rig: &mut TestRig,
    held: Log,
    op: u64,
    parent: u128,
) -> TestResult<Result<(), ultragraphdb_transactions_wal::RefusedError>> {
    let (extent, same) = rig.sealed(
        100,
        u8::try_from(op).context("an op of a byte")?,
        op,
        parent,
    )?;
    let r = rig.call(|logs, io, x| logs.repair(io, x, held, &same));
    let _ = rig.x_mut().release(extent);
    Ok(r)
}

#[expect(
    clippy::let_underscore_must_use,
    clippy::let_underscore_untyped,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
fn sum_in_buf(rig: &mut TestRig, op: u64, parent: u128) -> TestResult<u128> {
    use ultragraphdb_transactions_wal::{Format, Plain};
    let (extent, _) = rig.sealed(
        100,
        u8::try_from(op).context("an op of a byte")?,
        op,
        parent,
    )?;
    let sum = Plain::sum(&rig.io_mut().buf(extent.buf())[..64]);
    let _ = rig.x_mut().release(extent);
    Ok(sum)
}

/// TA: repairs above F in an unjudged tail.
#[test]
#[expect(
    clippy::shadow_unrelated,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
fn ta_repairs_above_flushed() -> TestResult {
    let (mut rig, log) = tail_of_three()?;
    must(
        rig.io_mut()
            .inner_mut()
            .corrupt_medium_bit("/pool", 5 * u64::from(BLOCK) + 90, 2),
        "a bit",
    )?;
    rig.power_loss();
    let events = rig.open(Policy::Report)?;
    let (held, report) = TestRig::opened(&events, log.slot())?;
    eprintln!("TA report {report:?} unjudged {:?}", report.unjudged());
    let first_flushed = report.flushed();
    let s1 = sum_in_buf(&mut rig, 1, 0)?;
    let n = rig.io().submitted();
    assert_eq!(repair_same(&mut rig, held, 1, 0)?, Ok(()));
    let ev = rig.settle()?;
    let kinds: Vec<_> = rig
        .io()
        .since(n)
        .map(|s| (s.describe().0, s.describe().2.map(|o| o / u64::from(BLOCK))))
        .collect();
    eprintln!(
        "TA repair 1: {ev:?} ops {kinds:?} last {:?} flushed {:?}",
        rig.logs().last(held),
        rig.logs().flushed(held)
    );
    // a restart finds the prefix at F again
    rig.power_loss();
    let events = rig.open(Policy::Report)?;
    let (held, report) = TestRig::opened(&events, log.slot())?;
    eprintln!("TA after a power loss: {report:?}");
    assert_eq!(
        (report.prefix(), report.held()),
        (first_flushed, true),
        "{report:?}"
    );
    assert_eq!(repair_same(&mut rig, held, 1, 0)?, Ok(()));
    let ev = rig.settle()?;
    eprintln!("TA repair 1 again: {ev:?}");
    let n = rig.io().submitted();
    assert_eq!(repair_same(&mut rig, held, 2, s1)?, Ok(()));
    let ev = rig.settle()?;
    let kinds: Vec<_> = rig
        .io()
        .since(n)
        .map(|s| (s.describe().0, s.describe().2.map(|o| o / u64::from(BLOCK))))
        .collect();
    eprintln!(
        "TA repair 2: {ev:?} ops {kinds:?} last {:?} flushed {:?}",
        rig.logs().last(held),
        rig.logs().flushed(held)
    );
    assert_eq!(rig.append(held, 100, 4)?, 4);
    let ev = rig.settle()?;
    eprintln!("TA append: {ev:?}");
    rig.power_loss();
    let events = rig.open(Policy::Report)?;
    let (_, report) = TestRig::opened(&events, log.slot())?;
    eprintln!("TA end: {report:?}");
    assert_eq!(
        (report.prefix(), report.held(), report.flushed()),
        (4, false, 4)
    );
    Ok(())
}

/// TB: a held log's repair whose covering sync fails; reopen; power loss; reopen.
#[test]
#[expect(
    clippy::let_underscore_must_use,
    clippy::let_underscore_untyped,
    clippy::shadow_unrelated,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
fn tb_a_repair_and_a_failed_sync() -> TestResult {
    let (mut rig, log) = reviewed_damaged(3)?;
    let events = rig.open(Policy::Report)?;
    let (held, _) = TestRig::opened(&events, log.slot())?;
    let parent = reviewed_sum_of(&mut rig, held, 2)?;
    rig.io_mut()
        .inner_mut()
        .set_disk_faults(DiskFaults::NONE.with_sync_fail(1_000_000));
    let (extent, same) = rig.sealed(100, 3, 3, parent)?;
    assert_eq!(
        rig.call(|logs, io, x| logs.repair(io, x, held, &same)),
        Ok(())
    );
    let _ = rig.x_mut().release(extent);
    let ev = rig.settle()?;
    eprintln!("TB repair under a failing sync: {ev:?}");
    rig.io_mut().inner_mut().set_disk_faults(DiskFaults::NONE);
    let ev = close_settled(&mut rig)?;
    eprintln!("TB close_settled: {ev:?}");
    let n = rig.io().submitted();
    let events = rig.open(Policy::Report)?;
    let (_, report) = TestRig::opened(&events, log.slot())?;
    let kinds: Vec<_> = rig
        .io()
        .since(n)
        .filter(|s| s.describe().0 == Kind::Write)
        .map(|s| s.describe().2.map(|o| o / u64::from(BLOCK)))
        .collect();
    eprintln!("TB reopened: {report:?}; writes at blocks {kinds:?}");
    // Ops 1 to 5 were flushed and op 3 damaged; the repair of op 3 was
    // written under a sync that failed, so it may or may not be on the
    // disk. Each flushed op is in the prefix, or the log is held with the
    // ops from 3 missing (W3, W12): whole to 5, or held at 2.
    assert_eq!((report.first(), report.flushed()), (1, 5), "{report:?}");
    let expected = if report.held() { 2 } else { 5 };
    assert_eq!(report.prefix(), expected, "{report:?}");
    rig.power_loss();
    let events = rig.open(Policy::Report)?;
    let (_, after) = TestRig::opened(&events, log.slot())?;
    eprintln!("TB after a power loss: {after:?}");
    assert_eq!(
        (after.prefix(), after.held()),
        (report.prefix(), report.held())
    );
    Ok(())
}

/// TC: the mark `repairing` found by an opening.
#[test]
#[expect(
    clippy::let_underscore_must_use,
    clippy::let_underscore_untyped,
    clippy::shadow_unrelated,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
fn tc_the_repairing_mark_found_at_opening() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 100, fill)?;
    }
    let _ = rig.settle()?;
    let parent = reviewed_sum_of(&mut rig, log, 1)?;
    let (copy, same) = rig.sealed(100, 2, 2, parent)?;
    assert_eq!(
        rig.call(|logs, io, x| logs.repair(io, x, log, &same)),
        Ok(())
    );
    let _ = rig.x_mut().release(copy);
    // the mark's barrier: table write, then sync; the entry's write is then submitted
    let n = rig.io().submitted();
    for _ in 0..3 {
        rig.turn()?;
    }
    let kinds: Vec<_> = rig
        .io()
        .since(n)
        .map(|s| (s.describe().0, s.describe().2.map(|o| o / u64::from(BLOCK))))
        .collect();
    eprintln!(
        "TC ops before the loss: {kinds:?} events {:?}",
        rig.events_mut()
    );
    // The mark's barrier, a write of the table's block (copy 0, block 1)
    // and its sync, and only then op 2's entry written in place (block 5).
    let at = |kind: Kind, block: Option<u64>| kinds.iter().position(|&k| k == (kind, block));
    let mark = at(Kind::Write, Some(1)).context("the mark's table write")?;
    let synced = at(Kind::Sync, None).context("the mark's sync")?;
    let entry = at(Kind::WriteSpans, Some(5)).context("op 2 written in place")?;
    assert!(mark < synced && synced < entry, "{kinds:?}");
    rig.power_loss();
    let n = rig.io().submitted();
    let events = rig.open(Policy::Report)?;
    let (again, report) = TestRig::opened(&events, log.slot())?;
    let kinds: Vec<_> = rig
        .io()
        .since(n)
        .filter(|s| matches!(s.describe().0, Kind::Write | Kind::Sync))
        .map(|s| (s.describe().0, s.describe().2.map(|o| o / u64::from(BLOCK))))
        .collect();
    eprintln!("TC reopened: {report:?}; writes {kinds:?}");
    // The opening found the mark and wrote op 2's block again, then synced
    // it and unmarked the log: whole to its target, not held.
    let rewrite = kinds.iter().position(|&k| k == (Kind::Write, Some(5)));
    let rewrite = rewrite.context("op 2's block written again")?;
    assert!(
        kinds[rewrite..].iter().any(|&(k, _)| k == Kind::Sync),
        "{kinds:?}"
    );
    assert_eq!(
        (report.prefix(), report.flushed(), report.target()),
        (3, 3, 3),
        "{report:?}"
    );
    assert!(!report.held());
    // trim is taken again: the mark is gone
    assert_eq!(rig.call(|logs, io, x| logs.trim(io, x, again, 1)), Ok(()));
    let ev = rig.settle()?;
    eprintln!("TC trim {ev:?}");
    let events = rig.reopen(Policy::Report)?;
    let (_, report) = TestRig::opened(&events, log.slot())?;
    eprintln!("TC end: {report:?}");
    assert_eq!(
        (report.first(), report.prefix(), report.held()),
        (2, 3, false)
    );
    Ok(())
}
