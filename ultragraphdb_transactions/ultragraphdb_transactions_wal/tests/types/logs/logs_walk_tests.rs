// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The tests of a log's walk at opening (`src/types/logs/logs_walk.rs`, contract C7).

use crate::utils_test::held::held_at_two;
use crate::utils_test::must::must;
use crate::utils_test::probe::{
    CHUNKS, ENTRY_AT, block_of, chunk_reads, close, closed, fill, flip, forge, newest_table,
    one_unconfirmed, repair_with, rewritten, sum_of, unconfirmed, unreadable, with_wide_log,
    written,
};
use crate::utils_test::review::{close_settled, op_1_unconfirmed_of};
use longshore_common::io::{Completion, Io, Token};
use longshore_common::sim::{DiskFaults, PlacedFault};
use longshore_file::check::Kind;
use ultragraphdb_tool_bdd::{Context, TestError, TestResult};
use ultragraphdb_transactions_wal::{Copies, Event, Format, Plain, PlainBody, Policy, TestRig};

/// Bytes of a block of the rig's pool.
const BLOCK: u32 = TestRig::BLOCK;

// From `units/mutants/busy.rs`:
// The count of the set's operations in flight, which a close waits on:
// a repair's walk, whose reads and writes in place go out beside the
// entry writes of the other logs, counts each of its own, so that its
// completions do not take the count of another's.

/// Turn the set until nothing is in flight in the backend, taking its
/// events as it reports them, but keep back from it the completion of
/// the operation under `token`: to the set it is still in flight. The
/// events, and the completion kept back.
fn settle_without(rig: &mut TestRig, token: Token) -> TestResult<(Vec<Event>, Option<Completion>)> {
    let mut kept = None;
    let mut events = Vec::new();
    for _ in 0..10_000 {
        let wait = rig.io().outstanding() > 0;
        rig.tick(wait)?;
        while let Some(c) = rig.next_completion() {
            if c.token() == token {
                kept = Some(c);
            } else {
                let _: bool = rig.call(|logs, io, x| logs.on_completion(io, x, c));
            }
        }
        rig.call(|logs, io, x| logs.poll(io, x));
        events.append(&mut rig.drain());
        rig.call(|logs, io, x| logs.poll(io, x));
        if rig.io().outstanding() == 0 {
            return Ok((events, kept));
        }
    }
    Err(TestError::new(format!("the set did not settle")))
}

/// A close asked while another log's entry write is in flight, as a
/// repair's walk reads on and writes in place: the set closes only once
/// that write has landed and a barrier has made it durable (`open.rs`'s
/// `scan_read` and `walk.rs`'s `walk_write`, each counting its operation
/// in `busy`: uncounted, the walk's completions bring the count to 0
/// while the entry write is out, and the close goes ahead of it).
#[test]
fn a_close_waits_for_an_entry_written_beside_a_repairs_walk() -> TestResult {
    let (mut rig, held) = held_at_two()?;
    let other = rig.add(8)?;
    let parent = sum_of(&mut rig, held, 2)?;
    let _: u64 = rig.append(other, 100, 1)?;
    let entry = (rig.io().at(rig.submitted() - 1)).context("the entry write")?;
    assert_eq!(entry.describe().0, Kind::WriteSpans, "{entry:?}");
    assert_eq!(repair_with(&mut rig, held, (100, 3), 3, parent)?, Ok(()));
    must(rig.call(|logs, io, x| logs.close(io, x)), "close")?;
    let (mut events, kept) = settle_without(&mut rig, entry.token())?;
    let kept = (kept).context("the entry write's completion")?;
    assert!(!events.contains(&Event::Closed), "{events:?}");
    let _: bool = rig.call(|logs, io, x| logs.on_completion(io, x, kept));
    events.append(&mut rig.settle()?);
    assert_eq!(events.last(), Some(&Event::Closed), "{events:?}");
    let flushed = Event::Flushed { log: other, op: 1 };
    assert!(
        TestRig::of_log(&events, other).contains(&flushed),
        "{events:?}"
    );
    let opening = rig.open(Policy::Report)?;
    let (_, report) = TestRig::opened(&opening, other.slot())?;
    assert_eq!((report.prefix(), report.held()), (1, false), "{report:?}");
    Ok(())
}

