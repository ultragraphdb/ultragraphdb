// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A log's life drawn as a sequence of steps over a pool of two classes:
//! adds, appends of entries in one to three extents or in a page, turns
//! with events taken or left waiting, reads waited for or left in flight,
//! truncations, trims, resets up to `u64::MAX - 2`, removals, records,
//! closes and crashes. After each step the events are held to the model
//! (`set_model`): on a clean disk nothing fails, no `Landed` or `Flushed` is
//! of op 0, every read brings in its op as appended, a refused append
//! leaves the caller's header as it was, and an opening finds what the
//! model has: after a close all of it, after a crash what was told
//! flushed.

use crate::utils_test::set_draw::{cases, flag, int, pick};
use crate::utils_test::set_model::State;
use crate::utils_test::set_rig::{BLOCK, release};
use crate::utils_test::set_steps::{add, append_extents, reset, state, trim, truncate};
use hegel::TestCase;
use hegel::generators as gs;
use longshore_common::io::Io;
use longshore_file::Span;
use ultragraphdb_tool_bdd::TestResult;
use ultragraphdb_transactions_wal::{Format, Plain};

/// The slot a step acts on: one the model has a log in seven times in
/// eight, so that steps meet on logs; else any of the four, the first
/// most often.
fn slot(tc: &TestCase, st: &State) -> usize {
    let held: Vec<usize> = (0..4).filter(|&s| st.logs[s].is_some()).collect();
    if held.is_empty() || int(tc, 0, 7) == 0 {
        return pick(tc, &[0usize, 0, 0, 1, 1, 2, 3]);
    }
    pick(tc, &held)
}

fn byte(tc: &TestCase) -> u8 {
    tc.draw(gs::integers::<u8>())
}

/// The steps, by number, appends, reads, turns without taking events and
/// truncations drawn more often than the rest.
const STEPS: [u8; 21] = [
    0, 1, 1, 1, 1, 2, 2, 3, 3, 4, 5, 5, 5, 6, 6, 7, 8, 9, 10, 11, 12,
];

/// Draw one step and take the set through it.
fn step(tc: &TestCase, st: &mut State) -> TestResult {
    let s = slot(tc, st);
    match pick(tc, &STEPS) {
        0 => add(st, flag(tc), int(tc, 1, 500)),
        1 => {
            let (size, spans) = (int(tc, 64, 8192), int(tc, 1, 3));
            append_extents(st, s, size as u32, spans as u32, byte(tc))?;
        }
        2 => append_page(st, s, int(tc, 64, 4096) as u32, byte(tc))?,
        3 => turns(st, int(tc, 1, 5) as usize, flag(tc))?,
        4 => {
            let events = st.rig.settle()?;
            st.check_events(&events)?;
            st.check_all_told();
        }
        5 => read(st, s, int(tc, 0, 8), flag(tc))?,
        // Keeping nothing, the edge, a third of the time.
        6 => truncate(st, s, pick(tc, &[0, 0, 0, 1, 2, 3, 4, 5, 6])),
        7 => trim(st, s, int(tc, 1, 6)),
        8 => {
            let after = pick(tc, &[0u64, 1, 5, 20, u64::MAX - 5, u64::MAX - 2]);
            reset(st, s, after);
        }
        9 => remove(st, s),
        10 => set_record(st, s, int(tc, 0, 96) as usize, byte(tc)),
        11 => st.reopen(true, false, flag(tc))?,
        _ => st.reopen(false, flag(tc), flag(tc))?,
    }
    Ok(())
}

