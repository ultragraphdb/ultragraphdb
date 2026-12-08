// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The plan: what it adds and what it refuses (contract C2).

use longshore_wal::{ConfigError, Limits, LogClass, WalConfig, WalSizes};

const BLOCK: u32 = 4096;
const EXTENT: u32 = 16 * BLOCK;

fn limits() -> Limits {
    Limits::BASE
        .with_buffers(1)
        .with_buffer_size(EXTENT)
        .with_small_buffer_size(1024)
        .with_aligned_buffers(8)
        .with_aligned_buffer_size(EXTENT)
        .with_block_size(BLOCK)
}

fn class() -> LogClass {
    LogClass::new(2, 8192, 5 * u64::from(BLOCK))
}

fn sizes() -> WalSizes {
    WalSizes::new(8 * u64::from(BLOCK), 8).with_class(class())
}

/// The plan for `sizes`, which must be taken.
fn planned(sizes: WalSizes) -> (Limits, WalConfig) {
    longshore_file::check::must(WalConfig::plan(limits(), sizes), "a plan")
}

/// Why the plan refuses `sizes`; `None` when it takes them.
fn refused(sizes: WalSizes) -> Option<ConfigError> {
    WalConfig::plan(limits(), sizes).err()
}

#[test]
fn the_plan_adds_the_sets_own_buffers_and_file() {
    let (limits_after, config) = planned(sizes());
    // Two logs: one table block and two records staged, which fit one
    // extent; a buffer of zeros; one to scan with for each of the four
    // reads planned by default.
    assert_eq!(config.own_extents(), 6);
    assert_eq!(limits_after.aligned_buffers(), 8 + 6);
    let (one_read, one) = planned(sizes().with_reads(1));
    assert_eq!(one.own_extents(), 3);
    assert_eq!(one_read.aligned_buffers(), 8 + 3);
    assert_eq!(limits_after.files_max(), limits().files_max() + 2);
    // On either side of the eight chunks of eight blocks: a header block,
    // a copy of the one table block and a record a log.
    assert_eq!(config.pool_bytes(), u64::from(BLOCK) * (2 + 2 + 4 + 64));
    // Tokens from 0 by default; how many is the next test's.
    assert_eq!(config.token_base(), 0);
}

// C2's table: an operation for each entry write and each read in flight,
// a record write a log, a barrier's table writes and its sync.
#[test]
fn the_plan_adds_an_operation_for_everything_in_flight_at_once() {
    let (after, config) = planned(sizes());
    // By default 64 writes and 4 reads; two logs' records, the one table
    // block, and two of the set's own: 73 operations of the pool. The
    // file set under it shares all but one of them, and has a slot of
    // its own for each of its two files and for a path: 75, with a token
    // each and one a file.
    assert_eq!(after.ops_max() - limits().ops_max(), 75);
    assert_eq!(config.tokens(), 77);
    // An entry lies in up to four spans by default; the file set is
    // planned with one more.
    assert_eq!(after.gather_spans(), 5);
    let least = sizes().with_writes(1).with_reads(1).with_spans(1);
    let (small, one) = planned(least);
    // 1 + 1 + (2 + 1 + 2) of the pool.
    assert_eq!(small.ops_max() - limits().ops_max(), 9);
    assert_eq!(one.tokens(), 11);
    assert_eq!(small.gather_spans(), 2);
    // A class more: three logs in a table block of their own.
    let wider = WalSizes::new(8 * u64::from(BLOCK), 16)
        .with_class(class())
        .with_class(LogClass::new(3, 4096, 2 * u64::from(BLOCK)));
    let (more, _) = planned(wider);
    assert_eq!(more.ops_max() - limits().ops_max(), 75 + 3 + 1);
}