// From `units/mutants/opening.rs`:
// What an opening reads, writes and syncs, and in which order.

/// Drive `rig` until nothing is in flight, routing what completes one
/// completion at a time and polling after each, and check every sync the
/// set submits: no write it submitted before is then still in flight to
/// it. The events, and the syncs seen.
fn settle_checking_syncs(rig: &mut TestRig) -> TestResult<(Vec<Event>, usize)> {
    let mut done: Vec<u64> = Vec::new();
    let start = rig.submitted();
    let mut seen = start;
    let mut syncs = 0;
    for _ in 0..10_000 {
        let wait = rig.io().outstanding() > 0;
        rig.tick(wait)?;
        while let Some(c) = rig.next_completion() {
            let answered = rig.io().since(0).filter(|s| s.token() == c.token()).last();
            done.push((answered).context("the operation answered")?.number());
            let _: bool = rig.call(|logs, io, x| logs.on_completion(io, x, c));
            rig.call(|logs, io, x| logs.poll(io, x));
            for s in rig
                .io()
                .since(seen)
                .filter(|s| s.describe().0 == Kind::Sync)
            {
                syncs += 1;
                let flying = rig
                    .io()
                    .since(start)
                    .take_while(|w| w.number() < s.number())
                    .filter(|w| w.describe().0 == Kind::Write)
                    .find(|w| !done.contains(&w.number()));
                assert!(flying.is_none(), "a sync with {flying:?} in flight");
            }
            seen = rig.submitted();
        }
        rig.call(|logs, io, x| logs.poll(io, x));
        if rig.io().outstanding() == 0 {
            return Ok((rig.drain(), syncs));
        }
    }
    Err(TestError::new(format!("the set did not settle")))
}

/// An opening writes again what it read and syncs only once every walk
/// has ended (`walk.rs`'s `walks_step`): of a log of eight entries, each
/// a block and each a read of its own, the walk is long, and the log is
/// judged by where it ended, whole.
#[test]
fn an_opening_settles_after_its_walks_have_ended() -> TestResult {
    let (mut rig, log) = closed(8)?;
    let from = rig.submitted();
    must(
        rig.call(|logs, io, x| logs.open(io, x, "/pool", Policy::Report)),
        "open",
    )?;
    let (events, syncs) = settle_checking_syncs(&mut rig)?;
    assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
    // The check of each sync against the writes in flight ran at least once.
    assert!(syncs >= 1, "the opening synced {syncs} times");
    let (_, report) = TestRig::opened(&events, log.slot())?;
    assert_eq!((report.prefix(), report.held()), (8, false), "{report:?}");
    // No read of the chunks after the opening's first write.
    let ops: Vec<_> = rig.io().since(from).map(|s| s.describe()).collect();
    let first_write = ops.iter().position(|d| d.0 == Kind::Write);
    let last_chunk_read = ops.iter().rposition(|d| {
        let block = d.2.map_or(0, |o| o / u64::from(rig.block()));
        d.0 == Kind::Read && (CHUNKS.0..CHUNKS.1).contains(&block)
    });
    assert!(last_chunk_read < first_write, "{ops:?}");
    Ok(())
}

