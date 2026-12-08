// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The pool's header is accepted only as the set writes it (its reserved
//! bytes zero among the rest), and every plan the set accepts keeps its
//! offsets signed and makes a pool.

use super::rig::BLOCK;
use super::{cases, int, int32, pick};
use hegel::generators as gs;
use hegel::TestCase;
use longshore_common::io::extents::Extents;
use longshore_common::io::{Completions, Io, Limits};
use longshore_common::sim::{DiskConfig, Faults, SimIo};
use longshore_file::check::must;
use longshore_wal::{raw, Event, LogClass, Logs, Plain, WalConfig, WalSizes};

fn sample_config() -> WalConfig {
    let class = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK))
        .with_chunks(3)
        .with_entries(16);
    let sizes = WalSizes::new(8 * u64::from(BLOCK), 6).with_class(class);
    let base = Limits::BASE
        .with_small_buffer_size(1024)
        .with_aligned_buffers(4)
        .with_aligned_buffer_size(16 * BLOCK)
        .with_block_size(BLOCK);
    must(WalConfig::plan(base, sizes), "the sample plan").1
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
#[hegel::test(cases(600), derandomize = true, database = None::<String>)]
fn the_pool_header_is_accepted_only_canonical(tc: TestCase) {
    let cfg = sample_config();
    let mut canonical = vec![0u8; BLOCK as usize];
    raw::pool_put(&mut canonical, &cfg, 7);
    assert_eq!(raw::pool_check(&canonical, &cfg, 7), Some(true));
    let mut block = canonical.clone();
    for _ in 0..int(&tc, 1, 3) {
        let at = edit_at(&tc);
        block[at] ^= tc.draw(gs::integers::<u8>().min_value(1));
    }
    raw::reseal(&mut block);
    if raw::pool_check(&block, &cfg, 7) == Some(true) {
        let differs = block.iter().zip(&canonical).position(|(a, b)| a != b);
        assert_eq!(differs, None, "a header accepted that differs at this byte");
    }
}

/// Sizes drawn for a plan.
struct PlanInput {
    block_shift: u32,
    aligned_mult_shift: u32,
    chunk_blocks: u32,
    chunks: u32,
    logs: u32,
    entry_blocks: u32,
    entries: u32,
    writes: u32,
    reads: u32,
}

fn plan_input(tc: &TestCase) -> PlanInput {
    PlanInput {
        block_shift: int32(tc, 12, 18),
        aligned_mult_shift: int32(tc, 1, 6),
        chunk_blocks: int32(tc, 2, 12),
        chunks: int32(tc, 2, 12),
        logs: int32(tc, 1, 4),
        entry_blocks: int32(tc, 1, 4),
        entries: int32(tc, 1, 32),
        writes: int32(tc, 1, 4),
        reads: int32(tc, 1, 4),
    }
}

/// Plan `inp`, its buffers `2^31` bytes if `huge`: what is planned keeps
/// its offsets signed, and makes a pool when it is small enough to try.
fn plan_and_create(inp: &PlanInput, huge: bool) {
    let block = 1u32 << inp.block_shift;
    let aligned = if huge {
        1u32 << 31
    } else {
        block.saturating_mul(1u32 << inp.aligned_mult_shift)
    };
    let chunk_bytes = u64::from(inp.chunk_blocks) * u64::from(block);
    let entry_max = inp.entry_blocks.saturating_mul(block).min(aligned);
    let window = 2u64.saturating_mul(u64::from(entry_max));
    let class = LogClass::new(inp.logs, entry_max, window)
        .with_chunks((inp.chunks / inp.logs).max(2))
        .with_entries(inp.entries);
    let sizes = WalSizes::new(chunk_bytes, inp.chunks)
        .with_class(class)
        .with_writes(inp.writes)
        .with_reads(inp.reads);
    let base = Limits::BASE
        .with_small_buffer_size(1024)
        .with_aligned_buffers(4)
        .with_aligned_buffer_size(aligned)
        .with_block_size(block);
    let Ok((limits, config)) = WalConfig::plan(base, sizes) else {
        return;
    };
    assert!(
        limits.aligned_buffer_size() <= i32::MAX as u32,
        "planned buffers of {} bytes",
        limits.aligned_buffer_size()
    );
    assert!(
        config.pool_bytes() <= i64::MAX as u64,
        "planned a pool of {} bytes",
        config.pool_bytes()
    );
    let total_aligned =
        u64::from(limits.aligned_buffers()) * u64::from(limits.aligned_buffer_size());
    if total_aligned <= 32 << 20 && config.pool_bytes() <= 32 << 20 {
        create_planned(limits, &config);
    }
}

/// Make a pool of `config` on a fresh disk: it is made.
fn create_planned(limits: Limits, config: &WalConfig) {
    let mut io = SimIo::new(limits, 7, Faults::NONE);
    let file_cap = usize::try_from(config.pool_bytes().max(1 << 20)).unwrap_or(32 << 20);
    io.setup_disk(
        DiskConfig::BASE
            .with_max_files(4)
            .with_max_dirs(2)
            .with_max_bytes_per_file(file_cap)
            .with_max_name_len(32)
            .with_write_log_entries(512)
            .with_write_log_bytes(32 << 20)
            .with_read_error_sectors(8)
            .with_sector_size(4096),
    );
    let mut x = Extents::new(limits.aligned(0), limits.aligned_buffers());
    let Ok(mut logs) = Logs::<Plain>::new(*config, &limits, &mut x) else {
        return;
    };
    must(logs.create(&mut io, &mut x, "/pool"), "create");
    let mut out = Completions::new(64);
    let mut events = Vec::new();
    for _ in 0..20_000 {
        must(io.tick(false, &mut out), "tick");
        while let Some(c) = out.pop() {
            let _: bool = logs.on_completion(&mut io, &mut x, c);
        }
        logs.poll(&mut io, &mut x);
        while let Some(e) = logs.next_event() {
            events.push(e);
        }
        if events
            .iter()
            .any(|e| matches!(e, Event::Ready | Event::Failed(_)))
        {
            break;
        }
    }
    assert!(events.contains(&Event::Ready), "planned create: {events:?}");
}

/// Sizes drawn, their buffers of 2 GiB one time in five: a plan made of
/// them keeps its offsets signed and makes a pool.
#[hegel::test(cases(150), derandomize = true, database = None::<String>)]
fn planned_configs_create_cleanly(tc: TestCase) {
    let inp = plan_input(&tc);
    let huge = tc.draw(gs::weighted_booleans(0.2));
    plan_and_create(&inp, huge);
}
