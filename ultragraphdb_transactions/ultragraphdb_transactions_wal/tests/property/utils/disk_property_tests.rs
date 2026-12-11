// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What the set writes of its own pool, as bytes (contract C4): its
//! header is its plan's and its format's alone, holds zeros where no field
//! is, is accepted only as the set writes it (its reserved bytes zero
//! among the rest), and is read only from a block that holds every class
//! a plan may have.

use crate::utils_test::blocks_draw::config;
use crate::utils_test::draw::{any64, between, flip};
use crate::utils_test::must::must;
use crate::utils_test::set_draw::{cases, int, pick};
use crate::utils_test::set_rig::BLOCK;
use hegel::TestCase;
use hegel::generators as gs;
use longshore_common::io::Limits;
use ultragraphdb_tool_bdd::TestResult;
use ultragraphdb_transactions_wal::{
    CLASSES_MOST, LogClass, TestRig, WalConfig, WalSizes, pool_check, pool_put, reseal,
};

#[hegel::test]
fn a_pool_header_is_its_plans_and_its_formats_alone(tc: TestCase) {
    let (Some((ours, block)), Some((other, other_block))) = (config(&tc), config(&tc)) else {
        return;
    };
    let tag = any64(&tc);
    let mut header = vec![0u8; block as usize];
    pool_put(&mut header, &ours, tag);
    assert_eq!(pool_check(&header, &ours, tag), Some(true));
    assert_eq!(pool_check(&header, &ours, tag.wrapping_add(1)), Some(false));
    if other != ours && other_block == block {
        assert_eq!(pool_check(&header, &other, tag), Some(false));
    }
    let at = flip(&tc, &mut header, block as usize);
    assert_eq!(
        pool_check(&header, &ours, tag),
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
    pool_put(&mut header, &ours, 7);
    let at = if tc.draw(gs::booleans()) {
        between(&tc, 36, 39) as usize
    } else {
        between(&tc, 64, block - 9) as usize
    };
    header[at] = u8::try_from(between(&tc, 1, 255)).unwrap_or(1);
    ultragraphdb_transactions_wal::reseal(&mut header);
    assert_eq!(pool_check(&header, &ours, 7), Some(false), "byte {at}");
}

/// The pool's header is read only from a block that holds every class a
/// plan may have: its head of 40 bytes, 24 bytes for each of
/// [`CLASSES_MOST`] classes, and its checksum of 8 (`disk.rs`'s
/// `check_pool`). A byte fewer is no header, whatever it holds; the
/// least that holds them is one.
#[test]
fn a_header_shorter_than_every_class_it_may_hold_is_no_pool() -> TestResult {
    let (_, config) = must(
        WalConfig::plan(TestRig::limits(), TestRig::sizes()),
        "the plan",
    )?;
    let least = 40 + CLASSES_MOST * 24 + 8;
    for (len, found) in [(least - 1, None), (least, Some(true))] {
        let mut block = vec![0u8; len];
        pool_put(&mut block, &config, 7);
        assert_eq!(pool_check(&block, &config, 7), found, "{len} bytes");
    }
    Ok(())
}

fn sample_config() -> TestResult<WalConfig> {
    let class = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK))
        .with_chunks(3)
        .with_entries(16);
    let sizes = WalSizes::new(8 * u64::from(BLOCK), 6).with_class(class);
    let base = Limits::BASE
        .with_small_buffer_size(1024)
        .with_aligned_buffers(4)
        .with_aligned_buffer_size(16 * BLOCK)
        .with_block_size(BLOCK);
    Ok(must(WalConfig::plan(base, sizes), "the sample plan")?.1)
}

/// A byte of the header to change: within its fields three times in four
/// (the reserved bytes 32 to 47 among them, often), anywhere before its
/// checksum otherwise.
fn edit_at(tc: &TestCase) -> usize {
    let (low, high) = pick(tc, &[(0u64, 80u64), (0, 80), (32, 47), (0, 4087)]);
    int(tc, low, high) as usize
}

/// One to three bytes of a pool's header changed and the block resealed:
/// the check accepts it only if it is the header the set writes.
#[hegel::test(cases(600))]
fn the_pool_header_is_accepted_only_canonical(tc: TestCase) {
    let cfg = sample_config();
    assert!(cfg.is_ok(), "{cfg:?}");
    let Ok(cfg) = cfg else {
        return;
    };
    let mut canonical = vec![0u8; BLOCK as usize];
    pool_put(&mut canonical, &cfg, 7);
    assert_eq!(pool_check(&canonical, &cfg, 7), Some(true));
    let mut block = canonical.clone();
    for _ in 0..int(&tc, 1, 3) {
        let at = edit_at(&tc);
        block[at] ^= tc.draw(gs::integers::<u8>().min_value(1));
    }
    reseal(&mut block);
    if pool_check(&block, &cfg, 7) == Some(true) {
        let differs = block.iter().zip(&canonical).position(|(a, b)| a != b);
        assert_eq!(differs, None, "a header accepted that differs at this byte");
    }
}
