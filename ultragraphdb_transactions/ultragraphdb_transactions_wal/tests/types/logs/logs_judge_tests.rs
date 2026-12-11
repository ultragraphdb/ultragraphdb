// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The tests of what an opening concludes (`src/types/logs/logs_judge.rs`, contract C7, C13): a
//! chunk named twice, the logs held and why.

use crate::utils_test::held::held_at_two;
use crate::utils_test::must::must;
use crate::utils_test::probe::{
    block_of, close, closed, flip, mark_written, one_unconfirmed, repair_with, rewritten, sum_of,
    try_append, unconfirmed,
};
use crate::utils_test::review::close_settled;
use longshore_common::sim::PlacedFault;
use longshore_file::check::Kind;
use ultragraphdb_tool_bdd::TestResult;
use ultragraphdb_transactions_wal::{
    Copies, Event, Extents, Log, LogClass, Logs, Part, Policy, RefusedError, TestRig, WalConfig,
    WalSizes, part_at,
};

/// Bytes of a block of the rig's pool.
const BLOCK: u32 = TestRig::BLOCK;

// From `units/chunks.rs`:
// A chunk that two entries of the table name (contract C7): it is the
// log's whose claim is not in doubt, the other log's chain is cut before
// it, and the chunks from the cut on that no other log owns are neither
// that log's nor free while the set is open, since its entry on disk
// names them still.

/// Three logs of two chunks each in a pool of six, two entries to a
/// chunk; two of the logs in one block of the table, the third, of
/// another class, in another.
fn small() -> WalSizes {
    let block = u64::from(BLOCK);
    let class = |logs: u32| {
        LogClass::new(logs, BLOCK, 2 * block)
            .with_chunks(2)
            .with_entries(8)
    };
    WalSizes::new(2 * block, 6)
        .with_class(class(2))
        .with_class(class(1))
}

/// Append `count` entries of one block to `log`, each flushed.
fn fill(rig: &mut TestRig, log: Log, count: u8) -> TestResult {
    for n in 0..count {
        let _: u64 = rig.append(log, 100, n + 1)?;
        let _: Vec<Event> = rig.settle()?;
    }
    Ok(())
}

/// A pool in which the first log trimmed its first chunk away and the
/// third log then took it, closed, with a bit flipped in copy `copy` of
/// the first log's block of the table; and the three logs.
fn retaken(copy: u64) -> TestResult<(TestRig, [Log; 3])> {
    let mut rig = TestRig::new(small())?;
    must(
        rig.call(|logs, io, x| logs.create(io, x, "/pool")),
        "create",
    )?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    let a = rig.add(7)?;
    let b = rig.add(8)?;
    let c = must(rig.call(|logs, io, x| logs.add(io, x, 1, 9)), "add")?;
    assert_eq!(rig.settle()?, vec![Event::Added { log: c }]);
    // Every chunk is owned: the first log's are the pool's first two.
    for log in [a, b, c] {
        fill(&mut rig, log, 3)?;
    }
    assert_eq!(rig.call(|logs, io, x| logs.trim(io, x, a, 2)), Ok(()));
    assert_eq!(rig.settle()?, vec![Event::Trimmed { log: a }]);
    // The third log fills its second chunk, drops its first, and takes
    // the chunk the first log dropped.
    fill(&mut rig, c, 1)?;
    assert_eq!(rig.call(|logs, io, x| logs.trim(io, x, c, 2)), Ok(()));
    assert_eq!(rig.settle()?, vec![Event::Trimmed { log: c }]);
    fill(&mut rig, c, 1)?;
    assert_eq!(rig.logs().usage().chunks_free(), 1);
    must(rig.call(|logs, io, x| logs.close(io, x)), "close")?;
    let _: Vec<Event> = rig.settle()?;
    // The pool's own blocks lie on either side of its chunks: a header,
    // two blocks of the table and a record a log.
    let chunks = 6 * 2 * u64::from(BLOCK);
    let side = (rig.config().pool_bytes() - chunks) / 2;
    let at = copy * (side + chunks) + u64::from(BLOCK) + 200;
    must(
        rig.io_mut().inner_mut().corrupt_medium_bit("/pool", at, 5),
        "a bit",
    )?;
    Ok((rig, [a, b, c]))
}

