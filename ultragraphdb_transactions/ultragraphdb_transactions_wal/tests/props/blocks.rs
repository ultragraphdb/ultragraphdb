// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What the set writes of its own and reads back on opening (contract C4,
//! C8): each block reads back as it was written, a block with one bit
//! flipped is never taken for a good one, and a block is taken only at its
//! own place.

use super::common::{any32, any64, between, flip};
use hegel::TestCase;
use hegel::generators as gs;
use ultragraphdb_transactions_wal::raw;
use ultragraphdb_transactions_wal::{Limits, LogClass, WalConfig, WalSizes};

const BLOCKS: [u32; 3] = [512, 4096, 8192];

fn block_size(tc: &TestCase) -> usize {
    tc.draw(gs::sampled_from(BLOCKS.to_vec())) as usize
}

#[hegel::test]
fn a_record_reads_back_with_its_area_and_a_flipped_bit_is_seen(tc: TestCase) {
    let size = block_size(&tc);
    let room = raw::record_area(u32::try_from(size).unwrap_or(0));
    let len = between(&tc, 0, room) as usize;
    let area: Vec<u8> = (0..len).map(|i| (i * 7 + len) as u8).collect();
    let (seq, born) = (any64(&tc), any64(&tc));
    let place = (any32(&tc), between(&tc, 0, 1));
    let mut block = vec![0x5au8; size];
    assert!(raw::record_put(&mut block, seq, place, born, &area));
    let read = raw::record_get(&block, place);
    assert_eq!(read, Some((seq, born, area.as_slice())));
    // A record is taken only as the copy of the slot it was written for.
    let other = (place.0.wrapping_add(1), place.1);
    assert_eq!(raw::record_get(&block, other), None);
    assert_eq!(raw::record_get(&block, (place.0, 1 - place.1)), None);
    // The record's checksum covers the whole block.
    let at = flip(&tc, &mut block, size);
    let seen = raw::record_get(&block, place);
    assert_eq!(seen, None, "a flipped bit in byte {at}");
}

#[hegel::test]
fn a_record_takes_no_area_larger_than_its_block_leaves(tc: TestCase) {
    let size = block_size(&tc);
    let room = raw::record_area(u32::try_from(size).unwrap_or(0)) as usize;
    let area = vec![1u8; room + 1 + between(&tc, 0, 64) as usize];
    let mut block = vec![0u8; size];
    assert!(!raw::record_put(&mut block, 1, (0, 0), 1, &area));
    assert!(raw::record_put(&mut block, 1, (0, 0), 1, &area[..room]));
}

#[hegel::test]
fn a_table_block_reads_back_at_its_place_and_a_flipped_bit_is_seen(tc: TestCase) {
    let size = block_size(&tc);
    let barrier = any64(&tc);
    let place = [
        any32(&tc),
        between(&tc, 0, 1),
        between(&tc, 0, 3),
        any32(&tc),
    ];
    let mut block = vec![0xffu8; size];
    assert!(raw::table_start(&mut block, barrier, place));
    // Entries are the block's between its head and its checksum.
    let (head, tail) = raw::TABLE_EDGES;
    for (i, byte) in block[head..size - tail].iter_mut().enumerate() {
        *byte = (i * 13) as u8;
    }
    raw::table_seal(&mut block);
    assert_eq!(raw::table_get(&block, place), Some(barrier));
    // A block is taken only at the place it was written for.
    for field in 0..4 {
        let mut other = place;
        other[field] = other[field].wrapping_add(1);
        assert_eq!(raw::table_get(&block, other), None, "field {field}");
    }
    let at = flip(&tc, &mut block, size);
    let seen = raw::table_get(&block, place);
    assert_eq!(seen, None, "a flipped bit in byte {at}");
}

