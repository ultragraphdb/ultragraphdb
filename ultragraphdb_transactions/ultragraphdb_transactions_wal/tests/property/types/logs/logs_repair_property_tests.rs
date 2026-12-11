// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A held log's repair walk, after a sync failed, leaves every entry it
//! vouched for durable.

use crate::utils_test::must::must;
use crate::utils_test::set_draw::{cases, flag, int};
use crate::utils_test::set_entries::opened_logs;
use crate::utils_test::set_rig::{BLOCK, Rig, release, rig_of};
use hegel::TestCase;
use longshore_common::io::Io;
use longshore_common::sim::PlacedFault;
use longshore_file::Span;
use ultragraphdb_tool_bdd::{Context, TestResult};
use ultragraphdb_transactions_wal::{Event, Format, Log, Plain, Policy};

/// A log of six entries, appended one at a time, with their sums.
fn six_entries(seed: u64) -> TestResult<(Rig, Log, Vec<u128>)> {
    let mut rig = rig_of(seed, 8, 4096)?;
    assert!(rig.create("/pool")?.contains(&Event::Ready));
    let log = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 42), "add")?;
    let _: Vec<Event> = rig.settle()?;
    let mut sums = vec![0u128];
    for op in 1u64..=6 {
        let tag = u8::try_from(op).unwrap_or(0);
        let (ext, len) = rig.entry(200, tag)?;
        let spans = [Span::Extent {
            extent: ext,
            at: 0,
            len,
        }];
        let got = must(
            rig.logs.append(&mut rig.io, &mut rig.x, log, &spans),
            "append",
        )?;
        assert_eq!(got, op);
        sums.push(Plain::sum(&rig.io.buf(ext.buf())[..Plain::HEADER]));
        release(&mut rig.x, ext)?;
        let _: Vec<Event> = rig.settle()?;
    }
    Ok((rig, log, sums))
}

/// Repair op `op` of `log` with the entry it was, of sum parent `parent`.
fn repair(rig: &mut Rig, log: Log, op: u64, parent: u128) -> TestResult {
    let tag = u8::try_from(op).unwrap_or(0);
    let (ext, len) = rig.sealed(200, tag, op, parent, 42)?;
    let spans = [Span::Extent {
        extent: ext,
        at: 0,
        len,
    }];
    must(
        rig.logs.repair(&mut rig.io, &mut rig.x, log, &spans),
        "repair",
    )?;
    release(&mut rig.x, ext)
}

/// Settle turn by turn: the events, and whether the set was poisoned and
/// then wrote anything in a later turn.
fn settle_watching(rig: &mut Rig) -> TestResult<(Vec<Event>, bool)> {
    let mut events = Vec::new();
    let mut poisoned_at = None;
    let mut idle = 0;
    while idle <= 6 {
        let moved = rig.step_once(true)?;
        let turn = core::mem::take(&mut rig.events);
        if poisoned_at.is_none() && turn.iter().any(|e| matches!(e, Event::Poisoned(_))) {
            poisoned_at = Some(rig.submitted());
        }
        events.extend(turn);
        idle = if moved || rig.io.outstanding() > 0 {
            0
        } else {
            idle + 1
        };
        assert!(events.len() < 10_000, "the set did not settle");
    }
    let wrote = poisoned_at.is_some_and(|at| rig.writes_since(at) > 0);
    Ok((events, wrote))
}

/// A poisoned set closes writing nothing.
fn close_poisoned(rig: &mut Rig) -> TestResult {
    let before_close = rig.submitted();
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close poisoned")?;
    let _: Vec<Event> = rig.settle()?;
    assert_eq!(rig.writes_since(before_close), 0, "a poisoned close wrote");
    Ok(())
}

/// Op 5 damaged and repaired, the repair's sync failed: the set is
/// poisoned, writes nothing after, and closes writing nothing. Op 4
/// damaged too, the log opens held at 3. Op 4 repaired: the walk rewrites
/// 5 and 6 and reports the log whole at 6, and a power loss after it
/// keeps all six; or, half the time, an operation of the walk fails, and
/// the set poisoned writes nothing more.
#[hegel::test(cases(60))]
fn held_log_repair_walk_rewrites_nondurable_entries_above_hold_prefix(tc: TestCase) {
    assert_eq!(repair_walk(&tc), Ok(()));
}

/// The case of
/// [`held_log_repair_walk_rewrites_nondurable_entries_above_hold_prefix`]:
/// what cannot go on fails it.
fn repair_walk(tc: &TestCase) -> TestResult {
    let (mut rig, log, sums) = six_entries(int(tc, 1, 100))?;
    let walk_fault = flag(tc).then(|| int(tc, 1, 10));
    must(
        rig.corrupt_bit("/pool", 8 * u64::from(BLOCK) + 100, 1),
        "op 5",
    )?;
    repair(&mut rig, log, 5, sums[4])?;
    rig.place_fault(rig.submitted() + 4, PlacedFault::Fail);
    let (events, wrote) = settle_watching(&mut rig)?;
    if !events.iter().any(|e| matches!(e, Event::Poisoned(_))) {
        return Ok(());
    }
    assert!(!wrote, "a poisoned set wrote: {events:?}");
    close_poisoned(&mut rig)?;
    must(
        rig.corrupt_bit("/pool", 7 * u64::from(BLOCK) + 100, 2),
        "op 4",
    )?;
    let opened = rig.open("/pool", Policy::Report)?;
    let (log2, rep) = *opened_logs(&opened).first().context("the log opened")?;
    assert!(rep.held() && rep.prefix() == 3, "{rep:?}");
    if let Some(k) = walk_fault {
        rig.place_fault(rig.submitted() + k, PlacedFault::Fail);
    }
    repair(&mut rig, log2, 4, sums[3])?;
    let (repaired, walk_wrote) = settle_watching(&mut rig)?;
    if repaired.iter().any(|e| matches!(e, Event::Poisoned(_))) {
        assert!(!walk_wrote, "a poisoned walk wrote on: {repaired:?}");
        return close_poisoned(&mut rig);
    }
    if walk_fault.is_some() {
        // The fault fell where it poisons nothing, or waits beyond the
        // walk: what follows is held only without one.
        return Ok(());
    }
    let whole = Event::Repaired {
        log: log2,
        prefix: 6,
    };
    assert!(repaired.contains(&whole), "{repaired:?}");
    rig.power_loss();
    let again = rig.open("/pool", Policy::Report)?;
    let (_, rep_after) = *opened_logs(&again)
        .first()
        .context("the log opened again")?;
    assert!(
        rep_after.prefix() >= 6 && !rep_after.held(),
        "op 5 lost after Repaired(6): {rep_after:?}"
    );
    Ok(())
}