#[test]
fn the_chunks_after_a_held_logs_cut_are_no_logs_and_not_free() -> TestResult {
    let mut stale = 0;
    for copy in 0..2 {
        let (mut rig, [a, _, c]) = retaken(copy)?;
        let events = rig.open(Policy::Report)?;
        let (_, third) = TestRig::opened(&events, c.slot())?;
        assert_eq!((third.held(), third.prefix()), (false, 5), "{third:?}");
        let (_, first) = TestRig::opened(&events, a.slot())?;
        assert!(first.held(), "{first:?}");
        if first.first() == 3 {
            // Found through the copy its trim wrote: nothing is named
            // twice, and the one chunk no log holds is free.
            assert!(!first.conflict(), "{first:?}");
            assert_eq!(rig.logs().usage().chunks_free(), 1);
            continue;
        }
        // Found as it was before its trim: its first chunk is the third
        // log's now, and its chain is cut before it.
        stale += 1;
        assert!(first.conflict(), "{first:?}");
        assert_eq!((first.first(), first.prefix()), (1, 0), "{first:?}");
        // Its second chunk, which its entry on disk names still, is not
        // free: only the chunk the third log dropped is.
        assert_eq!(rig.logs().usage().chunks_free(), 1);
    }
    assert_eq!(stale, 1, "one copy of the block is the one before the trim");
    Ok(())
}

// From `units/holds.rs`:
// Holds (contract C7, C13): what holds a log besides a short prefix, what
// a held log's entry in the table is while it is held and once it is
// removed, and the table block opening writes over a copy it could not
// read.

/// The set of `rig` anew, planned with durable writes: for a pool that a
/// set with group syncs wrote.
fn with_durable_writes(rig: &mut TestRig) -> TestResult {
    let durable = TestRig::sizes().with_durable_writes(true);
    let (limits, config) = must(WalConfig::plan(TestRig::limits(), durable), "the plan")?;
    let mut x = Extents::new(limits.aligned(0), limits.aligned_buffers());
    *rig.logs_mut() = must(Logs::new(config, &limits, &mut x), "the set")?;
    *rig.x_mut() = x;
    rig.set_config(config);
    Ok(())
}

// C7: a held log's table entry stays as it was read, but for the mark.
#[test]
fn a_held_logs_entry_stays_as_it_was_read_under_durable_writes() -> TestResult {
    let (mut rig, log) = unconfirmed(0, 1)?;
    flip(&mut rig, block_of(1), 70, 0)?;
    rig.power_loss();
    // A set that writes every entry with `flushed` at its target.
    with_durable_writes(&mut rig)?;
    let events = rig.open(Policy::Report)?;
    let (_, report) = TestRig::opened(&events, log.slot())?;
    assert!(report.held(), "{report:?}");
    assert_eq!((report.flushed(), report.target()), (0, 1));
    assert_eq!((report.missing(), report.unjudged()), (None, Some((1, 1))));
    // The marking barrier wrote the entry: its op is unjudged still, not
    // one the table shows flushed and the disk lost.
    for policy in [Policy::Report, Policy::Alone] {
        let next = rig.reopen(policy)?;
        let (_, again) = TestRig::opened(&next, log.slot())?;
        assert_eq!((again.flushed(), again.target()), (0, 1), "{again:?}");
        assert_eq!((again.missing(), again.unjudged()), (None, Some((1, 1))));
        assert_eq!(again.held(), policy == Policy::Report, "{again:?}");
    }
    Ok(())
}

// C13: a log with ops missing below `F` stays held under `Policy::Alone`.
#[test]
fn a_log_alone_with_ops_missing_stays_held() -> TestResult {
    let (mut rig, log) = closed(5)?;
    flip(&mut rig, block_of(3), 90, 2)?;
    for round in 0..2 {
        let events = rig.open(Policy::Alone)?;
        let (held, report) = TestRig::opened(&events, log.slot())?;
        assert!(report.held(), "round {round}: {report:?}");
        assert_eq!((report.prefix(), report.target()), (2, 5), "{report:?}");
        assert_eq!(
            (report.missing(), report.corrupt()),
            (Some((3, 5)), Some(3))
        );
        assert_eq!(try_append(&mut rig, held, 9)?, Err(RefusedError::held()));
        close(&mut rig)?;
    }
    let events = rig.open(Policy::Alone)?;
    let (held, _) = TestRig::opened(&events, log.slot())?;
    assert_eq!(
        rig.call(|logs, io, x| logs.truncate(io, x, held, 2)),
        Ok(())
    );
    assert_eq!(rig.settle()?, vec![Event::Truncated { log: held }]);
    assert_eq!(try_append(&mut rig, held, 9)?, Ok(3));
    Ok(())
}

