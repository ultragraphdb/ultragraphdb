// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Ephyra properties for pool header canonicality, plan-to-create bounds,
//! and custom `Format` implementations (`HEADER == block`, `SUM_BITS == 65`).

use crate::rig::{discard, opened_logs, release_ext, take_some, WalRig, BLOCK, EXTENT};
use ephyra::prelude::*;
use ephyra::{gens, signature, Config};
use longshore_common::io::extents::Extents;
use longshore_common::io::{Completions, Io, Limits};
use longshore_common::sim::{DiskConfig, Faults, SimIo};
use longshore_file::check::must;
use longshore_file::Span;
use longshore_wal::{
    raw, Event, Format, LogClass, Logs, Plain, Policy, Refused, WalConfig, WalSizes,
};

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
    must(WalConfig::plan(base, sizes), "sample plan").1
}

#[test]
fn pool_header_check_is_canonical() {
    let cfg = sample_config();
    let edit_gen = (
        gens::frequency(vec![
            (3, gens::int(0usize..=80).boxed()),
            (1, gens::int(0usize..=4087).boxed()),
        ]),
        gens::int(1u8..=255),
    );
    let gen = gens::vec(edit_gen).len(1..=3);
    let report = check(
        &Config::default()
            .name("wal_pool_header_canonical")
            .seed(11)
            .tests(600)
            .no_regressions(),
        gen,
        |edits: Vec<(usize, u8)>| -> Result<(), String> {
            let mut block = vec![0u8; BLOCK as usize];
            raw::pool_put(&mut block, &cfg, 7);
            for (offset, byte_val) in edits {
                block[offset] ^= byte_val;
            }
            raw::reseal(&mut block);
            if raw::pool_check(&block, &cfg, 7) == Some(true) {
                let mut canonical = vec![0u8; BLOCK as usize];
                raw::pool_put(&mut canonical, &cfg, 7);
                if block != canonical {
                    signature("non_canonical_pool_header");
                    return Err("pool_check accepted a non-canonical header".into());
                }
            }
            Ok(())
        },
    );
    report.assert_passed();
}

#[derive(Clone, Debug, ephyra::Arbitrary)]
struct PlanInput {
    #[ephyra(gen = gens::int(12u32..=18))]
    block_shift: u32,
    #[ephyra(gen = gens::int(1u32..=6))]
    aligned_mult_shift: u32,
    #[ephyra(gen = gens::int(2u32..=12))]
    chunk_blocks: u32,
    #[ephyra(gen = gens::int(2u32..=12))]
    chunks: u32,
    #[ephyra(gen = gens::int(1u32..=4))]
    logs: u32,
    #[ephyra(gen = gens::int(1u32..=4))]
    entry_blocks: u32,
    #[ephyra(gen = gens::int(1u32..=32))]
    entries: u32,
    #[ephyra(gen = gens::int(1u32..=4))]
    writes: u32,
    #[ephyra(gen = gens::int(1u32..=4))]
    reads: u32,
}

fn try_plan_create(inp: &PlanInput, huge_aligned: bool) -> Result<(), String> {
    let block = 1u32 << inp.block_shift;
    let aligned = if huge_aligned {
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
        return Ok(());
    };
    if limits.aligned_buffer_size() > i32::MAX as u32 {
        signature("plan_accepts_aligned_over_i32_max");
        return Err(format!(
            "aligned {} > i32::MAX",
            limits.aligned_buffer_size()
        ));
    }
    if config.pool_bytes() > i64::MAX as u64 {
        signature("plan_accepts_pool_over_i64_max");
        return Err(format!("pool_bytes {} > i64::MAX", config.pool_bytes()));
    }
    let total_aligned =
        u64::from(limits.aligned_buffers()) * u64::from(limits.aligned_buffer_size());
    if total_aligned > 32 << 20 || config.pool_bytes() > 32 << 20 {
        return Ok(());
    }
    run_planned_create(limits, &config)
}