#[test]
fn a_class_and_the_sizes_give_what_they_were_made_with() {
    let made = LogClass::new(3, 8192, 5 * u64::from(BLOCK));
    assert_eq!(
        (made.logs(), made.entry_max(), made.window_bytes()),
        (3, 8192, 5 * u64::from(BLOCK))
    );
    // The defaults: two chunks and 1,024 entries a log.
    assert_eq!((made.chunks(), made.entries()), (2, 1024));
    let other = made.with_chunks(7).with_entries(9);
    assert_eq!((other.chunks(), other.entries()), (7, 9));
    let two = sizes().with_class(made);
    assert_eq!(two.classes(), [class(), made]);
    assert_eq!(two.logs(), 2 + 3);
    assert_eq!(WalSizes::new(4096, 1).logs(), 0);
}

#[test]
fn sizes_off_a_block_are_refused() {
    let chunk = WalSizes::new(8 * u64::from(BLOCK) + 1, 8).with_class(class());
    assert_eq!(refused(chunk), Some(ConfigError::Blocks));
    let odd = limits().with_block_size(3000);
    assert_eq!(
        WalConfig::plan(odd, sizes()).expect_err("a block of 3000"),
        ConfigError::Blocks
    );
}

// C2: a buffer of one block is refused, whatever the block: here the
// largest power of two a `u32` holds, of which two do not fit one.
#[test]
fn a_buffer_of_one_block_is_refused_at_the_largest_block() {
    let block = 1u32 << 31;
    let large = limits()
        .with_block_size(block)
        .with_aligned_buffer_size(block);
    let wide = LogClass::new(2, 8192, 2 * u64::from(block));
    let sizes = WalSizes::new(2 * u64::from(block), 8).with_class(wide);
    assert_eq!(
        WalConfig::plan(large, sizes).expect_err("one block a buffer"),
        ConfigError::Blocks
    );
}

#[test]
fn an_entry_must_fit_a_buffer_and_a_chunk() {
    let none = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(LogClass::new(1, 0, 1 << 20));
    assert_eq!(refused(none), Some(ConfigError::EntryMax));
    let wide = LogClass::new(1, EXTENT + 1, 1 << 30);
    let over_buffer = WalSizes::new(64 * u64::from(BLOCK), 8).with_class(wide);
    assert_eq!(refused(over_buffer), Some(ConfigError::EntryMax));
    // The largest entry a buffer of sixteen blocks holds, in chunks of as
    // many.
    let most = LogClass::new(1, EXTENT, 2 * u64::from(EXTENT));
    let roomy = WalSizes::new(u64::from(EXTENT), 8).with_class(most);
    assert_eq!(refused(roomy), None);
    // The least entry the plan takes; a format's header is `Logs::new`'s.
    let least = LogClass::new(1, 1, 2 * u64::from(BLOCK));
    assert_eq!(
        refused(WalSizes::new(8 * u64::from(BLOCK), 8).with_class(least)),
        None
    );
    // A chunk of two blocks holds an entry of two, and none of three, nor
    // of two blocks and a byte, which fills three.
    let tight = LogClass::new(1, 2 * BLOCK, 6 * u64::from(BLOCK));
    let fits = WalSizes::new(2 * u64::from(BLOCK), 8).with_class(tight);
    assert_eq!(refused(fits), None);
    let byte = LogClass::new(1, 2 * BLOCK + 1, 6 * u64::from(BLOCK));
    let over_by_one = WalSizes::new(2 * u64::from(BLOCK), 8).with_class(byte);
    assert_eq!(refused(over_by_one), Some(ConfigError::EntryMax));
    let wider = LogClass::new(1, 3 * BLOCK, 6 * u64::from(BLOCK));
    let over_chunk = WalSizes::new(2 * u64::from(BLOCK), 8).with_class(wider);
    assert_eq!(refused(over_chunk), Some(ConfigError::EntryMax));
}

#[test]
fn a_window_holds_dead_space_and_an_entry() {
    let least = 2 * 8192;
    let ok = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(LogClass::new(2, 8192, least));
    assert_eq!(refused(ok), None);
    let short = LogClass::new(2, 8192, least - u64::from(BLOCK));
    let below = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(short);
    assert_eq!(refused(below), Some(ConfigError::Window));
    let off = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(LogClass::new(2, 8192, least + 1));
    assert_eq!(refused(off), Some(ConfigError::Window));
}