/// A walk whose read of the entry it looks for does not verify reads the
/// entry's first block alone, and goes on with the blocks its header
/// names only if that header is the one it looks for (`walk.rs`'s
/// `walk_header`): a header of the log's own, chained to the parent the
/// walk expects but of another op, ends the walk there, after two reads
/// and not three.
#[test]
fn a_walk_reads_no_further_on_a_header_of_another_op() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 5000, fill)?;
    }
    let _: Vec<Event> = rig.settle()?;
    must(rig.call(|logs, io, x| logs.close(io, x)), "close")?;
    assert_eq!(rig.settle()?.last(), Some(&Event::Closed));
    // The table names op 2 as the log's first, at op 1's place, whose
    // header has the parent the table names: only its op differs.
    let newest = newest_table(&rig)?;
    forge(&mut rig, newest, &[(ENTRY_AT + 24, 0x03)])?;
    let from = rig.submitted();
    let events = rig.open(Policy::Report)?;
    let (_, report) = TestRig::opened(&events, log.slot())?;
    assert_eq!((report.first(), report.held()), (2, true), "{report:?}");
    assert_eq!(report.prefix(), 1, "{report:?}");
    let first = CHUNKS.0;
    let reads: Vec<_> = chunk_reads(&rig, from)
        .into_iter()
        .filter(|r| r.0 == first)
        .collect();
    assert_eq!(reads, [(first, first + 2), (first, first + 1)]);
    Ok(())
}

/// A walk whose first block holds a header of the entry it looks for,
/// sealed and chained as the walk expects, but naming a size above the
/// largest its class takes, ends there, after two reads and not three
/// (`walk.rs`'s `walk_header`: a size is taken only if it is at least the
/// header and at most the class's largest entry).
#[test]
fn a_walk_reads_no_further_on_a_header_too_large_for_its_class() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    fill(&mut rig, log, 3)?;
    let extent = (rig.x_mut().take()).context("an extent to read into")?;
    let into = (extent, 0, 2 * BLOCK);
    must(
        rig.call(|logs, io, x| logs.read(io, x, log, 1, into)),
        "read",
    )?;
    let read = rig.settle()?;
    assert!(
        matches!(
            read[..],
            [Event::Read {
                result: Ok(100),
                ..
            }]
        ),
        "{read:?}"
    );
    let entry = rig.io_mut().buf(extent.buf())[..100].to_vec();
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    close(&mut rig)?;
    // Op 1 sealed again as it was, but for a size of three blocks: the
    // class takes two at most.
    let mut forged = entry.clone();
    forged[40..44].copy_from_slice(&(3 * BLOCK).to_le_bytes());
    let mut body = PlainBody::default();
    Plain::body_add(&mut body, &entry[64..]);
    Plain::seal(&mut forged[..64], &body, 1, Plain::parent(&entry), 7);
    assert!(Plain::header_holds(&forged));
    for (at, (was, now)) in entry.iter().zip(&forged).enumerate().take(64) {
        for bit in (0..8u8).filter(|bit| (was ^ now) & (1 << bit) != 0) {
            flip(&mut rig, block_of(1), at, bit)?;
        }
    }
    let from = rig.submitted();
    let events = rig.open(Policy::Report)?;
    assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
    assert_eq!(TestRig::opened(&events, log.slot())?.1.prefix(), 0);
    let first = block_of(1);
    let reads: Vec<_> = chunk_reads(&rig, from)
        .into_iter()
        .filter(|r| r.0 == first)
        .collect();
    assert_eq!(reads, [(first, first + 2), (first, first + 1)]);
    Ok(())
}

// From `units/reopen.rs`:
// Opening (contract C7, C13): a restart reads only what the table names,
// finds everything reported flushed, takes nothing beyond the target or
// beyond a truncation, and holds a log whose table promises more than
// the disk gives.

#[test]
fn nothing_beyond_a_truncation_returns_whatever_is_appended_since() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    for fill in 1..=6 {
        let _: u64 = rig.append(log, 100, fill)?;
    }
    let _: Vec<Event> = rig.settle()?;
    assert_eq!(rig.call(|logs, io, x| logs.truncate(io, x, log, 3)), Ok(()));
    assert_eq!(rig.settle()?, vec![Event::Truncated { log }]);
    // The same entries again, byte for byte, as far as op 5: op 6 of
    // before still lies after them on the disk, and chains to them.
    for fill in 4..=5 {
        let _: u64 = rig.append(log, 100, fill)?;
    }
    let _: Vec<Event> = rig.settle()?;
    rig.power_loss();
    let events = rig.open(Policy::Report)?;
    let (again, report) = TestRig::opened(&events, log.slot())?;
    assert_eq!((report.prefix(), report.target()), (5, 5));
    assert!(!report.held());
    assert_eq!(rig.logs().last(again), Ok(5));
    Ok(())
}

