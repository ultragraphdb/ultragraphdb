// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What the properties of the blocks draw: a block's size, a log's extent
//! that keeps its bounds, and a plan of a pool of one class.

use crate::utils_test::draw::{any64, between};
use hegel::TestCase;
use hegel::generators as gs;
use ultragraphdb_transactions_wal::{
    EntryBounds, EntryFields, Limits, LogClass, WalConfig, WalSizes,
};

const BLOCKS: [u32; 3] = [512, 4096, 8192];

pub fn block_size(tc: &TestCase) -> usize {
    tc.draw(gs::sampled_from(BLOCKS.to_vec())) as usize
}

/// A log's extent that keeps its bounds: its fields, its chain and the
/// bounds.
pub fn extent(tc: &TestCase) -> (EntryFields, Vec<(u32, u32)>, EntryBounds) {
    let chunk_blocks = between(tc, 2, 64);
    let chunks = between(tc, 1, 1000);
    let quota = between(tc, 1, 12);
    let links = between(tc, 0, quota);
    let begin_op = any64(tc).clamp(1, u64::MAX - 4);
    let sum = || (u128::from(any64(tc)) << 64) | u128::from(any64(tc));
    let mut f: EntryFields = [0; 15];
    f[0] = u128::from(any64(tc));
    f[1] = u128::from(any64(tc));
    f[2] = u128::from(begin_op);
    f[3] = sum();
    let mut chain = Vec::new();
    if links == 0 {
        // A log that holds no entry: both ends at the op before its
        // beginning, and no place.
        f[5] = u128::from(begin_op - 1);
        f[6] = f[3];
        f[9] = f[5];
        f[10] = f[6];
        mark(tc, &mut f);
        return (f, chain, [quota, chunks, chunk_blocks]);
    }
    for i in 0..links {
        let used = if i + 1 == links {
            0
        } else {
            between(tc, 1, chunk_blocks)
        };
        chain.push((between(tc, 0, chunks - 1), used));
    }
    let room = |pos: u32| {
        if pos + 1 == links {
            chunk_blocks
        } else {
            chain[pos as usize].1
        }
    };
    let last = links - 1;
    // The beginning in the first chunk; `t` ends after it, in the last.
    let begin_off = between(tc, 0, room(0) - 1);
    let t_off = if last == 0 {
        between(tc, begin_off + 1, chunk_blocks)
    } else {
        between(tc, 1, chunk_blocks)
    };
    // `F` at the beginning (nothing flushed), at `t`, or between.
    let flushed = between(tc, 0, 2);
    let (f_op, f_pos, f_off) = match flushed {
        0 => (begin_op - 1, 0, begin_off),
        1 => (begin_op + 1, last, t_off),
        _ if last > 0 => (begin_op, 0, room(0)),
        _ => (begin_op + 1, last, t_off),
    };
    let t_op = if (f_pos, f_off) == (last, t_off) {
        f_op
    } else {
        f_op + 2
    };
    let t_op = t_op.max(begin_op);
    f[4] = u128::from(begin_off);
    f[5] = u128::from(f_op);
    f[6] = if f_op == begin_op - 1 { f[3] } else { sum() };
    f[7] = u128::from(f_pos);
    f[8] = u128::from(f_off);
    f[9] = u128::from(t_op);
    f[10] = if t_op == f_op { f[6] } else { sum() };
    f[11] = u128::from(last);
    f[12] = u128::from(t_off);
    mark(tc, &mut f);
    (f, chain, [quota, chunks, chunk_blocks])
}

/// Mark the extent `f` as held, or not: any of the three reasons, with a
/// prefix from the op before its beginning to its target.
fn mark(tc: &TestCase, f: &mut EntryFields) {
    let hold = between(tc, 0, 15);
    if hold == 0 {
        return;
    }
    let (low, high) = (f[2] - 1, f[9]);
    let prefix = if between(tc, 0, 1) == 0 { low } else { high };
    f[13] = u128::from(hold);
    f[14] = prefix;
}

/// A plan of a pool of one class, of blocks of a size the plan takes
/// (C2: a power of two of at least 4,096 bytes); `None` when the plan
/// refuses the rest.
pub fn config(tc: &TestCase) -> Option<(WalConfig, u32)> {
    let block = tc.draw(gs::sampled_from(vec![4096u32, 8192]));
    let entry = block * between(tc, 1, 3);
    let class = LogClass::new(between(tc, 1, 5), entry, u64::from(2 * entry + block))
        .with_chunks(between(tc, 2, 4))
        .with_entries(between(tc, 1, 50));
    let chunk = u64::from(block) * u64::from(between(tc, 4, 9));
    let sizes = WalSizes::new(chunk, 40).with_class(class);
    let limits = Limits::BASE
        .with_small_buffer_size(1024)
        .with_aligned_buffers(2)
        .with_aligned_buffer_size(16 * block)
        .with_block_size(block);
    WalConfig::plan(limits, sizes).ok().map(|(_, c)| (c, block))
}
