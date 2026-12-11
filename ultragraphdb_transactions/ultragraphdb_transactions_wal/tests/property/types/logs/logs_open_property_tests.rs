// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A fault placed on one operation of an opening: an opening that heals
//! through a short write leaves a pool that opens, and one whose write
//! fails says so rather than calling it short.

use crate::utils_test::must::must;
use crate::utils_test::set_draw::{cases, flag, ignore, int, pick};
use crate::utils_test::set_rig::{Rig, rig_of};
use hegel::TestCase;
use longshore_common::sim::PlacedFault;
use longshore_file::check::Kind;
use ultragraphdb_tool_bdd::TestResult;
use ultragraphdb_transactions_wal::{Event, Policy, WalError};

/// A pool whose last append was cut off by a power loss and whose header
/// has a bit flipped, not yet opened.
fn cut_off(seed: u64) -> TestResult<Rig> {
    let mut rig = rig_of(seed, 8, 512)?;
    let _: Vec<Event> = rig.create("/pool")?;
    let log = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 7), "add")?;
    let _: Vec<Event> = rig.settle()?;
    for tag in 1u8..=3 {
        let _: Option<u64> = rig.append(log, 200, tag)?;
    }
    let _: Vec<Event> = rig.settle()?;
    let _: Option<u64> = rig.append(log, 200, 4)?;
    rig.step_no_drain(4)?;
    rig.power_loss();
    ignore(rig.corrupt_bit("/pool", 64, 0));
    Ok(rig)
}

/// Which operation of the opening of [`cut_off`]`(seed)` to fault,
/// counted from 1: any of the first 28, or, as often, one of the writes
/// and syncs that an opening without a fault submits (the simulator
/// follows its seed, so the opening submits them again in that order).
fn opening_op(tc: &TestCase, seed: u64) -> TestResult<u64> {
    if flag(tc) {
        return Ok(int(tc, 1, 28));
    }
    let mut dry = cut_off(seed)?;
    let from = dry.submitted();
    let _: Vec<Event> = dry.open("/pool", Policy::Report)?;
    let writes: Vec<u64> = dry
        .io
        .since(from)
        .filter(|s| matches!(s.describe().0, Kind::Write | Kind::WriteSpans | Kind::Sync))
        .map(|s| s.number() - from + 1)
        .collect();
    Ok(if writes.is_empty() {
        int(tc, 1, 28)
    } else {
        pick(tc, &writes)
    })
}

/// The pool of [`cut_off`], opened with a short write or a failed one on
/// one of its operations: after a short write the pool still opens, and
/// a failed write is not reported as a short one.
#[hegel::test(cases(150))]
fn open_faults_resume_short_writes_and_preserve_file_errors(tc: TestCase) {
    assert_eq!(open_faults(&tc), Ok(()));
}

/// The case of [`open_faults_resume_short_writes_and_preserve_file_errors`]:
/// what cannot go on fails it.
fn open_faults(tc: &TestCase) -> TestResult {
    let seed = int(tc, 1, 300);
    let ahead = opening_op(tc, seed)?;
    let short_write = flag(tc);
    let mut rig = cut_off(seed)?;
    let fault = if short_write {
        PlacedFault::ShortWrite
    } else {
        PlacedFault::Fail
    };
    rig.place_fault(rig.submitted() + ahead, fault);
    let before = rig.io.inner().disk_fault_counters();
    let events = rig.open("/pool", Policy::Report)?;
    let after = rig.io.inner().disk_fault_counters();
    if short_write && after.short_write() > before.short_write() && events.contains(&Event::Ready) {
        // `Files` resumes a short write: the pool opens again cleanly.
        must(rig.logs.close(&mut rig.io, &mut rig.x), "close")?;
        let _: Vec<Event> = rig.settle()?;
        let again = rig.open("/pool", Policy::Report)?;
        assert!(
            again.contains(&Event::Ready),
            "after a short write: {again:?}"
        );
    }
    if !short_write && after.placed_fail() > before.placed_fail() {
        assert!(
            !events.contains(&Event::Failed(WalError::short())),
            "a failed write reported as a short one: {events:?}"
        );
    }
    Ok(())
}