#[test]
fn quotas_fit_the_pool() {
    let none = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(class().with_chunks(0));
    assert_eq!(refused(none), Some(ConfigError::Quota));
    let one = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(class().with_chunks(1));
    assert_eq!(refused(one), Some(ConfigError::Quota));
    // Two, the least, for each of the two logs.
    let two = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(class().with_chunks(2));
    assert_eq!(refused(two), None);
    // Two logs of five chunks each in a pool of eight.
    let over = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(class().with_chunks(5));
    assert_eq!(refused(over), Some(ConfigError::Quota));
    let exact = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(class().with_chunks(4));
    assert_eq!(refused(exact), None);
    // Every class's logs together: two of four and one of three are nine.
    let other = LogClass::new(1, 4096, 2 * u64::from(BLOCK)).with_chunks(3);
    let classes = |chunks| {
        WalSizes::new(8 * u64::from(BLOCK), chunks)
            .with_class(class().with_chunks(4))
            .with_class(other)
    };
    assert_eq!(refused(classes(8)), Some(ConfigError::Quota));
    assert_eq!(refused(classes(11)), None);
}

#[test]
fn a_logs_entry_in_the_table_fits_one_block() {
    // An entry is 128 bytes and 8 a chunk of the quota; a block of 4,096
    // leaves it 4,056 beside the block's head and checksum: (4,056 − 128)
    // / 8 = 491 chunks, the most (C2, *Risks*).
    let one = LogClass::new(1, 8192, 5 * u64::from(BLOCK));
    let most = WalSizes::new(8 * u64::from(BLOCK), 2000).with_class(one.with_chunks(491));
    assert_eq!(refused(most), None);
    let over = WalSizes::new(8 * u64::from(BLOCK), 2000).with_class(one.with_chunks(492));
    assert_eq!(refused(over), Some(ConfigError::Quota));
}

#[test]
fn classes_are_one_to_four_and_not_empty() {
    assert_eq!(
        refused(WalSizes::new(8 * u64::from(BLOCK), 8)),
        Some(ConfigError::Classes)
    );
    let small = LogClass::new(1, 4096, 3 * u64::from(BLOCK));
    let mut four = WalSizes::new(8 * u64::from(BLOCK), 16);
    for _ in 0..4 {
        four = four.with_class(small);
    }
    assert_eq!(four.classes().len(), 4);
    assert_eq!(refused(four), None, "four, the most");
    let five = four.with_class(small);
    assert_eq!(refused(five), Some(ConfigError::Classes));
    // A class of one log and one entry is the least.
    let single = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(small.with_entries(1));
    assert_eq!(refused(single), None);
    let no_logs =
        WalSizes::new(8 * u64::from(BLOCK), 8).with_class(LogClass::new(0, 4096, 1 << 20));
    assert_eq!(refused(no_logs), Some(ConfigError::Classes));
    let no_entries = sizes().with_class(class().with_entries(0));
    assert_eq!(refused(no_entries), Some(ConfigError::Classes));
}

#[test]
fn counts_are_not_zero() {
    assert_eq!(refused(sizes().with_writes(0)), Some(ConfigError::Counts));
    assert_eq!(refused(sizes().with_reads(0)), Some(ConfigError::Counts));
    assert_eq!(refused(sizes().with_spans(0)), Some(ConfigError::Counts));
    // One of each is the least.
    for one in [
        sizes().with_writes(1),
        sizes().with_reads(1),
        sizes().with_spans(1),
    ] {
        assert_eq!(refused(one), None);
    }
}

#[test]
fn tokens_start_where_they_are_told() {
    let (_, config) = planned(sizes().with_token_base(1000));
    assert_eq!(config.token_base(), 1000);
}
