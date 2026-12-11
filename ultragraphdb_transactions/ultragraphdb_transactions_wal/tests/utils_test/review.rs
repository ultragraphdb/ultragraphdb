// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What the reproductions of the independent review of the opening and
//! repair code share: a close whose events are given back, a log whose op
//! 1 a barrier made durable and no barrier confirmed, the syncs of an
//! opening and an opening that fails at one of them, and an opening that
//! read neither copy of some blocks. Like the reproductions, they are kept
//! close to how the reviewer wrote them, prints included; where that meets
//! a lint of style, the function is excused from it.

use crate::utils_test::must::must;
use longshore_common::sim::PlacedFault;
use longshore_file::FileError;
use longshore_file::check::Kind;
use ultragraphdb_tool_bdd::{TestError, TestResult};
use ultragraphdb_transactions_wal::{Event, Log, Policy, TestRig, WalError, WalErrorEnum};

/// Bytes of a block of the rig's pool.
const BLOCK: u32 = TestRig::BLOCK;

pub fn close_settled(rig: &mut TestRig) -> TestResult<Vec<Event>> {
    must(rig.call(|logs, io, x| logs.close(io, x)), "close_settled")?;
    Ok(rig.settle()?)
}

/// A log whose op 1 a barrier made durable, with the confirming barrier
/// not yet started: its newest table entry shows op 1 as its target
/// alone.
pub fn op_1_unconfirmed() -> TestResult<(TestRig, Log)> {
    op_1_unconfirmed_of(100)
}

pub fn op_1_unconfirmed_of(size: u32) -> TestResult<(TestRig, Log)> {
    let (mut rig, log) = TestRig::with_log()?;
    let _: u64 = rig.append(log, size, 1)?;
    rig.land_together()?;
    rig.call(|logs, io, x| logs.poll(io, x));
    rig.land_together()?;
    rig.land_together()?;
    assert_eq!(rig.logs().flushed(log), Ok(1));
    Ok((rig, log))
}

/// The syncs of an opening of a log [`op_1_unconfirmed`] left, after a power
/// loss, counted from the opening's first operation: the one after its
/// writing again of what it read, and the one of its barrier.
pub fn openings_syncs() -> TestResult<Vec<u64>> {
    let (mut twin, _) = op_1_unconfirmed()?;
    twin.power_loss();
    let n = twin.io().submitted();
    let events = twin.open(Policy::Report)?;
    assert_eq!(events.last(), Some(&Event::Ready));
    let syncs: Vec<u64> = twin
        .io()
        .since(n)
        .filter(|s| s.describe().0 == Kind::Sync)
        .map(|s| s.number() - n)
        .collect();
    assert_eq!(syncs.len(), 2, "settle sync, barrier sync");
    Ok(syncs)
}

/// An opening whose sync `which` (0, after the writing again; 1, of its
/// barrier) fails reports `Failed` alone, poisons nothing and leaves the
/// set empty; the next opening finds the log as the power loss left it.
#[expect(
    clippy::shadow_unrelated,
    reason = "a review's reproduction of what it found, kept as the reviewer wrote it"
)]
pub fn a_failed_sync_while_opening(which: usize) -> TestResult {
    let syncs = openings_syncs()?;
    let (mut rig, log) = op_1_unconfirmed()?;
    rig.power_loss();
    let n = rig.io().submitted();
    rig.io_mut()
        .inner_mut()
        .place_disk_fault(n + syncs[which] + 1, PlacedFault::Fail);
    let events = rig.open(Policy::Report)?;
    assert!(
        matches!(
            events[..],
            [Event::Failed(WalError(WalErrorEnum::File(
                FileError::SyncFailed { .. }
            )))]
        ),
        "{events:?}"
    );
    let events = rig.open(Policy::Report)?;
    assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
    let (again, report) = TestRig::opened(&events, log.slot())?;
    assert_eq!((report.prefix(), report.held()), (1, false), "{report:?}");
    assert_eq!(rig.logs().flushed(again), Ok(1));
    Ok(())
}

/// A pool made by `setup`, closed, then opened with every read of the
/// blocks `blocks` failing; what that opening reported. Each failed read
/// is read once more, so the faults are found one run at a time on a
/// pool made again the same way.
pub fn opened_unread(
    setup: fn() -> TestResult<TestRig>,
    blocks: &[u64],
) -> TestResult<(TestRig, Vec<Event>)> {
    let mut failing: Vec<u64> = Vec::new();
    for _ in 0..16 {
        let mut rig = setup()?;
        let n = rig.io().submitted();
        for &rel in &failing {
            rig.io_mut()
                .inner_mut()
                .place_disk_fault(n + rel + 1, PlacedFault::Fail);
        }
        let events = rig.open(Policy::Report)?;
        let next = rig.io().since(n).find(|s| {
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
                return Ok((rig, events));
            }
        }
    }
    Err(TestError::new(format!(
        "the reads of {blocks:?} were not all failed"
    )))
}