// C7: two logs found with one identity are held, as for a chunk named twice.
#[test]
fn two_logs_found_with_one_identity_are_both_held() -> TestResult {
    // A class a table block, a log a class.
    let class = LogClass::new(1, 2 * BLOCK, 6 * u64::from(BLOCK));
    let two = WalSizes::new(8 * u64::from(BLOCK), 4)
        .with_class(class)
        .with_class(class);
    let mut rig = TestRig::new(two)?;
    must(
        rig.call(|logs, io, x| logs.create(io, x, "/pool")),
        "create",
    )?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    let a = must(rig.call(|logs, io, x| logs.add(io, x, 0, 7)), "add")?;
    assert_eq!(rig.settle()?, vec![Event::Added { log: a }]);
    fill(&mut rig, a, 1)?;
    // The table block that removes the log is lost in silence.
    let lost = rig.submitted();
    rig.io_mut()
        .inner_mut()
        .place_disk_fault(lost + 1, PlacedFault::LostSilent);
    assert_eq!(rig.call(|logs, io, x| logs.remove(io, x, a)), Ok(()));
    assert_eq!(rig.settle()?, vec![Event::Removed { log: a }]);
    assert_eq!(rig.io().at(lost).map(|s| s.describe().0), Some(Kind::Write));
    // Its identity is free for a log of the other class, which owns no
    // chunk: no chunk is named twice.
    let b = must(rig.call(|logs, io, x| logs.add(io, x, 1, 7)), "add")?;
    assert_eq!(rig.settle()?, vec![Event::Added { log: b }]);
    let events = rig.reopen(Policy::Report)?;
    for (slot, prefix) in [(a.slot(), 1), (b.slot(), 0)] {
        let (held, report) = TestRig::opened(&events, slot)?;
        assert!(report.held() && report.conflict(), "{slot}: {report:?}");
        assert_eq!((report.prefix(), report.table()), (prefix, Copies::Two));
        assert_eq!(try_append(&mut rig, held, 9)?, Err(RefusedError::held()));
    }
    Ok(())
}

// C7, W12: a log marked only for missing ops, and found whole to its
// target, opens: the first reading was at fault.
#[test]
fn a_log_marked_short_and_found_whole_opens() -> TestResult {
    let (mut rig, log) = closed(3)?;
    flip(&mut rig, block_of(2), 90, 2)?;
    let first = rig.open(Policy::Report)?;
    let (_, held) = TestRig::opened(&first, log.slot())?;
    assert!(held.held(), "{held:?}");
    assert_eq!(held.prefix(), 1, "{held:?}");
    close(&mut rig)?;
    // The bit flipped back: the entry is whole again.
    flip(&mut rig, block_of(2), 90, 2)?;
    let again = rig.open(Policy::Report)?;
    let (_, whole) = TestRig::opened(&again, log.slot())?;
    assert_eq!((whole.held(), whole.prefix()), (false, 3), "{whole:?}");
    Ok(())
}

// From `units/marks.rs`:
// Marks and repairs (contract C7): the mark a repair of an open log is
// written under, the prefix a mark keeps when its log is found held
// again, the room the table gives a held log's repair, and the hold a
// last repair does not end.

/// The mark of a log held for ops missing or unjudged.
const SHORT: u32 = 1;

// C7: an opening that finds a mark keeps the lower prefix.
#[test]
fn a_log_found_held_again_keeps_the_lower_prefix_of_its_mark() -> TestResult {
    let (mut rig, log) = closed(5)?;
    flip(&mut rig, block_of(4), 90, 2)?;
    let first = rig.submitted();
    let events = rig.open(Policy::Report)?;
    let (_, report) = TestRig::opened(&events, log.slot())?;
    assert_eq!((report.held(), report.prefix()), (true, 3), "{report:?}");
    assert_eq!(mark_written(&mut rig, first, log.slot())?, (SHORT, 3));
    close(&mut rig)?;
    // The disk loses an op below the prefix that was marked.
    flip(&mut rig, block_of(2), 90, 2)?;
    let second = rig.submitted();
    let again = rig.open(Policy::Report)?;
    let (held, lower) = TestRig::opened(&again, log.slot())?;
    assert_eq!((lower.held(), lower.prefix()), (true, 1), "{lower:?}");
    assert_eq!(mark_written(&mut rig, second, log.slot())?, (SHORT, 1));
    // Op 2 is repaired, and the walk goes on over op 3 to the lost op 4.
    let parent = sum_of(&mut rig, held, 1)?;
    assert_eq!(repair_with(&mut rig, held, (100, 2), 2, parent)?, Ok(()));
    let repaired = Event::Repaired {
        log: held,
        prefix: 3,
    };
    assert_eq!(rig.settle()?, vec![repaired]);
    close(&mut rig)?;
    // The next opening finds the prefix it first found, and writes again
    // what lies above the lower one.
    let third = rig.submitted();
    let last = rig.open(Policy::Report)?;
    let (_, found) = TestRig::opened(&last, log.slot())?;
    assert_eq!((found.held(), found.prefix()), (true, 3), "{found:?}");
    assert_eq!(rewritten(&rig, third), vec![block_of(2), block_of(3)]);
    Ok(())
}

