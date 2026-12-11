// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Each refusal of the plan and of `Logs::new` by its `ConfigError`
//! (contract C2), alone as the reason wherever it can be: sizes that pass
//! every other check, and are taken once the one thing is put right.
//!
//! `plan.rs` has `EntryMax`, `Quota`, `Classes`, `Counts` and a chunk off
//! a block; `formats.rs` has `Format`. `DurableWrites` cannot be reached
//! here: the plan refuses durable writes on macOS only without the
//! crate's `sim` feature, which these tests are built with, and takes
//! them everywhere else.

use super::rig::{BLOCK, limits, sizes};
use longshore_common::sim::{Faults, SimIo};
use longshore_file::check::must;
use ultragraphdb_transactions_wal::{
    ConfigError, Extents, Limits, LogClass, Logs, Plain, WalConfig, WalSizes,
};

/// Why the plan refuses `sizes` on `limits`; `None` when it takes them.
fn refused(limits: Limits, sizes: WalSizes) -> Option<ConfigError> {
    WalConfig::plan(limits, sizes).err()
}

/// Limits as the rig's with blocks of `block` bytes, and sizes as the
/// rig's in those blocks: eight chunks of eight blocks, two logs of
/// entries up to two blocks.
fn in_blocks_of(block: u32) -> (Limits, WalSizes) {
    let limits = Limits::BASE
        .with_buffers(1)
        .with_buffer_size(4 * block)
        .with_small_buffer_size(1024)
        .with_aligned_buffers(8)
        .with_aligned_buffer_size(4 * block)
        .with_block_size(block);
    let class = LogClass::new(2, 2 * block, 6 * u64::from(block)).with_chunks(4);
    let sizes = WalSizes::new(8 * u64::from(block), 8).with_class(class);
    (limits, sizes)
}

#[test]
fn a_block_is_a_power_of_two() {
    // Three times 4,096: whole in everything, and no power of two.
    let (odd, in_odd) = in_blocks_of(3 * 4096);
    assert_eq!(refused(odd, in_odd), Some(ConfigError::blocks()));
    let (even, in_even) = in_blocks_of(4 * 4096);
    assert_eq!(refused(even, in_even), None);
}

// No backend takes a block below 4,096 bytes, so the plan takes none: it
// returns no `Limits` a backend cannot be built from.
#[test]
fn a_block_is_at_least_4096_bytes() {
    for block in [512, 1024, 2048] {
        let (limits, sizes) = in_blocks_of(block);
        assert_eq!(
            refused(limits, sizes),
            Some(ConfigError::blocks()),
            "{block}"
        );
    }
    for block in [4096, 8192, 65536] {
        let (limits, sizes) = in_blocks_of(block);
        let (planned, _) = must(WalConfig::plan(limits, sizes), "a block a backend takes");
        // The backend's own check of what it is built from.
        planned.validate();
        let _: SimIo = SimIo::new(planned, 1, Faults::NONE);
    }
}

#[test]
fn a_block_aligned_buffer_holds_two_blocks() {
    // Entries of one block, so that nothing else is too large for it.
    let class = LogClass::new(2, BLOCK, 2 * u64::from(BLOCK));
    let sizes = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(class);
    let one = limits().with_aligned_buffer_size(BLOCK);
    assert_eq!(refused(one, sizes), Some(ConfigError::blocks()));
    let two = limits().with_aligned_buffer_size(2 * BLOCK);
    assert_eq!(refused(two, sizes), None);
    // Not whole blocks.
    let off = limits().with_aligned_buffer_size(2 * BLOCK + 512);
    assert_eq!(refused(off, sizes), Some(ConfigError::blocks()));
}

#[test]
fn the_chunks_together_have_blocks_a_u32_counts() {
    let class = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK));
    // Chunks of 2^20 blocks: 4,096 of them are 2^32 blocks.
    let chunk = u64::from(BLOCK) << 20;
    let over = WalSizes::new(chunk, 4096).with_class(class);
    assert_eq!(refused(limits(), over), Some(ConfigError::blocks()));
    let most = WalSizes::new(chunk, 4095).with_class(class);
    assert_eq!(refused(limits(), most), None);
    // Exactly 2^32 − 1 blocks, the most C2 takes: 65,535 chunks of 65,537
    // blocks, since 2^32 − 1 = (2^16 − 1)(2^16 + 1).
    let exact = WalSizes::new(u64::from(BLOCK) * 65_537, 65_535).with_class(class);
    assert_eq!(refused(limits(), exact), None);
    // One chunk of 2^32 blocks, and of 2^32 − 1 in a pool of two.
    let huge = WalSizes::new(u64::from(BLOCK) << 32, 8).with_class(class);
    assert_eq!(refused(limits(), huge), Some(ConfigError::blocks()));
    let one = WalSizes::new(u64::from(BLOCK) * u64::from(u32::MAX), 2).with_class(LogClass::new(
        1,
        2 * BLOCK,
        6 * u64::from(BLOCK),
    ));
    assert_eq!(refused(limits(), one), Some(ConfigError::blocks()));
}

