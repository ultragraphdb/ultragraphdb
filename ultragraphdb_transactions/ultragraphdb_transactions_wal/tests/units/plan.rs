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
    assert!(config.tokens() > 0);
    assert_eq!(config.token_base(), 0);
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

#[test]
fn an_entry_must_fit_a_buffer_and_a_chunk() {
    let none = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(LogClass::new(1, 0, 1 << 20));
    assert_eq!(refused(none), Some(ConfigError::EntryMax));
    let wide = LogClass::new(1, EXTENT + 1, 1 << 30);
    let over_buffer = WalSizes::new(64 * u64::from(BLOCK), 8).with_class(wide);
    assert_eq!(refused(over_buffer), Some(ConfigError::EntryMax));
    // A chunk of two blocks holds an entry of two, and none of three.
    let tight = LogClass::new(1, 2 * BLOCK, 6 * u64::from(BLOCK));
    let fits = WalSizes::new(2 * u64::from(BLOCK), 8).with_class(tight);
    assert!(WalConfig::plan(limits(), fits).is_ok());
    let wider = LogClass::new(1, 3 * BLOCK, 6 * u64::from(BLOCK));
    let over_chunk = WalSizes::new(2 * u64::from(BLOCK), 8).with_class(wider);
    assert_eq!(refused(over_chunk), Some(ConfigError::EntryMax));
}

#[test]
fn a_window_holds_dead_space_and_an_entry() {
    let least = 2 * 8192;
    let ok = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(LogClass::new(2, 8192, least));
    assert!(WalConfig::plan(limits(), ok).is_ok());
    let short = LogClass::new(2, 8192, least - u64::from(BLOCK));
    let below = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(short);
    assert_eq!(refused(below), Some(ConfigError::Window));
    let off = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(LogClass::new(2, 8192, least + 1));
    assert_eq!(refused(off), Some(ConfigError::Window));
}

#[test]
fn quotas_fit_the_pool() {
    let one = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(class().with_chunks(1));
    assert_eq!(refused(one), Some(ConfigError::Quota));
    // Two logs of five chunks each in a pool of eight.
    let over = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(class().with_chunks(5));
    assert_eq!(refused(over), Some(ConfigError::Quota));
    let exact = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(class().with_chunks(4));
    assert!(WalConfig::plan(limits(), exact).is_ok());
}

#[test]
fn a_logs_entry_in_the_table_fits_one_block() {
    // An entry is 128 bytes and 8 a chunk of the quota; a block of 4,096
    // leaves it 4,056.
    let one = LogClass::new(1, 8192, 5 * u64::from(BLOCK));
    let most = WalSizes::new(8 * u64::from(BLOCK), 2000).with_class(one.with_chunks(491));
    assert!(WalConfig::plan(limits(), most).is_ok());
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
    let mut five = WalSizes::new(8 * u64::from(BLOCK), 16);
    for _ in 0..5 {
        five = five.with_class(small);
    }
    assert_eq!(refused(five), Some(ConfigError::Classes));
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
}

#[test]
fn tokens_start_where_they_are_told() {
    let (_, config) = planned(sizes().with_token_base(1000));
    assert_eq!(config.token_base(), 1000);
}