// From `units/mutants/opening.rs`:
// What an opening reads, writes and syncs, and in which order.

/// A held log whose mark is on the disk as its judging finds it again
/// is not marked again: the opening that finds nothing new writes its
/// table block in place and syncs once, and runs no barrier
/// (`judge.rs`'s `judge`, the mark it compares with: the prefix of a
/// hold that was marked).
#[test]
fn a_held_log_found_as_it_was_marked_is_not_marked_again() -> TestResult {
    let (mut rig, held) = held_at_two()?;
    must(rig.call(|logs, io, x| logs.close(io, x)), "close")?;
    assert_eq!(rig.settle()?.last(), Some(&Event::Closed));
    let from = rig.submitted();
    let events = rig.open(Policy::Report)?;
    let (_, report) = TestRig::opened(&events, held.slot())?;
    assert_eq!((report.prefix(), report.held()), (2, true), "{report:?}");
    let syncs = rig.count(from, Kind::Sync);
    assert_eq!(syncs, 1, "the opening's own sync, and no barrier's");
    Ok(())
}

// From `units/reopen.rs`:
// Opening (contract C7, C13): a restart reads only what the table names,
// finds everything reported flushed, takes nothing beyond the target or
// beyond a truncation, and holds a log whose table promises more than
// the disk gives.

#[test]
fn a_flushed_entry_the_disk_lost_holds_its_log_across_restarts() -> TestResult {
    let (mut rig, a) = TestRig::with_log()?;
    let b = rig.add(8)?;
    for fill in 1..=4 {
        let _: u64 = rig.append(a, 100, fill)?;
        let _: u64 = rig.append(b, 100, fill)?;
    }
    let _: Vec<Event> = rig.settle()?;
    must(rig.call(|logs, io, x| logs.close(io, x)), "close")?;
    let _: Vec<Event> = rig.settle()?;
    // Log a's first chunk is the pool's first: op 3 is its third block.
    let at = (4 + 2) * u64::from(BLOCK) + 80;
    must(
        rig.io_mut().inner_mut().corrupt_medium_bit("/pool", at, 1),
        "a bit",
    )?;
    for round in 0..2 {
        let events = rig.open(Policy::Report)?;
        let (held, report) = TestRig::opened(&events, a.slot())?;
        assert!(report.held(), "round {round}: {report:?}");
        assert_eq!(report.prefix(), 2);
        assert_eq!(report.missing(), Some((3, 4)));
        assert_eq!(report.unjudged(), None);
        let (extent, spans) = rig.entry(100, 9)?;
        let refused = rig.call(|logs, io, x| logs.append(io, x, held, &spans));
        assert_eq!(refused, Err(RefusedError::held()));
        let _: bool = must(rig.x_mut().release(extent), "release")?;
        // The other log opens, appends and flushes.
        let (other, whole) = TestRig::opened(&events, b.slot())?;
        assert!(!whole.held());
        let _: u64 = rig.append(other, 100, 7)?;
        let _: Vec<Event> = rig.settle()?;
        must(rig.call(|logs, io, x| logs.close(io, x)), "close")?;
        let _: Vec<Event> = rig.settle()?;
    }
    // Its user accepts the loss: the log ends at its prefix and opens.
    let events = rig.open(Policy::Report)?;
    let (held, _) = TestRig::opened(&events, a.slot())?;
    assert_eq!(
        rig.call(|logs, io, x| logs.truncate(io, x, held, 3)),
        Err(RefusedError::range())
    );
    assert_eq!(
        rig.call(|logs, io, x| logs.truncate(io, x, held, 2)),
        Ok(())
    );
    assert_eq!(rig.settle()?, vec![Event::Truncated { log: held }]);
    assert_eq!(rig.append(held, 100, 5)?, 3);
    let _: Vec<Event> = rig.settle()?;
    let last = rig.reopen(Policy::Report)?;
    let (_, report) = TestRig::opened(&last, a.slot())?;
    assert_eq!((report.prefix(), report.held()), (3, false));
    Ok(())
}

#[test]
fn a_damaged_tail_is_unjudged_and_held_for_a_log_with_peers() -> TestResult {
    let (mut rig, log) = one_unconfirmed()?;
    let at = 4 * u64::from(BLOCK) + 70;
    must(
        rig.io_mut().inner_mut().corrupt_medium_bit("/pool", at, 0),
        "a bit",
    )?;
    rig.power_loss();
    let events = rig.open(Policy::Report)?;
    let (_, report) = TestRig::opened(&events, log.slot())?;
    assert!(report.held(), "{report:?}");
    assert_eq!((report.prefix(), report.missing()), (0, None));
    assert_eq!(report.unjudged(), Some((1, 1)));
    Ok(())
}

