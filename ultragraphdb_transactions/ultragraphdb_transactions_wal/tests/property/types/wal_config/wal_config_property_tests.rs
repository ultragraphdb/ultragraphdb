// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The plan (contract C2): any sizes are refused for a reason C2 gives, or
//! planned with the pool and the buffers its tables say.

use crate::utils_test::draw::between;
use hegel::TestCase;
use hegel::generators as gs;
use ultragraphdb_transactions_wal::entry_len;
use ultragraphdb_transactions_wal::{ConfigError, Limits, LogClass, WalConfig, WalSizes};

/// The reasons C2 gives for refusing these sizes; empty when it plans
/// them.
fn refusals(
    block: u32,
    aligned: u32,
    chunk: u64,
    chunks: u32,
    classes: &[LogClass],
) -> Vec<ConfigError> {
    let mut why = Vec::new();
    let b = u64::from(block);
    if !chunk.is_multiple_of(b) || aligned < 2 * block {
        why.push(ConfigError::blocks());
    }
    if classes.is_empty() || classes.len() > 4 {
        why.push(ConfigError::classes());
    }
    let mut quota = 0u64;
    for c in classes.iter().take(4) {
        if c.logs() == 0 || c.entries() == 0 {
            why.push(ConfigError::classes());
        }
        let rounded = u64::from(c.entry_max()).next_multiple_of(b);
        if c.entry_max() == 0 || rounded > u64::from(aligned) || chunk < rounded {
            why.push(ConfigError::entry_max());
        }
        if !c.window_bytes().is_multiple_of(b) || c.window_bytes() < 2 * rounded {
            why.push(ConfigError::window());
        }
        // A log's entry in the table lies in one block, under the
        // block's head and before its checksum.
        let entry = entry_len(c.chunks()).map_or(u64::MAX, |n| n as u64);
        if c.chunks() < 2 || entry > b - 40 {
            why.push(ConfigError::quota());
        }
        quota += u64::from(c.logs()) * u64::from(c.chunks());
    }
    if quota > u64::from(chunks) {
        why.push(ConfigError::quota());
    }
    why
}

/// The places where sizes that C2 takes can be put wrong, one at a time.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Wrong {
    Nothing,
    BufferOfOneBlock,
    NoClass,
    FiveClasses,
    EntryOfNothing,
    EntryWiderThanABuffer,
    WindowABlockShort,
    WindowOffABlock,
    NoLogs,
    QuotaOfOne,
    QuotaWiderThanABlock,
    NoEntries,
    ChunkABlockShort,
    ChunkOffABlock,
    PoolAChunkShort,
}

const WRONGS: [Wrong; 15] = [
    Wrong::Nothing,
    Wrong::BufferOfOneBlock,
    Wrong::NoClass,
    Wrong::FiveClasses,
    Wrong::EntryOfNothing,
    Wrong::EntryWiderThanABuffer,
    Wrong::WindowABlockShort,
    Wrong::WindowOffABlock,
    Wrong::NoLogs,
    Wrong::QuotaOfOne,
    Wrong::QuotaWiderThanABlock,
    Wrong::NoEntries,
    Wrong::ChunkABlockShort,
    Wrong::ChunkOffABlock,
    Wrong::PoolAChunkShort,
];

