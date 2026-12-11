// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The steps a log's life is drawn from that more than one property takes
//! (`logs_property_tests`, `logs_ops_property_tests`), each taking the set
//! and its model (`set_model`) through it together; and the pool they
//! begin from.

use crate::utils_test::set_draw::int;
use crate::utils_test::set_model::{State, Told, Tracked};
use crate::utils_test::set_rig::{BLOCK, Rig, Shape, release};
use hegel::TestCase;
use hegel::generators as gs;
use longshore_common::io::Io;
use longshore_common::io::extents::Extent;
use longshore_file::Span;
use std::collections::BTreeMap;
use ultragraphdb_tool_bdd::TestResult;
use ultragraphdb_transactions_wal::{Event, Format, LogClass, Plain};

pub fn add(st: &mut State, second: bool, id_delta: u64) {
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
pub fn append_extents(st: &mut State, s: usize, size: u32, spans: u32, tag: u8) -> TestResult {
    let Some(handle) = st.handle(s) else {
        return Ok(());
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
        release(&mut st.rig.x, ext)?;
    }
    Ok(())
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

/// Keep `keep` entries from the beginning (none if 0).
pub fn truncate(st: &mut State, s: usize, keep: u64) {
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
pub fn trim(st: &mut State, s: usize, n: u64) {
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
pub fn reset(st: &mut State, s: usize, after: u64) {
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

/// A pool of two classes, its writes durable one time in three, made
/// and with no log yet.
pub fn state(tc: &TestCase) -> TestResult<State> {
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
    })?;
    assert!(rig.create("/pool")?.contains(&Event::Ready));
    Ok(State {
        rig,
        logs: [None, None, None, None],
        next_id: 1000,
        reads: Vec::new(),
    })
}