/// A log's extent that keeps its bounds: its fields, its chain and the
/// bounds.
pub(super) fn extent(tc: &TestCase) -> (raw::EntryFields, Vec<(u32, u32)>, raw::EntryBounds) {
    let chunk_blocks = between(tc, 2, 64);
    let chunks = between(tc, 1, 1000);
    let quota = between(tc, 1, 12);
    let links = between(tc, 0, quota);
    let begin_op = any64(tc).clamp(1, u64::MAX - 4);
    let sum = || (u128::from(any64(tc)) << 64) | u128::from(any64(tc));
    let mut f: raw::EntryFields = [0; 15];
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
fn mark(tc: &TestCase, f: &mut raw::EntryFields) {
    let hold = between(tc, 0, 15);
    if hold == 0 {
        return;
    }
    let (low, high) = (f[2] - 1, f[9]);
    let prefix = if between(tc, 0, 1) == 0 { low } else { high };
    f[13] = u128::from(hold);
    f[14] = prefix;
}

#[hegel::test(test_cases = 300)]
fn a_logs_entry_reads_back_with_its_chain(tc: TestCase) {
    let (fields, chain, bounds) = extent(&tc);
    let len = raw::entry_len(bounds[0]).unwrap_or(0);
    let mut bytes = vec![0x77u8; len];
    assert!(raw::entry_put(&mut bytes, &fields, &chain));
    let links = u32::try_from(chain.len()).unwrap_or(0);
    let read = raw::entry_get(&bytes, bounds);
    assert_eq!(
        read,
        Some(Some((fields, links))),
        "{fields:?} {chain:?} {bounds:?}"
    );
    for (i, link) in (0u32..).zip(&chain) {
        assert_eq!(raw::entry_link(&bytes, i), *link);
    }
}

/// The ways an entry's numbers can leave their bounds, one at a time.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Out {
    ChainOverQuota,
    ChunkOutsideThePool,
    FlushedAboveTarget,
    FlushedBelowTheBeginning,
    BeginningAtOpZero,
    TargetBeyondItsChunk,
    TargetNotInTheLastChunk,
    PlacesOutOfOrder,
    AHoldOfNoKind,
    AHoldsPrefixBeyondTheTarget,
    APrefixWithoutAHold,
}

const OUTS: [Out; 11] = [
    Out::ChainOverQuota,
    Out::ChunkOutsideThePool,
    Out::FlushedAboveTarget,
    Out::FlushedBelowTheBeginning,
    Out::BeginningAtOpZero,
    Out::TargetBeyondItsChunk,
    Out::TargetNotInTheLastChunk,
    Out::PlacesOutOfOrder,
    Out::AHoldOfNoKind,
    Out::AHoldsPrefixBeyondTheTarget,
    Out::APrefixWithoutAHold,
];

#[hegel::test(test_cases = 300)]
fn an_entry_out_of_its_bounds_is_not_taken(tc: TestCase) {
    let (mut f, mut chain, mut bounds) = extent(&tc);
    let out = tc.draw(gs::sampled_from(OUTS.to_vec()));
    let len = raw::entry_len(bounds[0].max(13)).unwrap_or(0);
    match out {
        Out::ChainOverQuota => {
            bounds[0] = u32::try_from(chain.len()).unwrap_or(0).saturating_sub(1)
        }
        Out::ChunkOutsideThePool => match chain.first_mut() {
            Some(link) => link.0 = bounds[1],
            None => return,
        },
        Out::FlushedAboveTarget => f[5] = f[9] + 1,
        Out::FlushedBelowTheBeginning => {
            if f[2] < 2 {
                return;
            }
            f[5] = f[2] - 2;
        }
        Out::BeginningAtOpZero => f[2] = 0,
        Out::TargetBeyondItsChunk => f[12] = u128::from(bounds[2]) + 1,
        Out::TargetNotInTheLastChunk => {
            if chain.len() < 2 {
                return;
            }
            f[11] -= 1;
        }
        Out::PlacesOutOfOrder => {
            if chain.is_empty() || f[5] == f[9] {
                return;
            }
            // `F`'s place put where `t`'s is, with another op.
            f[7] = f[11];
            f[8] = f[12];
        }
        Out::AHoldOfNoKind => f[13] = 16,
        Out::AHoldsPrefixBeyondTheTarget => {
            f[13] = 1;
            f[14] = f[9] + 1;
        }
        Out::APrefixWithoutAHold => {
            f[13] = 0;
            f[14] = 1;
        }
    }
    if out == Out::ChainOverQuota && chain.is_empty() {
        return;
    }
    let mut bytes = vec![0u8; len];
    assert!(raw::entry_put(&mut bytes, &f, &chain));
    let read = raw::entry_get(&bytes, bounds);
    assert_eq!(read, None, "{out:?}: {f:?} {chain:?} {bounds:?}");
}