/// Sizes that C2 takes, each at its least or a little above it, with one
/// thing put wrong, or nothing: so each of C2's limits is met from both
/// sides, alone. The blocks are ones a backend takes, of 4,096 bytes and
/// of 8,192, and what is planned is what a backend is built from.
#[hegel::test(test_cases = 400)]
fn the_plan_refuses_or_plans_what_c2_says(tc: TestCase) {
    let wrong = tc.draw(gs::sampled_from(WRONGS.to_vec()));
    let block = tc.draw(gs::sampled_from(vec![4096u32, 8192]));
    let b = u64::from(block);
    let per = if wrong == Wrong::BufferOfOneBlock {
        1
    } else {
        tc.draw(gs::sampled_from(vec![2u32, 4, 16]))
    };
    let aligned = block * per;
    let count = if wrong == Wrong::NoClass {
        0
    } else if wrong == Wrong::FiveClasses {
        5
    } else {
        between(&tc, 1, 4)
    };
    // The class that is put wrong, when a class is.
    let odd = between(&tc, 0, count.max(1) - 1);
    let mut classes = Vec::new();
    let mut quota = 0u64;
    let mut widest = 1u64;
    for i in 0..count {
        let here = i == odd;
        let mut blocks = u64::from(between(&tc, 1, 3).min(per));
        if here && wrong == Wrong::EntryWiderThanABuffer {
            blocks = u64::from(per) + 1;
        }
        widest = widest.max(blocks);
        // Whole blocks, or a little short of them.
        let mut entry = blocks * b - u64::from(between(&tc, 0, 1)) * 100;
        if here && wrong == Wrong::EntryOfNothing {
            entry = 0;
        }
        let least = 2 * blocks * b;
        let window = if here && wrong == Wrong::WindowABlockShort {
            least - b
        } else if here && wrong == Wrong::WindowOffABlock {
            least + 1
        } else {
            least + u64::from(between(&tc, 0, 2)) * b
        };
        let logs = if here && wrong == Wrong::NoLogs {
            0
        } else {
            between(&tc, 1, 3)
        };
        let chunks = if here && wrong == Wrong::QuotaOfOne {
            1
        } else if here && wrong == Wrong::QuotaWiderThanABlock {
            // One chunk more than a block holds beside an entry's 128
            // bytes, at 8 bytes a chunk.
            (block - 40 - 128) / 8 + 1
        } else {
            between(&tc, 2, 4)
        };
        let entries = if here && wrong == Wrong::NoEntries {
            0
        } else {
            between(&tc, 1, 3)
        };
        let class = LogClass::new(logs, u32::try_from(entry).unwrap_or(u32::MAX), window)
            .with_chunks(chunks)
            .with_entries(entries);
        quota += u64::from(logs) * u64::from(chunks);
        classes.push(class);
    }
    let room = widest * b;
    let chunk = if wrong == Wrong::ChunkABlockShort {
        room - b
    } else if wrong == Wrong::ChunkOffABlock {
        room + 1
    } else {
        room + u64::from(between(&tc, 0, 2)) * b
    };
    let chunks = if wrong == Wrong::PoolAChunkShort {
        quota.saturating_sub(1)
    } else {
        quota + u64::from(between(&tc, 0, 2))
    };
    let chunks = u32::try_from(chunks).unwrap_or(u32::MAX);
    let mut sizes = WalSizes::new(chunk, chunks);
    for class in &classes {
        sizes = sizes.with_class(*class);
    }
    let limits = Limits::BASE
        .with_small_buffer_size(1024)
        .with_aligned_buffers(3)
        .with_aligned_buffer_size(aligned)
        .with_block_size(block);
    let why = refusals(block, aligned, chunk, chunks, &classes);
    assert_eq!(
        why.is_empty(),
        wrong == Wrong::Nothing,
        "{wrong:?} gives {why:?}"
    );
    match WalConfig::plan(limits, sizes) {
        Err(e) => assert!(why.contains(&e), "{wrong:?}: {e:?} is not among {why:?}"),
        Ok((planned, config)) => {
            assert!(
                why.is_empty(),
                "{wrong:?}: planned, though C2 refuses with {why:?}"
            );
            let logs: u32 = classes.iter().map(LogClass::logs).sum();
            // Each class's entries, as many to a table block as fit.
            let table: u64 = classes
                .iter()
                .map(|c| {
                    let entry = entry_len(c.chunks()).map_or(u64::MAX, |n| n as u64);
                    u64::from(c.logs()).div_ceil((b - 40) / entry)
                })
                .sum();
            let blocks = 2 + 2 * table + 2 * u64::from(logs) + u64::from(chunks) * (chunk / b);
            assert_eq!(config.pool_bytes(), blocks * b);
            // A table copy and a record a log are staged; with a buffer of
            // zeros and one to scan with for each of the four reads
            // planned by default.
            let staged = table + u64::from(logs);
            let own = staged.div_ceil(u64::from(per)) + 1 + 4;
            assert_eq!(u64::from(config.own_extents()), own);
            assert_eq!(planned.aligned_buffers(), 3 + config.own_extents());
            // The backend's own check of the `Limits` it is built from.
            planned.validate();
        }
    }
}
