// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A log's life drawn as a sequence of steps over a pool of two classes:
//! adds, appends of entries in one to three extents or in a page, turns
//! with events taken or left waiting, reads waited for or left in flight,
//! truncations, trims, resets up to `u64::MAX - 2`, removals, records,
//! closes and crashes. After each step the events are held to the model
//! (`model`): on a clean disk nothing fails, no `Landed` or `Flushed` is
//! of op 0, every read brings in its op as appended, a refused append
//! leaves the caller's header as it was, and an opening finds what the
//! model has: after a close all of it, after a crash what was told
//! flushed.

use super::model::{State, Told, Tracked};
use super::rig::{BLOCK, Rig, Shape, release};
use super::{cases, flag, int, pick};
use hegel::TestCase;
use hegel::generators as gs;
use longshore_common::io::Io;
use longshore_common::io::extents::Extent;
use longshore_file::Span;
use std::collections::BTreeMap;
use ultragraphdb_transactions_wal::{Event, Format, LogClass, Plain};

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
fn step(tc: &TestCase, st: &mut State) {
    let s = slot(tc, st);
    match pick(tc, &STEPS) {
        0 => add(st, flag(tc), int(tc, 1, 500)),
        1 => {
            let (size, spans) = (int(tc, 64, 8192), int(tc, 1, 3));
            append_extents(st, s, size as u32, spans as u32, byte(tc));
        }
        2 => append_page(st, s, int(tc, 64, 4096) as u32, byte(tc)),
        3 => turns(st, int(tc, 1, 5) as usize, flag(tc)),
        4 => {
            let events = st.rig.settle();
            st.check_events(&events);
            st.check_all_told();
        }
        5 => read(st, s, int(tc, 0, 8), flag(tc)),
        // Keeping nothing, the edge, a third of the time.
        6 => truncate(st, s, pick(tc, &[0, 0, 0, 1, 2, 3, 4, 5, 6])),
        7 => trim(st, s, int(tc, 1, 6)),
        8 => {
            let after = pick(tc, &[0u64, 1, 5, 20, u64::MAX - 5, u64::MAX - 2]);
            reset(st, s, after);
        }
        9 => remove(st, s),
        10 => set_record(st, s, int(tc, 0, 96) as usize, byte(tc)),
        11 => st.reopen(true, false, flag(tc)),
        _ => st.reopen(false, flag(tc), flag(tc)),
    }
}

pub(super) fn add(st: &mut State, second: bool, id_delta: u64) {
    st.next_id += id_delta;
    let class = u32::from(second);
    if let Ok(handle) = st
        .rig
        .logs
        .add(&mut st.rig.io, &mut st.rig.x, class, st.next_id)
    {
        st.logs[handle.slot() as usize] = Some(Tracked {
            handle,
            identity: st.next_id,
            entries: BTreeMap::new(),
            durable_record: Some(Vec::new()),
            possible_records: Vec::new(),
            fresh: true,
            told: Told::default(),
        });
    }
}

/// An entry of `size` bytes (clamped to what its class takes) in up to
/// `spans` extents, every other one at an offset of a block.
pub(super) fn append_extents(st: &mut State, s: usize, size: u32, spans: u32, tag: u8) {
    let Some(handle) = st.handle(s) else {
        return;
    };
    let most = if s < 2 { 2 * BLOCK } else { 3 * BLOCK };
    let sz = size.clamp(Plain::HEADER as u32, most);
    let blocks = sz.div_ceil(BLOCK);
    let n = spans.clamp(1, blocks);
    let mut full = vec![0u8; (blocks * BLOCK) as usize];
    for (i, b) in full[Plain::HEADER..sz as usize].iter_mut().enumerate() {
        *b = tag.wrapping_add((i as u8).wrapping_mul(17));
    }
    full[40..44].copy_from_slice(&sz.to_le_bytes());
    let (exts, staged) = stage(&mut st.rig, &full, blocks, n);
    if let Some(staged) = staged {
        submit(st, s, handle, sz, &full, &staged);
    }
    for ext in exts {
        release(&mut st.rig.x, ext);
    }
}

/// `full` copied into `n` extents: one block in each but the last, which
/// takes the rest. The extents taken, and the spans if there were enough.
fn stage(rig: &mut Rig, full: &[u8], blocks: u32, n: u32) -> (Vec<Extent>, Option<Vec<Span>>) {
    let mut exts = Vec::new();
    let mut spans = Vec::new();
    let mut rest = blocks;
    let mut from = 0usize;
    for k in 0..n {
        let take = if k + 1 == n { rest } else { 1 };
        rest -= take;
        let Some(ext) = rig.x.take() else {
            return (exts, None);
        };
        let len = (take * BLOCK) as usize;
        let at = (k % 2) * BLOCK;
        let to = at as usize;
        rig.io.buf(ext.buf())[to..to + len].copy_from_slice(&full[from..from + len]);
        from += len;
        spans.push(Span::Extent {
            extent: ext,
            at,
            len: take * BLOCK,
        });
        exts.push(ext);
    }
    (exts, Some(spans))
}

/// Append the staged entry: taken, the model has it; refused, the
/// caller's header is as it was.
fn submit(
    st: &mut State,
    s: usize,
    handle: ultragraphdb_transactions_wal::Log,
    sz: u32,
    full: &[u8],
    spans: &[Span],
) {
    let Some(&Span::Extent { extent, at, .. }) = spans.first() else {
        return;
    };
    let head = at as usize..at as usize + Plain::HEADER;
    let before = st.rig.io.buf(extent.buf())[head.clone()].to_vec();
    match st
        .rig
        .logs
        .append(&mut st.rig.io, &mut st.rig.x, handle, spans)
    {
        Ok(op) => {
            if let Some(t) = st.logs[s].as_mut() {
                let body = full[Plain::HEADER..sz as usize].to_vec();
                let _: Option<(u32, Vec<u8>)> = t.entries.insert(op, (sz, body));
                t.told.append(op);
            }
        }
        Err(refused) => {
            let after = &st.rig.io.buf(extent.buf())[head];
            assert_eq!(
                after,
                before.as_slice(),
                "refused ({refused:?}) changed the header"
            );
        }
    }
}