fn run_planned_create(limits: Limits, config: &WalConfig) -> Result<(), String> {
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
        return Ok(());
    };
    logs.create(&mut io, &mut x, "/pool")
        .map_err(|e| format!("create refused: {e:?}"))?;
    let mut out = Completions::new(64);
    let mut events = Vec::new();
    for _ in 0..20_000 {
        must(io.tick(false, &mut out), "tick");
        while let Some(c) = out.pop() {
            discard(logs.on_completion(&mut io, &mut x, c));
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
    if !events.contains(&Event::Ready) {
        signature("planned_create_failed");
        return Err(format!("planned create failed: {events:?}"));
    }
    Ok(())
}

#[test]
fn planned_configs_create_cleanly() {
    let gen = (ephyra::any::<PlanInput>(), gens::bool_with(0.2));
    let report = check(
        &Config::default()
            .name("wal_plan_to_create")
            .seed(19)
            .tests(150)
            .no_regressions(),
        gen,
        |(inp, huge): (PlanInput, bool)| try_plan_create(&inp, huge),
    );
    report.assert_passed();
}

#[derive(Clone, Copy, Default)]
struct Sum128Body(u128);

fn read_u32(bytes: &[u8], at: usize) -> u32 {
    let mut a = [0u8; 4];
    a.copy_from_slice(&bytes[at..at + 4]);
    u32::from_le_bytes(a)
}

fn read_u64(bytes: &[u8], at: usize) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&bytes[at..at + 8]);
    u64::from_le_bytes(a)
}

fn read_u128(bytes: &[u8], at: usize) -> u128 {
    let mut a = [0u8; 16];
    a.copy_from_slice(&bytes[at..at + 16]);
    u128::from_le_bytes(a)
}