#[test]
fn an_intact_tail_is_taken_and_confirmed() -> TestResult {
    let (mut rig, log) = one_unconfirmed()?;
    rig.power_loss();
    let events = rig.open(Policy::Report)?;
    let (again, report) = TestRig::opened(&events, log.slot())?;
    assert!(!report.held());
    assert_eq!(
        (report.flushed(), report.target(), report.prefix()),
        (0, 1, 1)
    );
    assert_eq!(rig.logs().flushed(again), Ok(1));
    // Opening's barrier confirmed it: the next opening sees it flushed.
    rig.power_loss();
    let next = rig.open(Policy::Report)?;
    let (_, confirmed) = TestRig::opened(&next, log.slot())?;
    assert_eq!((confirmed.flushed(), confirmed.target()), (1, 1));
    Ok(())
}

// From `units/review/opening.rs`:
// The review's findings on opening: reads that fail once, the pass that
// writes again what it read, syncs that fail, an unreadable block next
// to an intact entry, nothing read beyond the target, and the set's own
// events not taken.

/// R4: the entry is read once while opening, and written again from the
/// buffer it was verified in. A bit flipped in that read fails its
/// verification, the place is read again, and nothing flipped is written
/// back: the entry reads whole after the opening and after a power loss.
#[test]
#[expect(
    clippy::let_underscore_must_use,
    clippy::let_underscore_untyped,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