#[test]
fn a_log_alone_ends_at_its_prefix_before_an_unjudged_tail() -> TestResult {
    let (mut rig, log) = one_unconfirmed()?;
    let at = 4 * u64::from(BLOCK) + 70;
    must(
        rig.io_mut().inner_mut().corrupt_medium_bit("/pool", at, 0),
        "a bit",
    )?;
    rig.power_loss();
    let events = rig.open(Policy::Alone)?;
    let (again, report) = TestRig::opened(&events, log.slot())?;
    assert!(!report.held(), "{report:?}");
    assert_eq!(
        report.unjudged(),
        Some((1, 1)),
        "the report still names the range"
    );
    assert_eq!(rig.logs().last(again), Ok(0));
    assert_eq!(rig.append(again, 100, 2)?, 1);
    let _: Vec<Event> = rig.settle()?;
    let next = rig.reopen(Policy::Alone)?;
    let (_, whole) = TestRig::opened(&next, log.slot())?;
    assert_eq!((whole.prefix(), whole.unjudged()), (1, None));
    Ok(())
}

// From `units/review/conflicts.rs`:
// The review's findings on a chunk named twice (C7): two logs whose
// table entries name one chunk, neither claim in doubt, because the
// drive lost a write of a table block in silence.

fn two_classes() -> WalSizes {
    let class = LogClass::new(1, 2 * BLOCK, 6 * u64::from(BLOCK)).with_chunks(2);
    WalSizes::new(8 * u64::from(BLOCK), 4)
        .with_class(class)
        .with_class(class)
}

/// The chunks the appends' writes went into since the `from`-th
/// operation, in order.
fn chunks_written(rig: &TestRig, from: u64) -> Vec<u32> {
    let mut chunks = Vec::new();
    for s in rig.io().since(from) {
        if let (Kind::WriteSpans, _, Some(off)) = s.describe()
            && let Some(Part::Chunk(chunk)) = part_at(rig.config(), off / u64::from(BLOCK))
        {
            chunks.push(chunk);
        }
    }
    chunks
}

/// R3: a chunk named twice by two logs neither in doubt.
#[test]
#[expect(
    clippy::let_underscore_untyped,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
fn r3_a_conflict_found_in_the_first_pass_empties_both_chains() -> TestResult {
    let mut rig = TestRig::new(two_classes())?;
    must(
        rig.call(|logs, io, x| logs.create(io, x, "/pool")),
        "create",
    )?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    let a = must(rig.call(|logs, io, x| logs.add(io, x, 0, 7)), "add")?;
    let _ = rig.settle()?;
    let b = must(rig.call(|logs, io, x| logs.add(io, x, 1, 7 + 1)), "add")?;
    let _ = rig.settle()?;
    assert_eq!((a.slot(), b.slot()), (0, 1));
    for fill in 1..=5 {
        let _ = rig.append(a, 2 * BLOCK, fill)?;
        let _ = rig.settle()?;
    }
    // A: chunks [0, 1]. Its truncation's table write is lost in silence.
    let n = rig.io().submitted();
    rig.io_mut()
        .inner_mut()
        .place_disk_fault(n + 1, PlacedFault::LostSilent);
    assert_eq!(rig.call(|logs, io, x| logs.truncate(io, x, a, 4)), Ok(()));
    let ev = rig.settle()?;
    assert_eq!(ev, vec![Event::Truncated { log: a }]);
    // B: fills chunk 2, goes on in 3, trims 2 away, fills 3, and takes chunk 1.
    // identity 8 entries: TestRig::entry seals with the log's identity on append.
    for fill in 1..=5 {
        let _ = rig.append(b, 2 * BLOCK, fill)?;
        let _ = rig.settle()?;
    }
    assert_eq!(rig.call(|logs, io, x| logs.trim(io, x, b, 4)), Ok(()));
    let _ = rig.settle()?;
    for fill in 6..=9 {
        let _ = rig.append(b, 2 * BLOCK, fill)?;
        let _ = rig.settle()?;
    }
    assert_eq!(rig.logs().last(b), Ok(9));
    let _ = close_settled(&mut rig)?;
    let events = rig.open(Policy::Report)?;
    let (a2, ra) = TestRig::opened(&events, 0)?;
    let (b2, rb) = TestRig::opened(&events, 1)?;
    assert!(ra.held() && ra.conflict() && rb.held() && rb.conflict());
    assert_eq!((ra.prefix(), rb.prefix()), (4, 8));
    // A held log is resolved by a truncation at its prefix: it is taken.
    assert_eq!(rig.call(|logs, io, x| logs.truncate(io, x, a2, 4)), Ok(()));
    assert_eq!(rig.settle()?, vec![Event::Truncated { log: a2 }]);
    assert_eq!(rig.call(|logs, io, x| logs.remove(io, x, b2)), Ok(()));
    assert_eq!(rig.settle()?, vec![Event::Removed { log: b2 }]);
    // No chunk of A's quota leaked to the conflict: emptied, A takes the
    // whole quota again, two chunks of eight blocks, eight two-block
    // entries, and not a ninth.
    assert_eq!(rig.call(|logs, io, x| logs.reset(io, x, a2, 4, 0)), Ok(()));
    assert_eq!(rig.settle()?, vec![Event::Reset { log: a2 }]);
    let mut taken = 0;
    let mut refused = None;
    for fill in 1..=9u8 {
        let (extent, spans) = rig.entry(2 * BLOCK, fill)?;
        let appended = rig.call(|logs, io, x| logs.append(io, x, a2, &spans));
        let _: bool = must(rig.x_mut().release(extent), "release")?;
        let _ = rig.settle()?;
        match appended {
            Ok(_) => taken += 1,
            Err(e) => {
                refused = Some(e);
                break;
            }
        }
    }
    assert_eq!((taken, refused), (8, Some(RefusedError::full())));
    Ok(())
}