/// An entry of `size` bytes in the backend's first page, waited for.
fn append_page(st: &mut State, s: usize, size: u32, tag: u8) {
    let Some(handle) = st.handle(s) else {
        return;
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
        let events = st.rig.settle();
        st.check_events(&events);
    }
}

/// Turn `n` times, taking the events if `drain` and leaving them
/// waiting in the set otherwise.
fn turns(st: &mut State, n: usize, drain: bool) {
    if drain {
        for _ in 0..n {
            let _: bool = st.rig.step_once(true);
        }
        let events = st.rig.drain_events();
        st.check_events(&events);
    } else {
        st.rig.step_no_drain(n);
    }
}

/// Read the op `off` past the log's beginning (or its last): once what
/// is in flight has settled, and waited for; or, if `leave`, as things
/// are, and left in flight.
fn read(st: &mut State, s: usize, off: u64, leave: bool) {
    let Some(log) = st.handle(s) else {
        return;
    };
    if !leave {
        let events = st.rig.settle();
        st.check_events(&events);
    }
    let (Ok(begin), Ok(last)) = (st.rig.logs.beginning(log), st.rig.logs.last(log)) else {
        return;
    };
    if last < begin {
        return;
    }
    let op = begin.saturating_add(off).min(last);
    let Some(ext) = st.rig.x.take() else {
        return;
    };
    let cap = st.rig.limits.aligned_buffer_size();
    let res = st
        .rig
        .logs
        .read(&mut st.rig.io, &mut st.rig.x, log, op, (ext, 0, cap));
    if res.is_ok() {
        st.reads.push((log, op, ext));
        if !leave {
            let events = st.rig.settle();
            st.check_events(&events);
        }
    } else {
        release(&mut st.rig.x, ext);
    }
}

/// Keep `keep` entries from the beginning (none if 0).
pub(super) fn truncate(st: &mut State, s: usize, keep: u64) {
    let Some(log) = st.handle(s) else {
        return;
    };
    let (Ok(begin), Ok(last)) = (st.rig.logs.beginning(log), st.rig.logs.last(log)) else {
        return;
    };
    let after = if keep == 0 {
        begin - 1
    } else {
        begin.saturating_add(keep - 1).min(last)
    };
    if st
        .rig
        .logs
        .truncate(&mut st.rig.io, &mut st.rig.x, log, after)
        .is_ok()
        && let Some(t) = st.logs[s].as_mut()
    {
        t.entries.retain(|&k, _| k <= after);
        t.told.truncate = Some(after);
    }
}

/// Drop `n` entries from the beginning, at most to what is flushed.
pub(super) fn trim(st: &mut State, s: usize, n: u64) {
    let Some(log) = st.handle(s) else {
        return;
    };
    let (Ok(begin), Ok(flushed)) = (st.rig.logs.beginning(log), st.rig.logs.flushed(log)) else {
        return;
    };
    if flushed < begin {
        return;
    }
    let through = begin.saturating_add(n - 1).min(flushed);
    if st
        .rig
        .logs
        .trim(&mut st.rig.io, &mut st.rig.x, log, through)
        .is_ok()
        && let Some(t) = st.logs[s].as_mut()
    {
        t.entries.retain(|&k, _| k > through);
    }
}

/// Empty the log to begin after `after` (at least its last op).
pub(super) fn reset(st: &mut State, s: usize, after: u64) {
    let Some(log) = st.handle(s) else {
        return;
    };
    let Ok(last) = st.rig.logs.last(log) else {
        return;
    };
    let after = after.max(last).min(u64::MAX - 2);
    if st
        .rig
        .logs
        .reset(&mut st.rig.io, &mut st.rig.x, log, after, 0x1234_5678)
        .is_ok()
        && let Some(t) = st.logs[s].as_mut()
    {
        t.entries.clear();
        t.told.reset = Some((after, t.told.appended));
    }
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
    let mut st = state(&tc);
    add(&mut st, false, 1);
    let added = st.rig.settle();
    st.check_events(&added);
    for _ in 0..int(&tc, 1, 35) {
        step(&tc, &mut st);
    }
    let events = st.rig.settle();
    st.check_events(&events);
    for (_, _, ext) in st.reads.drain(..) {
        release(&mut st.rig.x, ext);
    }
}

/// A pool of two classes, its writes durable one time in three, made
/// and with no log yet.
pub(super) fn state(tc: &TestCase) -> State {
    let c0 = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK))
        .with_chunks(3)
        .with_entries(12);
    let c1 = LogClass::new(2, 3 * BLOCK, 6 * u64::from(BLOCK))
        .with_chunks(2)
        .with_entries(8);
    let mut rig = Rig::with_shape(&Shape {
        seed: int(tc, 1, 10_000),
        classes: &[c0, c1],
        chunk_blocks: 6,
        chunks: 10,
        sector: 512,
        writes: 6,
        reads: 3,
        durable_writes: tc.draw(gs::weighted_booleans(0.3)),
    });
    assert!(rig.create("/pool").contains(&Event::Ready));
    State {
        rig,
        logs: [None, None, None, None],
        next_id: 1000,
        reads: Vec::new(),
    }
}