fn r4_a_flipped_read_is_read_again_and_never_written_back() -> TestResult {
    let (mut rig, log) = op_1_unconfirmed_of(BLOCK)?;
    rig.power_loss();
    must(
        rig.call(|logs, io, x| logs.open(io, x, "/pool", Policy::Report)),
        "open",
    )?;
    let entry_at = 4 * u64::from(BLOCK);
    let mut seen = 0;
    let mut armed = false;
    let mut events = Vec::new();
    for _ in 0..200 {
        let before = rig.io().submitted();
        rig.turn()?;
        events.append(rig.events_mut());
        if armed {
            rig.io_mut().inner_mut().set_disk_faults(DiskFaults::NONE);
            armed = false;
        }
        let subs: Vec<_> = rig.io().since(before).map(|s| s.describe()).collect();
        for (k, _, off) in subs {
            if k == Kind::Read && off == Some(entry_at) {
                seen += 1;
                if seen == 1 {
                    rig.io_mut()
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
        rig.io().inner().disk_fault_counters()
    );
    // The flip fell on the entry's read, and the place was read again.
    assert_eq!(rig.io().inner().disk_fault_counters().bit_flip(), 1);
    assert_eq!(
        seen, 2,
        "the entry read again after its read failed to verify"
    );
    let (again, report) = TestRig::opened(&events, log.slot())?;
    assert!(!report.held());
    let (extent, _) = rig.entry(100, 0)?;
    must(
        rig.call(|logs, io, x| logs.read(io, x, again, 1, (extent, 0, BLOCK))),
        "read",
    )?;
    let read = rig.settle()?;
    let _ = rig.x_mut().release(extent);
    rig.power_loss();
    let next = rig.open(Policy::Report)?;
    let (_, after) = TestRig::opened(&next, log.slot())?;
    assert!(
        !after.held() && after.prefix() == report.prefix(),
        "{after:?}"
    );
    assert!(
        matches!(read[..], [Event::Read { result: Ok(_), .. }]),
        "an entry opening reported is corrupt: {read:?}"
    );
    Ok(())
}

/// R9: an unreadable sector in the entry after an intact one.
#[test]
#[expect(
    clippy::let_underscore_must_use,
    clippy::let_underscore_untyped,
    clippy::shadow_unrelated,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
fn r9_an_unreadable_block_takes_the_entry_before_it_too() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    for fill in 1..=5 {
        let _: u64 = rig.append(log, 100, fill)?;
    }
    let _ = rig.settle()?;
    // make op 3's block unreadable: a read of it fails and the sector stays bad
    let extent = rig.x_mut().take().context("an extent")?;
    rig.io_mut()
        .inner_mut()
        .set_disk_faults(DiskFaults::NONE.with_read_error(1_000_000));
    must(
        rig.call(|logs, io, x| logs.read(io, x, log, 3, (extent, 0, BLOCK))),
        "read",
    )?;
    let ev = rig.settle()?;
    rig.io_mut().inner_mut().set_disk_faults(DiskFaults::NONE);
    eprintln!("R9 read of op 3: {ev:?}");
    // op 2 itself reads
    must(
        rig.call(|logs, io, x| logs.read(io, x, log, 2, (extent, 0, BLOCK))),
        "read",
    )?;
    let ev = rig.settle()?;
    eprintln!("R9 read of op 2: {ev:?}");
    let _ = rig.x_mut().release(extent);
    let _ = close_settled(&mut rig)?;
    let events = rig.open(Policy::Report)?;
    let (_, report) = TestRig::opened(&events, 0)?;
    eprintln!("R9 {report:?} missing {:?}", report.missing());
    assert_eq!(report.prefix(), 2, "op 2 is intact");
    Ok(())
}

/// R11: nothing beyond t is read.
#[test]
fn r11_nothing_beyond_the_target_is_read() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    for fill in 1..=5 {
        let _: u64 = rig.append(log, 2 * BLOCK, fill)?;
        let _: Vec<Event> = rig.settle()?;
    }
    let _: u64 = rig.append(log, 100, 6)?;
    rig.land_together()?; // op 6 written, no table block names it
    rig.power_loss();
    let n = rig.io().submitted();
    let events = rig.open(Policy::Report)?;
    let (_, report) = TestRig::opened(&events, 0)?;
    // chunk 0 = blocks 4..12 (ops 1-4), chunk 1 = blocks 12..20: op 5 at 12..14, op 6 at 14
    let mut worst = 0u64;
    for s in rig.io().since(n) {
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
    Ok(())
}

// From `units/walk.rs`:
// The walk (contract C7): what it reads of a log and what it leaves
// unread, the entries it takes at the two ends the table holds, and what
// it writes again of what it took.

// C7: every entry a repair's walk takes above `F` is written again in place.
#[test]
fn a_repair_writes_again_what_its_walk_takes() -> TestResult {
    let (mut rig, log) = unconfirmed(0, 3)?;
    flip(&mut rig, block_of(1), 90, 2)?;
    rig.power_loss();
    let events = rig.open(Policy::Report)?;
    let (held, report) = TestRig::opened(&events, log.slot())?;
    assert!(report.held(), "{report:?}");
    assert_eq!((report.prefix(), report.unjudged()), (0, Some((1, 3))));
    let from = rig.submitted();
    assert_eq!(repair_with(&mut rig, held, (100, 1), 1, 0)?, Ok(()));
    let repaired = Event::Repaired {
        log: held,
        prefix: 3,
    };
    assert_eq!(rig.settle()?, vec![repaired]);
    assert_eq!(written(&rig, from, Kind::WriteSpans), vec![block_of(1)]);
    // Ops 2 and 3 lie intact beyond it, and no table shows them flushed.
    assert_eq!(rewritten(&rig, from), vec![block_of(2), block_of(3)]);
    Ok(())
}

// C7: a block beyond an entry cannot take the entry with it.
#[test]
fn a_block_beyond_an_entry_does_not_take_the_entry_with_it() -> TestResult {
    // The walk's first read of an entry of two blocks reaches the block
    // after it; its next is of the entry's first block alone.
    let (mut rig, log) = with_wide_log()?;
    let _: u64 = rig.append(log, 2 * BLOCK, 1)?;
    let _: u64 = rig.append(log, 100, 2)?;
    let _: Vec<Event> = rig.settle()?;
    unreadable(&mut rig, log, 2)?;
    close(&mut rig)?;
    let events = rig.open(Policy::Report)?;
    let (_, report) = TestRig::opened(&events, log.slot())?;
    assert!(report.held(), "{report:?}");
    assert_eq!(report.prefix(), 1, "op 1 is intact: {report:?}");
    assert_eq!(report.missing(), Some((2, 2)));
    Ok(())
}

// C7, W4, W11: the walk arrives at `t` only with `t`'s `sum`.
#[test]
fn a_voided_entry_is_not_taken_for_the_one_a_lost_write_left_out() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    fill(&mut rig, log, 3)?;
    assert_eq!(rig.call(|logs, io, x| logs.truncate(io, x, log, 2)), Ok(()));
    assert_eq!(rig.settle()?, vec![Event::Truncated { log }]);
    // Another op 3, of the size of the first and at its place.
    let lost = rig.submitted();
    rig.io_mut()
        .inner_mut()
        .place_disk_fault(lost + 1, PlacedFault::LostSilent);
    assert_eq!(rig.append(log, 100, 9)?, 3);
    assert_eq!(
        rig.io().at(lost).map(|s| s.describe().0),
        Some(Kind::WriteSpans)
    );
    let flushed = rig.settle()?;
    assert!(
        flushed.contains(&Event::Flushed { log, op: 3 }),
        "{flushed:?}"
    );
    // The op 3 of before lies where the table places its op 3, and chains
    // to op 2 as that one does.
    let events = rig.reopen(Policy::Report)?;
    let (_, report) = TestRig::opened(&events, log.slot())?;
    assert!(report.held(), "{report:?}");
    assert_eq!((report.prefix(), report.missing()), (2, Some((3, 3))));
    Ok(())
}

// C7: the entry with op `F` or `t` is taken only with its `sum` and place.
#[test]
fn the_entries_at_the_tables_two_ends_are_taken_only_with_its_sum_and_place() -> TestResult {
    // In an entry of the table: `F`'s `sum` and the block of its place,
    // `t`'s `sum` and the block of its place. `F` is op 2 and ends at
    // block 2 of its chunk, `t` is op 3 and ends at block 3.
    let cases = [
        ("the sum of F", (56, 1), 1),
        ("the place of F", (104, 2 ^ 1), 1),
        ("the sum of t", (80, 1), 2),
        ("the place of t", (112, 3 ^ 4), 2),
    ];
    for (what, (at, bits), prefix) in cases {
        let (mut rig, log) = unconfirmed(2, 1)?;
        rig.power_loss();
        // The table names another entry there than the one that lies
        // there, in a block that verifies.
        let newest = newest_table(&rig)?;
        forge(&mut rig, newest, &[(ENTRY_AT + at, bits)])?;
        let events = rig.open(Policy::Report)?;
        let (_, report) = TestRig::opened(&events, log.slot())?;
        assert_eq!(report.table(), Copies::Two, "{what}: {report:?}");
        assert_eq!((report.flushed(), report.target()), (2, 3), "{what}");
        assert!(report.held(), "{what}: {report:?}");
        assert_eq!(report.prefix(), prefix, "{what}: {report:?}");
    }
    // The same pool with its table as it was written opens whole.
    let (mut rig, log) = unconfirmed(2, 1)?;
    rig.power_loss();
    let events = rig.open(Policy::Report)?;
    let (_, report) = TestRig::opened(&events, log.slot())?;
    assert_eq!((report.held(), report.prefix()), (false, 3), "{report:?}");
    Ok(())
}

// C7: beyond `t` nothing is read.
#[test]
fn no_read_of_the_walk_reaches_beyond_the_targets_place() -> TestResult {
    // Entries of one block, in a class whose entries are up to two.
    let (mut rig, log) = closed(3)?;
    let from = rig.submitted();
    let events = rig.open(Policy::Report)?;
    let (_, report) = TestRig::opened(&events, log.slot())?;
    assert_eq!((report.held(), report.prefix()), (false, 3), "{report:?}");
    let end = block_of(3) + 1;
    let reads = chunk_reads(&rig, from);
    assert_eq!(reads.iter().map(|r| r.0).min(), Some(block_of(1)));
    assert_eq!(reads.iter().map(|r| r.1).max(), Some(end), "{reads:?}");
    Ok(())
}