// The window is measured against the largest entry as it lies on disk, in
// whole blocks: an entry of 4,097 bytes fills two.
#[test]
fn a_window_is_twice_the_largest_entry_rounded_to_blocks() {
    let short = LogClass::new(2, 4097, 12_288);
    let below = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(short);
    assert_eq!(refused(limits(), below), Some(ConfigError::window()));
    let least = LogClass::new(2, 4097, 16_384);
    let fits = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(least);
    assert_eq!(refused(limits(), fits), None);
}

#[test]
fn counts_of_the_sets_own_that_overflow_are_refused() {
    let tokens = Some(ConfigError::tokens());
    // Operations: the writes, the reads and the set's own.
    assert_eq!(refused(limits(), sizes().with_writes(u32::MAX)), tokens);
    assert_eq!(refused(limits(), sizes().with_reads(u32::MAX)), tokens);
    // Log slots. The quotas of so many are beyond any pool as well, which
    // the plan would say next.
    let many = LogClass::new(u32::MAX, 2 * BLOCK, 6 * u64::from(BLOCK));
    let few = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK));
    let slots = WalSizes::new(8 * u64::from(BLOCK), 8)
        .with_class(many)
        .with_class(few);
    assert_eq!(refused(limits(), slots), tokens);
    // The chunks the logs may own together, beyond a `u64`: refused, and
    // not a panic.
    let greedy = many.with_chunks(u32::MAX);
    let quotas = WalSizes::new(8 * u64::from(BLOCK), 8)
        .with_class(greedy)
        .with_class(greedy);
    assert_eq!(refused(limits(), quotas), tokens);
}

// The file set's plan counts the backend's buffers before the set's own
// are added: with them, a `u32` no longer names every buffer, and no
// backend could be built from the `Limits` returned.
#[test]
fn buffers_a_u32_cannot_name_are_refused() {
    let reads = u32::MAX - 100;
    assert_eq!(
        refused(limits(), sizes().with_reads(reads)),
        Some(ConfigError::tokens())
    );
    // As many as fit are planned, and a backend takes what is returned.
    let most = u32::MAX / 4;
    let (planned, config) = must(
        WalConfig::plan(limits(), sizes().with_reads(most)),
        "a plan with many reads",
    );
    planned.validate();
    // C2: staging for the one table block and the two records, three
    // blocks of an extent of sixteen; a buffer of zeros; one to scan with
    // a read.
    assert_eq!(config.own_extents(), 1 + 1 + most);
    assert_eq!(planned.aligned_buffers(), 8 + 2 + most);
}

#[test]
fn what_the_file_set_refuses_is_passed_on() {
    let files = |e| Some(ConfigError::files(e));
    // A token range that overflows.
    let base = sizes().with_token_base(u64::MAX - 3);
    assert_eq!(
        refused(limits(), base),
        files(longshore_file::ConfigError::Tokens)
    );
    // Spans: the file set is planned with one more than an entry's, and
    // takes at most 1,024.
    let roomy = limits().with_small_buffer_size(16 * 1024);
    assert_eq!(refused(roomy, sizes().with_spans(1023)), None);
    assert_eq!(
        refused(roomy, sizes().with_spans(1024)),
        files(longshore_file::ConfigError::Spans)
    );
    // A small buffer of 1,024 bytes holds a list of 85 spans, at 12 bytes
    // each.
    assert_eq!(refused(limits(), sizes().with_spans(84)), None);
    assert_eq!(
        refused(limits(), sizes().with_spans(85)),
        files(longshore_file::ConfigError::ClassSize)
    );
}

// A build that fails keeps none of its caller's buffers.
#[test]
fn a_set_is_not_built_from_fewer_buffers_than_it_takes() {
    let (planned, config) = must(WalConfig::plan(limits(), sizes()), "the plan");
    let own = config.own_extents();
    let mut short = Extents::new(planned.aligned(0), own - 1);
    let before = short.free_count();
    let refused = Logs::<Plain>::new(config, &planned, &mut short).err();
    assert_eq!(refused, Some(ConfigError::extents()));
    assert_eq!(short.free_count(), before, "what it took is given back");
    // With exactly its own it is built, and takes them all.
    let mut exact = Extents::new(planned.aligned(0), own);
    let _: Logs<Plain> = must(Logs::new(config, &planned, &mut exact), "the set");
    assert_eq!(exact.free_count(), 0);
}