/// An entry of `size` bytes in the backend's first page, waited for.
fn append_page(st: &mut State, s: usize, size: u32, tag: u8) -> TestResult {
    let Some(handle) = st.handle(s) else {
        return Ok(());
    };
    let sz = size.clamp(Plain::HEADER as u32, BLOCK);
    let page = st.rig.limits.page(0);
    let buf = &mut st.rig.io.buf(page)[..BLOCK as usize];
    buf.fill(0);
    for (i, b) in buf[Plain::HEADER..sz as usize].iter_mut().enumerate() {
        *b = tag.wrapping_add((i as u8).wrapping_mul(13));
    }
    buf[40..44].copy_from_slice(&sz.to_le_bytes());
    let body = buf[Plain::HEADER..sz as usize].to_vec();
    let span = [Span::Page {
        page,
        off: 0,
        len: BLOCK,
    }];
    let appended = st
        .rig
        .logs
        .append(&mut st.rig.io, &mut st.rig.x, handle, &span);
    if let Ok(op) = appended {
        if let Some(t) = st.logs[s].as_mut() {
            let _: Option<(u32, Vec<u8>)> = t.entries.insert(op, (sz, body));
            t.told.append(op);
        }
        let events = st.rig.settle()?;
        st.check_events(&events)?;
    }
    Ok(())
}

/// Turn `n` times, taking the events if `drain` and leaving them
/// waiting in the set otherwise.
fn turns(st: &mut State, n: usize, drain: bool) -> TestResult {
    if drain {
        for _ in 0..n {
            let _: bool = st.rig.step_once(true)?;
        }
        let events = st.rig.drain_events();
        st.check_events(&events)?;
    } else {
        st.rig.step_no_drain(n)?;
    }
    Ok(())
}

/// Read the op `off` past the log's beginning (or its last): once what
/// is in flight has settled, and waited for; or, if `leave`, as things
/// are, and left in flight.
fn read(st: &mut State, s: usize, off: u64, leave: bool) -> TestResult {
    let Some(log) = st.handle(s) else {
        return Ok(());
    };
    if !leave {
        let events = st.rig.settle()?;
        st.check_events(&events)?;
    }
    let (Ok(begin), Ok(last)) = (st.rig.logs.beginning(log), st.rig.logs.last(log)) else {
        return Ok(());
    };
    if last < begin {
        return Ok(());
    }
    let op = begin.saturating_add(off).min(last);
    let Some(ext) = st.rig.x.take() else {
        return Ok(());
    };
    let cap = st.rig.limits.aligned_buffer_size();
    let res = st
        .rig
        .logs
        .read(&mut st.rig.io, &mut st.rig.x, log, op, (ext, 0, cap));
    if res.is_ok() {
        st.reads.push((log, op, ext));
        if !leave {
            let events = st.rig.settle()?;
            st.check_events(&events)?;
        }
    } else {
        release(&mut st.rig.x, ext)?;
    }
    Ok(())
}

/// Remove the log: once taken, the model vouches for none of its entries,
/// as a crash may find it gone before `Removed` is told.
fn remove(st: &mut State, s: usize) {
    let Some(log) = st.handle(s) else {
        return;
    };
    if st
        .rig
        .logs
        .remove(&mut st.rig.io, &mut st.rig.x, log)
        .is_ok()
        && let Some(t) = st.logs[s].as_mut()
    {
        t.entries.clear();
    }
}

/// Set a record of `len` bytes of `fill`.
fn set_record(st: &mut State, s: usize, len: usize, fill: u8) {
    let Some(log) = st.handle(s) else {
        return;
    };
    let data = vec![fill; len];
    if st
        .rig
        .logs
        .set_record(&mut st.rig.io, &mut st.rig.x, log, &data)
        .is_ok()
        && let Some(t) = st.logs[s].as_mut()
    {
        t.fresh = false;
        t.possible_records.push(data);
    }
}

/// One to thirty-five steps over a pool of two classes, its writes
/// durable one time in three, from a log added in the first slot.
#[hegel::test(cases(120))]
fn stateful_multiclass_lifecycle_keeps_contract(tc: TestCase) {
    assert_eq!(lifecycle(&tc), Ok(()));
}

/// The life of [`stateful_multiclass_lifecycle_keeps_contract`]: what
/// cannot go on fails it.
fn lifecycle(tc: &TestCase) -> TestResult {
    let mut st = state(tc)?;
    add(&mut st, false, 1);
    let added = st.rig.settle()?;
    st.check_events(&added)?;
    for _ in 0..int(tc, 1, 35) {
        step(tc, &mut st)?;
    }
    let events = st.rig.settle()?;
    st.check_events(&events)?;
    for (_, _, ext) in st.reads.drain(..) {
        release(&mut st.rig.x, ext)?;
    }
    Ok(())
}