/// Found by the fuzzer (`wal_blocks`): ops at the edge of their width must
/// be compared without arithmetic that overflows.
#[test]
fn an_entry_with_ops_at_the_edge_is_parsed_without_a_panic() {
    // The last op a log takes is `u64::MAX - 1`: the one after it is
    // never appended.
    let last = u128::from(u64::MAX - 1);
    for begin in [1, last] {
        // identity, born, the beginning, then `F` and `t` at the last op,
        // both ending at block 2 of the one chunk.
        let fields: raw::EntryFields = [7, 1, begin, 9, 0, last, 5, 0, 2, last, 5, 0, 2, 1, last];
        let mut bytes = vec![0u8; raw::entry_len(2).unwrap_or(0)];
        assert!(raw::entry_put(&mut bytes, &fields, &[(3, 0)]));
        let read = raw::entry_get(&bytes, [2, 8, 8]);
        assert_eq!(read, Some(Some((fields, 1))), "a log beginning at {begin}");
    }
}

/// An op at `u64::MAX` is one no append makes: an entry whose `F` and `t`
/// name it, else whole, is no entry, so no opening walks past it.
#[test]
fn an_entry_with_an_op_no_append_makes_is_no_entry() {
    let top = u128::from(u64::MAX);
    for begin in [1, top] {
        let fields: raw::EntryFields = [7, 1, begin, 9, 0, top, 5, 0, 2, top, 5, 0, 2, 0, 0];
        let mut bytes = vec![0u8; raw::entry_len(2).unwrap_or(0)];
        assert!(raw::entry_put(&mut bytes, &fields, &[(3, 0)]));
        let read = raw::entry_get(&bytes, [2, 8, 8]);
        assert_eq!(read, None, "`t` at u64::MAX, from {begin}");
    }
}

#[hegel::test]
fn an_empty_slots_entry_holds_no_log(tc: TestCase) {
    let quota = between(&tc, 0, 12);
    let bytes = vec![0u8; raw::entry_len(quota).unwrap_or(0)];
    assert_eq!(raw::entry_get(&bytes, [quota, 8, 8]), Some(None));
    // Fewer bytes than the quota's entry are no entry.
    assert_eq!(
        raw::entry_get(&bytes[..bytes.len() - 1], [quota, 8, 8]),
        None
    );
}

