// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

#![no_main]
//! What `longshore_wal` reads from its pool on opening comes from a disk
//! it does not control: a torn write, a flipped bit, another program's
//! bytes. Its parsers of the pool's header, a chunk's header, a log's
//! record and the flush table must never panic or read out of bounds on
//! any bytes, and what they accept must read back the same when it is
//! written again. The first byte picks how many logs the table is read
//! for.

use libfuzzer_sys::fuzz_target;
use longshore_wal::raw;
use longshore_wal::{Limits, LogClass, WalConfig, WalSizes};

/// A plan to check a header against.
fn config() -> WalConfig {
    let class = LogClass::new(2, 8192, 5 * 4096).with_chunks(4);
    let sizes = WalSizes::new(8 * 4096, 8).with_class(class);
    let limits = Limits::BASE
        .with_small_buffer_size(1024)
        .with_aligned_buffers(2)
        .with_aligned_buffer_size(16 * 4096)
        .with_block_size(4096);
    match WalConfig::plan(limits, sizes) {
        Ok((_, config)) => config,
        Err(e) => panic!("the plan: {e:?}"),
    }
}

fuzz_target!(|data: &[u8]| {
    let (logs, block) = match data.split_first() {
        Some((&n, rest)) => (u32::from(n), rest),
        None => (0, data),
    };
    if let Some(fields) = raw::chunk_get(block) {
        let mut again = vec![0u8; block.len()];
        assert!(raw::chunk_put(&mut again, fields));
        assert_eq!(raw::chunk_get(&again), Some(fields));
    }
    if let Some((fields, area)) = raw::record_get(block) {
        let mut again = vec![0u8; block.len()];
        assert!(raw::record_put(&mut again, fields, area));
        assert_eq!(raw::record_get(&again), Some((fields, area)));
    }
    if let Some(seq) = raw::table_get(block, logs) {
        let entries: Vec<(u64, u64)> = (0..logs).map(|slot| raw::table_entry(block, slot)).collect();
        let mut again = vec![0u8; block.len()];
        assert!(raw::table_put(&mut again, seq, &entries));
        assert_eq!(raw::table_get(&again, logs), Some(seq));
    }
    let ours = config();
    if raw::pool_check(block, &ours, 7) == Some(true) {
        let mut again = vec![0u8; block.len()];
        raw::pool_put(&mut again, &ours, 7);
        assert_eq!(again, block, "a header of this plan is written one way");
    }
});
