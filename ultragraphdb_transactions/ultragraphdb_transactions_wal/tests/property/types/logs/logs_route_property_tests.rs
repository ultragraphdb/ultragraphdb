// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A disk that faults at random (short writes, failed syncs, misdirected
//! and torn writes) under a log's appends, records, truncations, trims,
//! resets, closes and power losses: no `Landed` or `Flushed` of op 0, no
//! `Flushed` or change of a log after `Poisoned`, and a poisoned set's
//! close writes nothing.

use crate::utils_test::must::must;
use crate::utils_test::set_draw::{cases, flag, ignore, int, int32};
use crate::utils_test::set_entries::opened_logs;
use crate::utils_test::set_rig::{BLOCK, Rig, Shape};
use hegel::TestCase;
use hegel::generators as gs;
use longshore_common::sim::DiskFaults;
use ultragraphdb_tool_bdd::TestResult;
use ultragraphdb_transactions_wal::{Event, Log, LogClass, Policy};

/// What a run has seen: whether the set is poisoned, and the highest op
/// flushed.
#[derive(Default)]
struct Seen {
    poisoned: bool,
    flushed: u64,
}

fn check_events(events: &[Event], seen: &mut Seen) {
    for &e in events {
        match e {
            Event::Poisoned(_) => seen.poisoned = true,
            Event::Flushed { op, .. } => {
                assert_ne!(op, 0, "Flushed of op 0");
                assert!(!seen.poisoned, "Flushed after Poisoned");
                seen.flushed = seen.flushed.max(op);
            }
            Event::Landed { op, .. } => assert_ne!(op, 0, "Landed of op 0"),
            Event::Added { .. }
            | Event::Truncated { .. }
            | Event::Trimmed { .. }
            | Event::Reset { .. }
            | Event::Removed { .. }
            | Event::RecordSet { .. }
            | Event::Repaired { .. } => {
                assert!(!seen.poisoned, "{e:?} after Poisoned");
            }
            Event::Ready
            | Event::Failed(_)
            | Event::Closed
            | Event::Read { .. }
            | Event::Dropped { .. }
            | Event::Opened { .. }
            | Event::Unreadable { .. } => {}
        }
    }
}

/// The first log an opening reported, if it got to `Ready`.
fn first_opened(events: &[Event]) -> Option<Log> {
    if events.contains(&Event::Ready) {
        opened_logs(events).first().map(|&(l, _)| l)
    } else {
        None
    }
}

/// Open the pool with `policy`, its events held to the run's checks; the
/// first log it reported.
fn open(rig: &mut Rig, policy: Policy, seen: &mut Seen) -> TestResult<Option<Log>> {
    let opened = rig.open("/pool", policy)?;
    check_events(&opened, seen);
    Ok(first_opened(&opened))
}

/// Close the set and, if it closed, open it again: a poisoned set's
/// close writes nothing. The close's events and the opening's are held
/// to the run's checks as every step's are.
fn close_and_open(rig: &mut Rig, log: &mut Option<Log>, seen: &mut Seen) -> TestResult {
    let before = rig.submitted();
    if rig.logs.close(&mut rig.io, &mut rig.x).is_ok() {
        let events = rig.settle()?;
        if seen.poisoned {
            assert_eq!(rig.writes_since(before), 0, "a poisoned close wrote");
        }
        check_events(&events, seen);
        if events.contains(&Event::Closed) {
            seen.poisoned = false;
            *log = open(rig, Policy::Alone, seen)?;
        }
    }
    Ok(())
}

/// One step of a run, by `act`.
fn step(rig: &mut Rig, act: u8, log: &mut Option<Log>, seen: &mut Seen) -> TestResult {
    match (act, *log) {
        (0..=3, Some(l)) => {
            let _: Option<u64> = rig.append(l, 200, act)?;
        }
        (4, _) => {
            let _: bool = rig.step_once(true)?;
        }
        (5, Some(l)) => {
            ignore(rig.logs.set_record(&mut rig.io, &mut rig.x, l, b"chaos"));
        }
        (6, Some(l)) => {
            if let Ok(last) = rig.logs.last(l)
                && last > 0
            {
                ignore(rig.logs.truncate(&mut rig.io, &mut rig.x, l, last - 1));
            }
        }
        (7, Some(l)) => {
            if let (Ok(fl), Ok(bg)) = (rig.logs.flushed(l), rig.logs.beginning(l))
                && fl >= bg
            {
                ignore(rig.logs.trim(&mut rig.io, &mut rig.x, l, bg));
            }
        }
        (8, Some(l)) => {
            let after = seen.flushed + 5;
            ignore(rig.logs.reset(&mut rig.io, &mut rig.x, l, after, 0));
        }
        (9, _) => close_and_open(rig, log, seen)?,
        (10.., _) => {
            rig.power_loss();
            seen.poisoned = false;
            *log = open(rig, Policy::Report, seen)?;
        }
        (_, None) => {}
    }
    Ok(())
}

/// Fault rates of up to 12% of writes short and 8% of syncs failed,
/// writes misdirected or torn; five to thirty steps.
#[hegel::test(cases(120))]
fn simdisk_chaos_preserves_poison_and_event_invariants(tc: TestCase) {
    assert_eq!(chaos(&tc), Ok(()));
}

/// The run of [`simdisk_chaos_preserves_poison_and_event_invariants`]:
/// what cannot go on fails it.
fn chaos(tc: &TestCase) -> TestResult {
    let class = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK))
        .with_chunks(3)
        .with_entries(16);
    let mut rig = Rig::with_shape(&Shape {
        seed: int(tc, 1, 100_000),
        classes: &[class],
        chunk_blocks: 6,
        chunks: 6,
        sector: 512,
        writes: 4,
        reads: 2,
        durable_writes: false,
    })?;
    assert!(rig.create("/pool")?.contains(&Event::Ready));
    let mut log = Some(must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 1), "add")?);
    let _: Vec<Event> = rig.settle()?;
    let faults = DiskFaults::NONE
        .with_any_sectors(flag(tc))
        .with_short_write(int32(tc, 0, 120_000))
        .with_sync_fail(int32(tc, 0, 80_000))
        .with_misdirected_write(int32(tc, 0, 80_000))
        .with_torn_silent(int32(tc, 0, 80_000));
    rig.set_disk_faults(faults);
    let acts = tc.draw(
        gs::vecs(gs::integers::<u8>().min_value(0).max_value(11))
            .min_size(5)
            .max_size(30),
    );
    let mut seen = Seen::default();
    for act in acts {
        step(&mut rig, act, &mut log, &mut seen)?;
        let events = rig.drain_events();
        check_events(&events, &mut seen);
    }
    Ok(())
}
