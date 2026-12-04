// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What the set writes of its own and reads back on opening (contract C4,
//! C8): each block reads back as it was written, and a block with one bit
//! flipped is never taken for a good one.

use super::common::{any32, any64, between, flip};
use hegel::generators as gs;
use hegel::TestCase;
use longshore_wal::raw;
use longshore_wal::{Limits, LogClass, WalConfig, WalSizes};

const BLOCKS: [u32; 3] = [512, 4096, 8192];

fn block_size(tc: &TestCase) -> usize {
    tc.draw(gs::sampled_from(BLOCKS.to_vec())) as usize
}

#[hegel::test(derandomize = true, database = None::<String>)]
fn a_chunk_header_reads_back_and_a_flipped_bit_is_seen(tc: TestCase) {
    let seq = any32(&tc).max(1);
    let fields = [
        u64::from(any32(&tc)),
        any64(&tc),
        any64(&tc),
        u64::from(seq),
        any64(&tc),
        u64::from(any32(&tc)),
    ];
    let mut block = vec![0xa5u8; block_size(&tc)];
    assert!(raw::chunk_put(&mut block, fields));
    assert_eq!(raw::chunk_get(&block), Some(fields));
    // The header's checksum covers its first 56 bytes.
    let at = flip(&tc, &mut block, 56);
    assert_eq!(raw::chunk_get(&block), None, "a flipped bit in byte {at}");
}

#[hegel::test(derandomize = true, database = None::<String>)]
fn a_chunk_header_takes_no_sequence_number_zero_and_no_field_too_wide(tc: TestCase) {
    let mut block = vec![0u8; 512];
    assert!(raw::chunk_put(&mut block, [1, 2, 3, 0, 5, 6]));
    assert_eq!(raw::chunk_get(&block), None, "sequence numbers start at 1");
    let wide = u64::from(u32::MAX) + 1 + u64::from(any32(&tc));
    for field in [0, 3, 5] {
        let mut fields = [1u64; 6];
        fields[field] = wide;
        assert!(!raw::chunk_put(&mut block, fields));
    }
}

fn record_fields(tc: &TestCase) -> raw::RecordFields {
    let wide = || u128::from(any64(tc));
    let low = || u128::from(any32(tc));
    let parent = (wide() << 64) | wide();
    [
        wide(),
        low(),
        low(),
        wide(),
        wide(),
        wide(),
        parent,
        low(),
        low(),
        low(),
        low(),
        wide(),
        wide(),
        u128::from(between(tc, 0, 1)),
    ]
}

#[hegel::test(derandomize = true, database = None::<String>)]
fn a_record_reads_back_with_its_area_and_a_flipped_bit_is_seen(tc: TestCase) {
    let size = block_size(&tc);
    let room = raw::record_area(u32::try_from(size).unwrap_or(0));
    let len = between(&tc, 0, room) as usize;
    let area: Vec<u8> = (0..len).map(|i| (i * 7 + len) as u8).collect();
    let fields = record_fields(&tc);
    let mut block = vec![0x5au8; size];
    assert!(raw::record_put(&mut block, fields, &area));
    assert_eq!(raw::record_get(&block), Some((fields, area.as_slice())));
    // The record's checksum covers the whole block.
    let at = flip(&tc, &mut block, size);
    assert_eq!(raw::record_get(&block), None, "a flipped bit in byte {at}");
}

#[hegel::test(derandomize = true, database = None::<String>)]
fn a_record_takes_no_area_larger_than_its_block_leaves(tc: TestCase) {
    let size = block_size(&tc);
    let room = raw::record_area(u32::try_from(size).unwrap_or(0)) as usize;
    let area = vec![1u8; room + 1 + between(&tc, 0, 64) as usize];
    let mut block = vec![0u8; size];
    assert!(!raw::record_put(&mut block, record_fields(&tc), &area));
    assert!(raw::record_put(
        &mut block,
        record_fields(&tc),
        &area[..room]
    ));
}

#[hegel::test(derandomize = true, database = None::<String>)]
fn a_record_takes_no_field_too_wide(tc: TestCase) {
    let mut block = vec![0u8; 4096];
    // Slot, class and the places are 32 bits; whether the log was removed
    // is 0 or 1; the parent alone is 128.
    for field in [1usize, 2, 7, 8, 9, 10, 13] {
        let mut fields = record_fields(&tc);
        fields[field] = u128::from(u32::MAX) + 1 + u128::from(any32(&tc));
        assert!(!raw::record_put(&mut block, fields, &[]), "field {field}");
    }
    let mut fields = record_fields(&tc);
    fields[13] = 2;
    assert!(!raw::record_put(&mut block, fields, &[]));
}

#[hegel::test(derandomize = true, database = None::<String>)]
fn a_flush_table_reads_back_and_a_flipped_bit_is_seen(tc: TestCase) {
    let logs = between(&tc, 0, 300);
    let entries: Vec<(u64, u64)> = (0..logs).map(|_| (any64(&tc), any64(&tc))).collect();
    let seq = any64(&tc);
    let block = block_size(&tc);
    let len = raw::table_bytes(logs).div_ceil(block) * block;
    let mut copy = vec![0xffu8; len];
    assert!(raw::table_put(&mut copy, seq, &entries));
    assert_eq!(raw::table_get(&copy, logs), Some(seq));
    for (slot, entry) in (0u32..).zip(&entries) {
        assert_eq!(raw::table_entry(&copy, slot), *entry);
    }
    // A table of another number of logs is not this one.
    assert_eq!(raw::table_get(&copy, logs + 1), None);
    let at = flip(&tc, &mut copy, len);
    assert_eq!(
        raw::table_get(&copy, logs),
        None,
        "a flipped bit in byte {at}"
    );
}

fn config(tc: &TestCase) -> Option<(WalConfig, u32)> {
    let block = tc.draw(gs::sampled_from(vec![512u32, 4096]));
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

#[hegel::test(derandomize = true, database = None::<String>)]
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

#[hegel::test(derandomize = true, database = None::<String>)]
fn arbitrary_bytes_are_parsed_without_a_panic(tc: TestCase) {
    let bytes = tc.draw(gs::binary().min_size(0).max_size(9000));
    let _: Option<raw::ChunkFields> = raw::chunk_get(&bytes);
    if let Some((_, area)) = raw::record_get(&bytes) {
        assert!(area.len() <= bytes.len());
    }
    let logs = between(&tc, 0, 600);
    if raw::table_get(&bytes, logs).is_some() {
        for slot in 0..logs {
            let _: (u64, u64) = raw::table_entry(&bytes, slot);
        }
    }
    if let Some((ours, _)) = config(&tc) {
        let _: Option<bool> = raw::pool_check(&bytes, &ours, 7);
    }
}
