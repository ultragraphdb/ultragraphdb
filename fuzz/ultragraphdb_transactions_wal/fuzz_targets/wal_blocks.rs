// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

#![no_main]
//! What `longshore_wal` reads from its pool on opening comes from a disk
//! it does not control: a torn write, a flipped bit, another program's
//! bytes. Its parsers of the pool's header, a table block, a log's entry
//! in it and a log's record must never panic or read out of bounds on any
//! bytes, and what they accept must read back the same when it is written
//! again. The first bytes pick the place a block is read for and the
//! bounds an entry is held to.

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
    let Some((pick, block)) = data.split_first_chunk::<8>() else {
        return;
    };
    let place = (u32::from(pick[0]), u32::from(pick[1] & 1));
    if let Some((seq, born, area)) = raw::record_get(block, place) {
        let mut again = vec![0u8; block.len()];
        assert!(raw::record_put(&mut again, seq, place, born, area));
        assert_eq!(raw::record_get(&again, place), Some((seq, born, area)));
    }
    let at = [
        u32::from(pick[0]),
        u32::from(pick[1] & 1),
        u32::from(pick[2] & 3),
        u32::from(pick[3]),
    ];
    if let Some(barrier) = raw::table_get(block, at) {
        let mut again = block.to_vec();
        assert!(raw::table_start(&mut again, barrier, at));
        let (head, tail) = raw::TABLE_EDGES;
        let end = block.len() - tail;
        again[head..end].copy_from_slice(&block[head..end]);
        raw::table_seal(&mut again);
        assert_eq!(again, block, "a table block is written one way");
    }
    // An entry anywhere in the bytes, held to small bounds so that chains
    // are met often.
    let bounds = [
        u32::from(pick[4] & 15),
        u32::from(pick[5]) + 1,
        u32::from(pick[6]) + 1,
    ];
    let from = usize::from(pick[7]).min(block.len());
    let bytes = &block[from..];
    if let Some(Some((fields, links))) = raw::entry_get(bytes, bounds) {
        assert!(links <= bounds[0]);
        let chain: Vec<(u32, u32)> = (0..links).map(|i| raw::entry_link(bytes, i)).collect();
        for &(chunk, used) in &chain {
            assert!(chunk < bounds[1] && used <= bounds[2]);
        }
        let mut again = vec![0u8; raw::entry_len(bounds[0]).unwrap_or(0)];
        assert!(raw::entry_put(&mut again, &fields, &chain));
        assert_eq!(raw::entry_get(&again, bounds), Some(Some((fields, links))));
    }
    let ours = config();
    if raw::pool_check(block, &ours, 7) == Some(true) {
        let mut again = vec![0u8; block.len()];
        raw::pool_put(&mut again, &ours, 7);
        assert_eq!(again, block, "a header of this plan is written one way");
    }
});