/// The pool of R3 with the conflict made and found by one opening, and
/// closed: log A in slot 0 names chunks 0 and 1 with ops 1 to 5, log B in
/// slot 1 chunks 3 and 1 with ops 5 to 9.
#[expect(
    clippy::let_underscore_untyped,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
fn conflicted() -> TestResult<(TestRig, Log, Log)> {
    let mut rig = TestRig::new(two_classes())?;
    must(
        rig.call(|logs, io, x| logs.create(io, x, "/pool")),
        "create",
    )?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    let a = must(rig.call(|logs, io, x| logs.add(io, x, 0, 7)), "add")?;
    let _ = rig.settle()?;
    let b = must(rig.call(|logs, io, x| logs.add(io, x, 1, 7 + 1)), "add")?;
    let _ = rig.settle()?;
    for fill in 1..=5 {
        let _ = rig.append(a, 2 * BLOCK, fill)?;
        let _ = rig.settle()?;
    }
    let n = rig.io().submitted();
    rig.io_mut()
        .inner_mut()
        .place_disk_fault(n + 1, PlacedFault::LostSilent);
    assert_eq!(rig.call(|logs, io, x| logs.truncate(io, x, a, 4)), Ok(()));
    assert_eq!(rig.settle()?, vec![Event::Truncated { log: a }]);
    for fill in 1..=5 {
        let _ = rig.append(b, 2 * BLOCK, fill)?;
        let _ = rig.settle()?;
    }
    assert_eq!(rig.call(|logs, io, x| logs.trim(io, x, b, 4)), Ok(()));
    let _ = rig.settle()?;
    for fill in 6..=9 {
        let _ = rig.append(b, 2 * BLOCK, fill)?;
        let _ = rig.settle()?;
    }
    assert_eq!(rig.logs().last(b), Ok(9));
    let _ = close_settled(&mut rig)?;
    let events = rig.open(Policy::Report)?;
    let (_, ra) = TestRig::opened(&events, 0)?;
    let (_, rb) = TestRig::opened(&events, 1)?;
    assert!(ra.held() && ra.conflict() && rb.held() && rb.conflict());
    let _ = close_settled(&mut rig)?;
    Ok((rig, a, b))
}

/// R3b: a chunk named twice by two logs neither in doubt: the next
/// opening finds both held again; truncated at their prefixes, both are
/// open at the opening after, and each appends into a chunk the other
/// does not own, as the opening after that finds them.
#[test]
#[expect(
    clippy::let_underscore_untyped,
    clippy::shadow_unrelated,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
