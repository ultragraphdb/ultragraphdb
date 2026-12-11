// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A change reports what was earned before it (C10, C12, W7): entries
//! appended, turned some or all of the way without their events taken,
//! then a trim, a truncation or a reset; once the set settles, every op
//! appended has been told landed and flushed, each once and in order,
//! and none it never held. `logs_property_tests` reaches this state
//! rarely; here every case is in it.
//!
//! And a chain of chunks whose ring is no power of two wraps cleanly as
//! trims drop chunks behind the log.

use crate::utils_test::must::must;
use crate::utils_test::set_draw::{cases, int, int32, pick};
use crate::utils_test::set_entries::opened_logs;
use crate::utils_test::set_rig::{BLOCK, Rig, Shape};
use crate::utils_test::set_steps::{add, append_extents, reset, state, trim, truncate};
use hegel::TestCase;
use hegel::generators as gs;
use ultragraphdb_tool_bdd::{Context, TestResult};
use ultragraphdb_transactions_wal::{Event, LogClass, Policy};

#[hegel::test(cases(150))]
fn a_change_reports_what_was_earned_before_it(tc: TestCase) {
    assert_eq!(change_told(&tc), Ok(()));
}

/// The case of [`a_change_reports_what_was_earned_before_it`]: what
/// cannot go on fails it.
fn change_told(tc: &TestCase) -> TestResult {
    let mut st = state(tc)?;
    add(&mut st, false, 1);
    let added = st.rig.settle()?;
    st.check_events(&added)?;
    for _ in 0..int(tc, 1, 6) {
        let (size, tag) = (int(tc, 64, 4096), tc.draw(gs::integers::<u8>()));
        append_extents(&mut st, 0, size as u32, 1, tag)?;
    }
    // Some of the way, or until nothing is in flight; no event taken.
    st.rig.step_no_drain(int(tc, 1, 80) as usize)?;
    match pick(tc, &[0u8, 1, 2]) {
        // Through the last op, when it is flushed: the log is emptied.
        0 => trim(&mut st, 0, 6),
        // To nothing, or keeping some.
        1 => truncate(&mut st, 0, int(tc, 0, 6)),
        _ => reset(&mut st, 0, pick(tc, &[0u64, 3, 20])),
    }
    let events = st.rig.settle()?;
    st.check_events(&events)?;
    st.check_all_told();
    Ok(())
}

/// A log whose class holds a chain of three to seven chunks, two blocks
/// each, appends and trims behind itself past many wraps of the ring;
/// every entry reads back as appended, and after a close the log opens
/// as it was.
#[hegel::test(cases(60))]
fn non_power_of_two_chunk_ring_cycles_cleanly(tc: TestCase) {
    assert_eq!(ring_cycles(&tc), Ok(()));
}

/// The case of [`non_power_of_two_chunk_ring_cycles_cleanly`]: what
/// cannot go on fails it.
fn ring_cycles(tc: &TestCase) -> TestResult {
    let quota = int32(tc, 3, 7);
    let class = LogClass::new(1, 2 * BLOCK, 6 * u64::from(BLOCK))
        .with_chunks(quota)
        .with_entries(16);
    let mut rig = Rig::with_shape(&Shape {
        seed: int(tc, 1, 1000),
        classes: &[class],
        chunk_blocks: 2,
        chunks: quota + 1,
        sector: 512,
        writes: 4,
        reads: 2,
        durable_writes: false,
    })?;
    assert!(rig.create("/pool")?.contains(&Event::Ready));
    let log = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 77), "add")?;
    let _: Vec<Event> = rig.settle()?;
    let rounds = int(tc, 1, 3 * u64::from(quota) + 6);
    for round in 1..=rounds {
        let size = pick(tc, &[2 * BLOCK, BLOCK, BLOCK + 1, 200]);
        let tag = u8::try_from(round % 251).unwrap_or(0);
        let op = rig.append(log, size, tag)?.context("an append")?;
        assert_eq!(op, round);
        let _: Vec<Event> = rig.settle()?;
        let back = must(rig.read(log, op)?, "a read")?;
        assert_eq!((back.size, back.op, back.log), (size, op, 77));
        if round >= 2 {
            must(
                rig.logs.trim(&mut rig.io, &mut rig.x, log, round - 1),
                "trim",
            )?;
            let _: Vec<Event> = rig.settle()?;
        }
    }
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close")?;
    let _: Vec<Event> = rig.settle()?;
    let opened = rig.open("/pool", Policy::Report)?;
    let (log2, rep) = *opened_logs(&opened).first().context("the log opened")?;
    assert!(!rep.held(), "{rep:?}");
    // Trimmed through the op before the last: the last alone is left.
    assert_eq!((rep.first(), rep.prefix()), (rounds, rounds));
    let back = must(rig.read(log2, rounds)?, "a read after opening")?;
    assert_eq!((back.op, back.log), (rounds, 77));
    Ok(())
}
