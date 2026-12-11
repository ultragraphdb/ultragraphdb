// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

#![no_main]
//! What `ultragraphdb_transactions_wal` reads from its pool on opening comes from a disk
//! it does not control: a torn write, a flipped bit, another program's
//! bytes. Its parsers of the pool's header, a table block, a log's entry
//! in it and a log's record must never panic or read out of bounds on any
//! bytes, and what they accept must read back the same when it is written
//! again. The first bytes pick the place a block is read for and the
//! bounds an entry is held to.

use libfuzzer_sys::fuzz_target;
use ultragraphdb_transactions_wal::{
    TABLE_EDGES, entry_get, entry_len, entry_link, entry_put, pool_check, pool_put, record_get,
    record_put, table_get, table_seal, table_start,
};

/// The plan a header is checked against, which the seeds' generator
/// (`examples/wal_blocks_seeds.rs`) writes its header for.
#[path = "wal_blocks_plan.rs"]
mod plan;
use plan::{TAG, config};

fuzz_target!(|data: &[u8]| {
    let Some((pick, block)) = data.split_first_chunk::<8>() else {
        return;
    };
    let place = (u32::from(pick[0]), u32::from(pick[1] & 1));
    if let Some((seq, born, area)) = record_get(block, place) {
        let mut again = vec![0u8; block.len()];
        assert!(record_put(&mut again, seq, place, born, area));
        assert_eq!(record_get(&again, place), Some((seq, born, area)));
    }
    let at = [
        u32::from(pick[0]),
        u32::from(pick[1] & 1),
        u32::from(pick[2] & 3),
        u32::from(pick[3]),
    ];
    if let Some(barrier) = table_get(block, at) {
        let mut again = block.to_vec();
        assert!(table_start(&mut again, barrier, at));
        let (head, tail) = TABLE_EDGES;
        let end = block.len() - tail;
        again[head..end].copy_from_slice(&block[head..end]);
        table_seal(&mut again);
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
    if let Some(Some((fields, links))) = entry_get(bytes, bounds) {
        assert!(links <= bounds[0]);
        let chain: Vec<(u32, u32)> = (0..links).map(|i| entry_link(bytes, i)).collect();
        for &(chunk, used) in &chain {
            assert!(chunk < bounds[1] && used <= bounds[2]);
        }
        let mut again = vec![0u8; entry_len(bounds[0]).unwrap_or(0)];
        assert!(entry_put(&mut again, &fields, &chain));
        assert_eq!(entry_get(&again, bounds), Some(Some((fields, links))));
    }
    let ours = config();
    if pool_check(block, &ours, TAG) == Some(true) {
        let mut again = vec![0u8; block.len()];
        pool_put(&mut again, &ours, TAG);
        assert_eq!(again, block, "a header of this plan is written one way");
    }
});