fn r3b_the_next_opening_after_a_conflict() -> TestResult {
    let (mut rig, _, _) = conflicted()?;
    let events = rig.open(Policy::Report)?;
    let (a3, ra) = TestRig::opened(&events, 0)?;
    let (b3, rb) = TestRig::opened(&events, 1)?;
    assert!(ra.held() && ra.conflict() && rb.held() && rb.conflict());
    assert_eq!((ra.prefix(), rb.prefix()), (4, 8));
    assert_eq!(rig.call(|logs, io, x| logs.truncate(io, x, a3, 4)), Ok(()));
    assert_eq!(rig.call(|logs, io, x| logs.truncate(io, x, b3, 8)), Ok(()));
    let ev = rig.settle()?;
    assert!(ev.contains(&Event::Truncated { log: a3 }), "{ev:?}");
    assert!(ev.contains(&Event::Truncated { log: b3 }), "{ev:?}");
    // The chunk both named is kept until the set is opened again.
    let events = rig.reopen(Policy::Report)?;
    let (a3, ra) = TestRig::opened(&events, 0)?;
    let (b3, rb) = TestRig::opened(&events, 1)?;
    assert!(!ra.held() && !rb.held(), "{ra:?} {rb:?}");
    // A's chunk 0 holds its four entries, B's chunk 3 its four: each
    // next entry opens a chunk.
    let n = rig.io().submitted();
    assert_eq!(rig.append(a3, 2 * BLOCK, 9)?, 5);
    let _ = rig.settle()?;
    let m = rig.io().submitted();
    assert_eq!(rig.append(b3, 2 * BLOCK, 9)?, 9);
    let _ = rig.settle()?;
    let mut into_a = chunks_written(&rig, n);
    let into_b = chunks_written(&rig, m);
    into_a.truncate(into_a.len().saturating_sub(into_b.len()));
    assert_eq!(
        (into_a.len(), into_b.len()),
        (1, 1),
        "{into_a:?} {into_b:?}"
    );
    assert!(into_a[0] != into_b[0], "{into_a:?} {into_b:?}");
    assert!(![0, 3].contains(&into_a[0]) && ![0, 3].contains(&into_b[0]));
    let events = rig.reopen(Policy::Report)?;
    let (_, ra) = TestRig::opened(&events, 0)?;
    let (_, rb) = TestRig::opened(&events, 1)?;
    assert!(!ra.held() && !rb.held(), "{ra:?} {rb:?}");
    assert_eq!((ra.first(), ra.prefix(), ra.flushed()), (1, 5, 5));
    assert_eq!((rb.first(), rb.prefix(), rb.flushed()), (5, 9, 9));
    Ok(())
}

fn three() -> WalSizes {
    let class = LogClass::new(1, 2 * BLOCK, 6 * u64::from(BLOCK)).with_chunks(3);
    WalSizes::new(8 * u64::from(BLOCK), 6)
        .with_class(class)
        .with_class(class)
}

/// R12: the chunks after a claimer's cut are not kept: a held log reset
/// gives up every chunk it owns, and its next append goes into one no
/// other log's entry names.
#[test]
#[expect(
    clippy::let_underscore_untyped,
    clippy::shadow_unrelated,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
fn r12_chunks_after_a_claimers_cut_are_free() -> TestResult {
    let mut rig = TestRig::new(three())?;
    must(
        rig.call(|logs, io, x| logs.create(io, x, "/pool")),
        "create",
    )?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    let b = must(rig.call(|logs, io, x| logs.add(io, x, 0, 7)), "add")?;
    let _ = rig.settle()?;
    let a = must(rig.call(|logs, io, x| logs.add(io, x, 1, 8)), "add")?;
    let _ = rig.settle()?;
    let put = |rig: &mut TestRig, log: Log, n: u8| -> TestResult {
        for fill in 1..=n {
            let _ = rig.append(log, 2 * BLOCK, fill)?;
            let _ = rig.settle()?;
        }
        Ok(())
    };
    put(&mut rig, b, 1)?; // B: chunk 0
    put(&mut rig, a, 9)?; // A: chunks 1, 2, 3
    let n = rig.io().submitted();
    rig.io_mut()
        .inner_mut()
        .place_disk_fault(n + 1, PlacedFault::LostSilent);
    assert_eq!(rig.call(|logs, io, x| logs.truncate(io, x, a, 4)), Ok(()));
    assert_eq!(rig.settle()?, vec![Event::Truncated { log: a }]);
    put(&mut rig, b, 8)?; // B: 0 full (4), 4 (4 more), 9th entry in 5
    assert_eq!(rig.call(|logs, io, x| logs.trim(io, x, b, 4)), Ok(())); // drops chunk 0
    let _ = rig.settle()?;
    put(&mut rig, b, 4)?; // fills 5 (entries 9..12); 13th takes chunk 0
    assert_eq!(rig.call(|logs, io, x| logs.trim(io, x, b, 8)), Ok(())); // drops chunk 4
    let _ = rig.settle()?;
    put(&mut rig, b, 4)?; // fills 0 (13..16); 17th takes the next free from cursor 1: chunk 2
    assert_eq!(rig.logs().last(b), Ok(17));
    let _ = close_settled(&mut rig)?;
    let events = rig.open(Policy::Report)?;
    let (b2, rb) = TestRig::opened(&events, 0)?;
    let (_a2, ra) = TestRig::opened(&events, 1)?;
    assert!(ra.held() && rb.held() && ra.conflict() && rb.conflict());
    // A stays held, unresolved: its entry on disk names chunks 1, 2, 3,
    // and B's names 5, 0, 2. A's chain is cut before chunk 2, B's too;
    // chunk 2 is no one's and 3, after A's cut, is kept. Chunk 4 is free.
    assert_eq!(rig.logs().usage().chunks_free(), 1);
    assert_eq!(
        rig.call(|logs, io, x| logs.reset(io, x, b2, rb.target(), 0)),
        Ok(())
    );
    let _ = rig.settle()?;
    // B gave up 5 and 0, which are free once the reset's barrier is
    // done; 2 and 3 stay kept until the set is opened again.
    assert_eq!(rig.logs().usage().chunks_free(), 3);
    let n = rig.io().submitted();
    let _ = rig.append(b2, 2 * BLOCK, 1)?;
    let _ = rig.settle()?;
    let into = chunks_written(&rig, n);
    assert_eq!(into.len(), 1, "{into:?}");
    assert!([0, 4, 5].contains(&into[0]), "a chunk not free: {into:?}");
    assert_eq!(rig.logs().usage().chunks_free(), 2);
    Ok(())
}

