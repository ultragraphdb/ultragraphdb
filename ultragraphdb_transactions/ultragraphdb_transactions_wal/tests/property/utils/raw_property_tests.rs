// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What opening parses from the pool, through the surface the fuzz
//! targets use (`raw.rs`): each parser, on bytes it did not write, ends
//! without a panic, and what it takes keeps its bounds.

use crate::utils_test::blocks_draw::{block_size, config, extent};
use crate::utils_test::draw::{any32, any64, between};
use hegel::TestCase;
use hegel::generators as gs;
use ultragraphdb_transactions_wal::{
    entry_get, entry_len, entry_link, entry_put, pool_check, pool_put, record_get, record_put,
    table_get, table_seal, table_start,
};

/// Bytes a parser reads: drawn whole one time in four; else `made`, what
/// its writer wrote, with up to four bytes drawn over it, half of them in
/// its first 160, where the fields are, and, if `reseal`, its checksum
/// made right again three times in four, as the fuzzer `wal_open` makes
/// it after its edits. So a parser's checks of its fields are met, and
/// not its checksum's alone.
fn garbled(tc: &TestCase, mut made: Vec<u8>, reseal: bool) -> Vec<u8> {
    if between(tc, 0, 3) == 0 {
        return tc.draw(gs::binary().min_size(0).max_size(9000));
    }
    let last = u32::try_from(made.len().saturating_sub(1)).unwrap_or(0);
    for _ in 0..between(tc, 0, 4) {
        let within = if tc.draw(gs::booleans()) {
            last.min(159)
        } else {
            last
        };
        let at = between(tc, 0, within) as usize;
        made[at] = tc.draw(gs::integers::<u8>());
    }
    if reseal && between(tc, 0, 3) != 0 {
        ultragraphdb_transactions_wal::reseal(&mut made);
    }
    made
}

/// Each parser, on bytes it did not write (`garbled`), ends without a
/// panic, and what it takes keeps its bounds.
#[hegel::test]
fn arbitrary_bytes_are_parsed_without_a_panic(tc: TestCase) {
    let place = (any32(&tc), between(&tc, 0, 1));
    let mut record = vec![0u8; block_size(&tc)];
    let (seq, born) = (any64(&tc), any64(&tc));
    let user = tc.draw(gs::binary().max_size(64));
    assert!(record_put(&mut record, seq, place, born, &user));
    let record = garbled(&tc, record, true);
    if let Some((_, _, area)) = record_get(&record, place) {
        assert!(area.len() <= record.len());
    }
    let at = [
        any32(&tc),
        between(&tc, 0, 1),
        between(&tc, 0, 3),
        any32(&tc),
    ];
    let mut table = vec![0u8; block_size(&tc)];
    assert!(table_start(&mut table, any64(&tc), at));
    table_seal(&mut table);
    let table = garbled(&tc, table, true);
    let _: Option<u64> = table_get(&table, at);
    let (fields, chain, bounds) = extent(&tc);
    let mut entry = vec![0u8; entry_len(bounds[0]).unwrap_or(0)];
    assert!(entry_put(&mut entry, &fields, &chain));
    let entry = garbled(&tc, entry, false);
    if let Some(Some((_, links))) = entry_get(&entry, bounds) {
        assert!(links <= bounds[0]);
        for i in 0..links {
            let (chunk, used) = entry_link(&entry, i);
            assert!(chunk < bounds[1] && used <= bounds[2]);
        }
    }
    if let Some((ours, block)) = config(&tc) {
        let mut header = vec![0u8; block as usize];
        pool_put(&mut header, &ours, 7);
        let header = garbled(&tc, header, true);
        let _: Option<bool> = pool_check(&header, &ours, 7);
    }
}
