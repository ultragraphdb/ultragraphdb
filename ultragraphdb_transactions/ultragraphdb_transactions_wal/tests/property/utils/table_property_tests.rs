// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A block of the table, as bytes (contract C8): it reads back as it was
//! written, a block with one bit flipped is never taken for a good one,
//! and a block is taken only at its own place.

use crate::utils_test::blocks_draw::block_size;
use crate::utils_test::draw::{any32, any64, between, flip};
use hegel::TestCase;
use ultragraphdb_transactions_wal::{TABLE_EDGES, table_get, table_seal, table_start};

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
    assert!(table_start(&mut block, barrier, place));
    // Entries are the block's between its head and its checksum.
    let (head, tail) = TABLE_EDGES;
    for (i, byte) in block[head..size - tail].iter_mut().enumerate() {
        *byte = (i * 13) as u8;
    }
    table_seal(&mut block);
    assert_eq!(table_get(&block, place), Some(barrier));
    // A block is taken only at the place it was written for.
    for field in 0..4 {
        let mut other = place;
        other[field] = other[field].wrapping_add(1);
        assert_eq!(table_get(&block, other), None, "field {field}");
    }
    let at = flip(&tc, &mut block, size);
    let seen = table_get(&block, place);
    assert_eq!(seen, None, "a flipped bit in byte {at}");
}