/// A chunk named twice found after a claimer's first conflict (C7): log B
/// in slot 2 names chunks 0 and 1 in an entry a lost table write left on
/// disk; log A in slot 1 has since taken chunk 0, log C in slot 0 chunk
/// 1, none in doubt. Judged in slot order C, A, B, chunk 1 is named by B
/// and C as chunk 0 is by B and A: all three logs are held for a
/// conflict, whatever the order their slots give.
#[test]
#[expect(
    clippy::let_underscore_untyped,
    clippy::shadow_unrelated,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
fn a_chunk_named_twice_after_a_claimers_conflict_holds_its_owner() -> TestResult {
    let class = LogClass::new(1, 2 * BLOCK, 6 * u64::from(BLOCK)).with_chunks(2);
    let sizes = WalSizes::new(8 * u64::from(BLOCK), 6)
        .with_class(class)
        .with_class(class)
        .with_class(class);
    let mut rig = TestRig::new(sizes)?;
    must(
        rig.call(|logs, io, x| logs.create(io, x, "/pool")),
        "create",
    )?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    let add = |rig: &mut TestRig, class: u32| -> TestResult<Log> {
        let log = must(
            rig.call(|logs, io, x| logs.add(io, x, class, 7 + u64::from(class))),
            "add",
        )?;
        let _ = rig.settle()?;
        Ok(log)
    };
    let (c, a, b) = (add(&mut rig, 0)?, add(&mut rig, 1)?, add(&mut rig, 2)?);
    assert_eq!((c.slot(), a.slot(), b.slot()), (0, 1, 2));
    let put = |rig: &mut TestRig, log: Log, fills: core::ops::RangeInclusive<u8>| -> TestResult {
        for fill in fills {
            let _ = rig.append(log, 2 * BLOCK, fill)?;
            let _ = rig.settle()?;
        }
        Ok(())
    };
    put(&mut rig, b, 1..=5)?; // B: chunks 0 and 1
    let n = rig.io().submitted();
    rig.io_mut()
        .inner_mut()
        .place_disk_fault(n + 1, PlacedFault::LostSilent);
    assert_eq!(rig.call(|logs, io, x| logs.truncate(io, x, b, 0)), Ok(()));
    assert_eq!(rig.settle()?, vec![Event::Truncated { log: b }]);
    put(&mut rig, a, 1..=5)?; // A: chunks 2 and 3
    put(&mut rig, c, 1..=5)?; // C: chunks 4 and 5
    put(&mut rig, a, 6..=8)?; // A fills chunk 3
    assert_eq!(rig.call(|logs, io, x| logs.trim(io, x, a, 4)), Ok(())); // drops chunk 2
    let _ = rig.settle()?;
    let n = rig.io().submitted();
    put(&mut rig, a, 9..=9)?; // A takes chunk 0
    assert_eq!(chunks_written(&rig, n), vec![0]);
    put(&mut rig, c, 6..=8)?; // C fills chunk 5
    assert_eq!(rig.call(|logs, io, x| logs.trim(io, x, c, 4)), Ok(())); // drops chunk 4
    let _ = rig.settle()?;
    let n = rig.io().submitted();
    put(&mut rig, c, 9..=9)?; // C takes chunk 1
    assert_eq!(chunks_written(&rig, n), vec![1]);
    let _ = close_settled(&mut rig)?;
    let events = rig.open(Policy::Report)?;
    let (_, rc) = TestRig::opened(&events, 0)?;
    let (_, ra) = TestRig::opened(&events, 1)?;
    let (_, rb) = TestRig::opened(&events, 2)?;
    assert!(ra.held() && ra.conflict(), "{ra:?}");
    assert!(rb.held() && rb.conflict(), "{rb:?}");
    assert!(rc.held() && rc.conflict(), "{rc:?}");
    Ok(())
}