/// A plan of a pool of one class, of blocks of a size the plan takes
/// (C2: a power of two of at least 4,096 bytes); `None` when the plan
/// refuses the rest.
fn config(tc: &TestCase) -> Option<(WalConfig, u32)> {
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

#[hegel::test]
fn a_pool_header_is_its_plans_and_its_formats_alone(tc: TestCase) {
    let (Some((ours, block)), Some((other, other_block))) = (config(&tc), config(&tc)) else {
        return;
    };
    let tag = any64(&tc);
    let mut header = vec![0u8; block as usize];
    raw::pool_put(&mut header, &ours, tag);
    assert_eq!(raw::pool_check(&header, &ours, tag), Some(true));
    assert_eq!(
        raw::pool_check(&header, &ours, tag.wrapping_add(1)),
        Some(false)
    );
    if other != ours && other_block == block {
        assert_eq!(raw::pool_check(&header, &other, tag), Some(false));
    }
    let at = flip(&tc, &mut header, block as usize);
    assert_eq!(
        raw::pool_check(&header, &ours, tag),
        None,
        "a flipped bit in byte {at}"
    );
}

/// A byte no field of a header holds, set and sealed again, makes a block
/// `pool_put` does not write: a header is written one way. One class's
/// fields end at byte 64; the checksum takes the last 8.
#[hegel::test]
fn a_pool_header_holds_zeros_where_no_field_is(tc: TestCase) {
    let Some((ours, block)) = config(&tc) else {
        return;
    };
    let mut header = vec![0u8; block as usize];
    raw::pool_put(&mut header, &ours, 7);
    let at = if tc.draw(gs::booleans()) {
        between(&tc, 36, 39) as usize
    } else {
        between(&tc, 64, block - 9) as usize
    };
    header[at] = u8::try_from(between(&tc, 1, 255)).unwrap_or(1);
    raw::reseal(&mut header);
    assert_eq!(raw::pool_check(&header, &ours, 7), Some(false), "byte {at}");
}

/// The least record is its head and its checksum, 48 bytes, with no
/// area: what reading takes, writing makes.
#[test]
fn a_record_of_no_area_in_the_least_block_reads_back() {
    let mut block = [0u8; 48];
    assert!(raw::record_put(&mut block, 3, (1, 1), 5, &[]));
    assert_eq!(raw::record_get(&block, (1, 1)), Some((3, 5, &[][..])));
    assert!(!raw::record_put(&mut [0u8; 47], 3, (1, 1), 5, &[]));
}

/// Bytes a parser reads: drawn whole one time in four; else `made`, what
/// its writer wrote, with up to four bytes drawn over it, half of them in
/// its first 160, where the fields are, and, if `reseal`, its checksum
/// made right again three times in four, as the fuzzer `wal_open` makes
/// it after its edits. So a parser's checks of its fields are met, and
/// not its checksum's alone.
fn garbled(tc: &TestCase, mut made: Vec<u8>, reseal: bool) -> Vec<u8> {
    if between(tc, 0, 3) == 0 {
        return tc.draw(gs::binary().min_size(0).max_size(9000));
    }
    let last = u32::try_from(made.len().saturating_sub(1)).unwrap_or(0);
    for _ in 0..between(tc, 0, 4) {
        let within = if tc.draw(gs::booleans()) {
            last.min(159)
        } else {
            last
        };
        let at = between(tc, 0, within) as usize;
        made[at] = tc.draw(gs::integers::<u8>());
    }
    if reseal && between(tc, 0, 3) != 0 {
        raw::reseal(&mut made);
    }
    made
}

/// Each parser, on bytes it did not write (`garbled`), ends without a
/// panic, and what it takes keeps its bounds.
#[hegel::test]
fn arbitrary_bytes_are_parsed_without_a_panic(tc: TestCase) {
    let place = (any32(&tc), between(&tc, 0, 1));
    let mut record = vec![0u8; block_size(&tc)];
    let (seq, born) = (any64(&tc), any64(&tc));
    let user = tc.draw(gs::binary().max_size(64));
    assert!(raw::record_put(&mut record, seq, place, born, &user));
    let record = garbled(&tc, record, true);
    if let Some((_, _, area)) = raw::record_get(&record, place) {
        assert!(area.len() <= record.len());
    }
    let at = [
        any32(&tc),
        between(&tc, 0, 1),
        between(&tc, 0, 3),
        any32(&tc),
    ];
    let mut table = vec![0u8; block_size(&tc)];
    assert!(raw::table_start(&mut table, any64(&tc), at));
    raw::table_seal(&mut table);
    let table = garbled(&tc, table, true);
    let _: Option<u64> = raw::table_get(&table, at);
    let (fields, chain, bounds) = extent(&tc);
    let mut entry = vec![0u8; raw::entry_len(bounds[0]).unwrap_or(0)];
    assert!(raw::entry_put(&mut entry, &fields, &chain));
    let entry = garbled(&tc, entry, false);
    if let Some(Some((_, links))) = raw::entry_get(&entry, bounds) {
        assert!(links <= bounds[0]);
        for i in 0..links {
            let (chunk, used) = raw::entry_link(&entry, i);
            assert!(chunk < bounds[1] && used <= bounds[2]);
        }
    }
    if let Some((ours, block)) = config(&tc) {
        let mut header = vec![0u8; block as usize];
        raw::pool_put(&mut header, &ours, 7);
        let header = garbled(&tc, header, true);
        let _: Option<bool> = raw::pool_check(&header, &ours, 7);
    }
}