fn fnv128(header: &[u8]) -> u128 {
    let mut h = 0xcbf2_9ce4_8422_2325u128;
    for &b in &header[0..48] {
        h = (h ^ u128::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    for &b in &header[64..80] {
        h = (h ^ u128::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

#[derive(Clone, Copy, Default)]
struct FullBlockFormat;

impl Format for FullBlockFormat {
    const TAG: u64 = 0x4655_4C4C_424C_4B01;
    const HEADER: usize = 4096;
    const SUM_BITS: u32 = 128;
    type Body = Sum128Body;

    fn body_add(body: &mut Self::Body, bytes: &[u8]) {
        for &b in bytes {
            body.0 = body
                .0
                .wrapping_mul(0x0100_0000_01b3)
                .wrapping_add(u128::from(b) + 1);
        }
    }
    fn size(h: &[u8]) -> u32 {
        read_u32(h, 0)
    }
    fn op(h: &[u8]) -> u64 {
        read_u64(h, 8)
    }
    fn parent(h: &[u8]) -> u128 {
        read_u128(h, 16)
    }
    fn log(h: &[u8]) -> u64 {
        read_u64(h, 32)
    }
    fn sum(h: &[u8]) -> u128 {
        read_u128(h, 48)
    }
    fn header_holds(h: &[u8]) -> bool {
        Self::sum(h) == fnv128(h)
    }
    fn body_holds(h: &[u8], body: &Self::Body) -> bool {
        read_u128(h, 64) == body.0
    }
    fn seal(h: &mut [u8], body: &Self::Body, op: u64, parent: u128, log: u64) {
        h[8..16].copy_from_slice(&op.to_le_bytes());
        h[16..32].copy_from_slice(&parent.to_le_bytes());
        h[32..40].copy_from_slice(&log.to_le_bytes());
        h[64..80].copy_from_slice(&body.0.to_le_bytes());
        let sum = fnv128(h);
        h[48..64].copy_from_slice(&sum.to_le_bytes());
    }
}

#[derive(Clone, Copy, Default)]
struct Odd65Format;

impl Format for Odd65Format {
    const TAG: u64 = 0x4F44_4436_3542_4954;
    const HEADER: usize = 80;
    const SUM_BITS: u32 = 65;
    type Body = Sum128Body;

    fn body_add(body: &mut Self::Body, bytes: &[u8]) {
        FullBlockFormat::body_add(body, bytes);
    }
    fn size(h: &[u8]) -> u32 {
        FullBlockFormat::size(h)
    }
    fn op(h: &[u8]) -> u64 {
        FullBlockFormat::op(h)
    }
    fn parent(h: &[u8]) -> u128 {
        FullBlockFormat::parent(h) & ((1u128 << 65) - 1)
    }
    fn log(h: &[u8]) -> u64 {
        FullBlockFormat::log(h)
    }
    fn sum(h: &[u8]) -> u128 {
        FullBlockFormat::sum(h) & ((1u128 << 65) - 1)
    }
    fn header_holds(h: &[u8]) -> bool {
        Self::sum(h) == (fnv128(h) & ((1u128 << 65) - 1))
    }
    fn body_holds(h: &[u8], body: &Self::Body) -> bool {
        FullBlockFormat::body_holds(h, body)
    }
    fn seal(h: &mut [u8], body: &Self::Body, op: u64, parent: u128, log: u64) {
        let mask = (1u128 << 65) - 1;
        h[8..16].copy_from_slice(&op.to_le_bytes());
        h[16..32].copy_from_slice(&(parent & mask).to_le_bytes());
        h[32..40].copy_from_slice(&log.to_le_bytes());
        h[64..80].copy_from_slice(&body.0.to_le_bytes());
        let sum = fnv128(h) & mask;
        h[48..64].copy_from_slice(&sum.to_le_bytes());
    }
}

fn check_custom_format<F: Format>(
    count: u8,
    crash: bool,
    extra: u32,
    reset_at: Option<(u64, u128)>,
) -> Result<(), String> {
    let class = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK))
        .with_chunks(3)
        .with_entries(16);
    let sizes = WalSizes::new(6 * u64::from(BLOCK), 6).with_class(class);
    let base = Limits::BASE
        .with_small_buffer_size(1024)
        .with_aligned_buffers(8)
        .with_aligned_buffer_size(EXTENT)
        .with_block_size(BLOCK);
    let mut rig = WalRig::<F>::built(base, sizes, 7, 512);
    let ev = rig.create("/pool");
    if !ev.contains(&Event::Ready) {
        return Err(format!("create failed: {ev:?}"));
    }
    let log = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 1), "add");
    discard(rig.settle());
    let base_op = if let Some((after, parent)) = reset_at {
        let too_wide = rig
            .logs
            .reset(&mut rig.io, &mut rig.x, log, after, 1u128 << 65);
        if too_wide != Err(Refused::Range) {
            return Err(format!("expected Range for wide parent, got {too_wide:?}"));
        }
        must(
            rig.logs.reset(&mut rig.io, &mut rig.x, log, after, parent),
            "reset",
        );
        discard(rig.settle());
        after
    } else {
        0
    };
    for i in 1..=count {
        let sz = u32::try_from(F::HEADER).unwrap_or(BLOCK) + extra * 100;
        let len = sz.div_ceil(BLOCK) * BLOCK;
        let ext = take_some(rig.x.take(), "ext");
        let buf = &mut rig.io.buf(ext.buf())[..len as usize];
        buf.fill(i);
        buf[0..4].copy_from_slice(&sz.to_le_bytes());
        let spans = [Span::Extent {
            extent: ext,
            at: 0,
            len,
        }];
        let op = must(
            rig.logs.append(&mut rig.io, &mut rig.x, log, &spans),
            "append",
        );
        if op != base_op + u64::from(i) {
            return Err(format!("expected op {}, got {op}", base_op + u64::from(i)));
        }
        release_ext(&mut rig.x, ext);
        discard(rig.settle());
    }
    if crash {
        rig.power_loss();
    } else {
        must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
        discard(rig.settle());
    }
    let oev = rig.open("/pool", Policy::Report);
    if !oev.contains(&Event::Ready) {
        return Err(format!("reopen failed: {oev:?}"));
    }
    let (_, rep) = opened_logs(&oev)[0];
    if rep.first() != base_op + 1 || rep.prefix() != base_op + u64::from(count) {
        return Err(format!("unexpected report {rep:?}"));
    }
    Ok(())
}

#[test]
fn custom_formats_round_trip_across_reopen() {
    let gen = (
        gens::bool(),
        gens::int(1u8..=4),
        gens::bool(),
        gens::int(0u32..=5),
    );
    let report = check(
        &Config::default()
            .name("wal_custom_formats")
            .seed(29)
            .tests(40)
            .no_regressions(),
        gen,
        |(full_block, count, crash, extra): (bool, u8, bool, u32)| {
            if full_block {
                check_custom_format::<FullBlockFormat>(count, crash, extra, None)
            } else {
                check_custom_format::<Odd65Format>(
                    count,
                    crash,
                    extra,
                    Some((5, (1u128 << 64) | 0x1234)),
                )
            }
        },
    );
    report.assert_passed();
}
