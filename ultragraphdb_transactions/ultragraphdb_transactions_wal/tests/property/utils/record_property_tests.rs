// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A log's record, as bytes (contract C8): it reads back as it was
//! written, with its area, a record with one bit flipped is never taken
//! for a good one, and it is taken only as the copy of its own slot.

use crate::utils_test::blocks_draw::block_size;
use crate::utils_test::draw::{any32, any64, between, flip};
use hegel::TestCase;
use ultragraphdb_transactions_wal::{record_area, record_get, record_put};

#[hegel::test]
fn a_record_reads_back_with_its_area_and_a_flipped_bit_is_seen(tc: TestCase) {
    let size = block_size(&tc);
    let room = record_area(u32::try_from(size).unwrap_or(0));
    let len = between(&tc, 0, room) as usize;
    let area: Vec<u8> = (0..len).map(|i| (i * 7 + len) as u8).collect();
    let (seq, born) = (any64(&tc), any64(&tc));
    let place = (any32(&tc), between(&tc, 0, 1));
    let mut block = vec![0x5au8; size];
    assert!(record_put(&mut block, seq, place, born, &area));
    let read = record_get(&block, place);
    assert_eq!(read, Some((seq, born, area.as_slice())));
    // A record is taken only as the copy of the slot it was written for.
    let other = (place.0.wrapping_add(1), place.1);
    assert_eq!(record_get(&block, other), None);
    assert_eq!(record_get(&block, (place.0, 1 - place.1)), None);
    // The record's checksum covers the whole block.
    let at = flip(&tc, &mut block, size);
    let seen = record_get(&block, place);
    assert_eq!(seen, None, "a flipped bit in byte {at}");
}

#[hegel::test]
fn a_record_takes_no_area_larger_than_its_block_leaves(tc: TestCase) {
    let size = block_size(&tc);
    let room = record_area(u32::try_from(size).unwrap_or(0)) as usize;
    let area = vec![1u8; room + 1 + between(&tc, 0, 64) as usize];
    let mut block = vec![0u8; size];
    assert!(!record_put(&mut block, 1, (0, 0), 1, &area));
    assert!(record_put(&mut block, 1, (0, 0), 1, &area[..room]));
}

/// The least record is its head and its checksum, 48 bytes, with no
/// area: what reading takes, writing makes.
#[test]
fn a_record_of_no_area_in_the_least_block_reads_back() {
    let mut block = [0u8; 48];
    assert!(record_put(&mut block, 3, (1, 1), 5, &[]));
    assert_eq!(record_get(&block, (1, 1)), Some((3, 5, &[][..])));
    assert!(!record_put(&mut [0u8; 47], 3, (1, 1), 5, &[]));
}
