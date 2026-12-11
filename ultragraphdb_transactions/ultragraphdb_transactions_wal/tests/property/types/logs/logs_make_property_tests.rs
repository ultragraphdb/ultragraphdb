// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Every plan the set accepts keeps its offsets signed and makes a pool;
//! and a making or an opening that fails, a fault placed on one of its
//! operations, leaves nothing in flight and can be tried again at once.

use crate::utils_test::must::must;
use crate::utils_test::set_draw::{cases, flag, ignore, int, int32, pick};
use crate::utils_test::set_rig::{BLOCK, Rig, rig_of};
use hegel::TestCase;
use hegel::generators as gs;
use longshore_common::io::extents::Extents;
use longshore_common::io::{Completions, Io, Limits};
use longshore_common::sim::{DiskConfig, Faults, PlacedFault, SimIo};
use ultragraphdb_tool_bdd::TestResult;
use ultragraphdb_transactions_wal::{
    Event, LogClass, Logs, Plain, Policy, WalConfig, WalError, WalSizes,
};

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
fn plan_and_create(inp: &PlanInput, huge: bool) -> TestResult {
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
        return Ok(());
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
        create_planned(limits, &config)?;
    }
    Ok(())
}

/// Make a pool of `config` on a fresh disk: it is made.
fn create_planned(limits: Limits, config: &WalConfig) -> TestResult {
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
    must(logs.create(&mut io, &mut x, "/pool"), "create")?;
    let mut out = Completions::new(64);
    let mut events = Vec::new();
    for _ in 0..20_000 {
        must(io.tick(false, &mut out), "tick")?;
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
    Ok(())
}

/// Sizes drawn, their buffers of 2 GiB one time in five: a plan made of
/// them keeps its offsets signed and makes a pool.
#[hegel::test(cases(150))]
fn planned_configs_create_cleanly(tc: TestCase) {
    let inp = plan_input(&tc);
    let huge = tc.draw(gs::weighted_booleans(0.2));
    assert_eq!(plan_and_create(&inp, huge), Ok(()));
}

const FAULTS: [PlacedFault; 9] = [
    PlacedFault::Fail,
    PlacedFault::FailAfter,
    PlacedFault::ShortWrite,
    PlacedFault::TornReported,
    PlacedFault::TornSilent,
    PlacedFault::LostReported,
    PlacedFault::LostSilent,
    PlacedFault::MisdirectedWrite,
    PlacedFault::MisdirectedRead,
];

/// Turn until the set is ready or has failed; the failure, if it did.
fn outcome(rig: &mut Rig) -> TestResult<Option<WalError>> {
    for _ in 0..5000 {
        let _: bool = rig.step_once(true)?;
        for e in core::mem::take(&mut rig.events) {
            match e {
                Event::Failed(err) => return Ok(Some(err)),
                Event::Ready => return Ok(None),
                Event::Closed
                | Event::Poisoned(_)
                | Event::Added { .. }
                | Event::Removed { .. }
                | Event::Landed { .. }
                | Event::Flushed { .. }
                | Event::Truncated { .. }
                | Event::Trimmed { .. }
                | Event::Reset { .. }
                | Event::RecordSet { .. }
                | Event::Read { .. }
                | Event::Dropped { .. }
                | Event::Repaired { .. }
                | Event::Opened { .. }
                | Event::Unreadable { .. } => {}
            }
        }
    }
    Ok(None)
}

/// A failed making or opening has nothing left in flight, and the set
/// takes the same call again at once and gets to `Ready`.
fn retried(rig: &mut Rig, again: impl FnOnce(&mut Rig) -> TestResult<Vec<Event>>) -> TestResult {
    assert_eq!(
        rig.io.outstanding(),
        0,
        "a failure left operations in flight"
    );
    let events = again(rig)?;
    assert!(events.contains(&Event::Ready), "a retry: {events:?}");
    Ok(())
}

/// A pool with three entries and a bit of its table flipped, closed, then
/// opened with `fault` on the `ahead`-th operation of the opening.
fn failed_open(rig: &mut Rig, ahead: u64, fault: PlacedFault, policy: Policy) -> TestResult {
    assert!(rig.create("/pool")?.contains(&Event::Ready));
    let log = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 1), "add")?;
    let _: Vec<Event> = rig.settle()?;
    for tag in 1u8..=3 {
        let _: Option<u64> = rig.append(log, 200, tag)?;
    }
    let _: Vec<Event> = rig.settle()?;
    ignore(rig.corrupt_bit("/pool", u64::from(BLOCK) + 64, 0));
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close")?;
    let _: Vec<Event> = rig.settle()?;
    rig.place_fault(rig.submitted() + ahead, fault);
    must(
        rig.logs.open(&mut rig.io, &mut rig.x, "/pool", policy),
        "open",
    )?;
    if outcome(rig)?.is_some() {
        retried(rig, |r| r.open("/pool", policy))?;
    }
    Ok(())
}

/// A pool made with `fault` on the `ahead`-th operation of the making.
fn failed_create(rig: &mut Rig, ahead: u64, fault: PlacedFault) -> TestResult {
    rig.place_fault(rig.submitted() + ahead, fault);
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create")?;
    if outcome(rig)?.is_some() {
        retried(rig, |r| r.create("/pool2"))?;
    }
    Ok(())
}

/// Any fault of the disk's, on any of the first operations of a making
/// or of an opening under either policy.
#[hegel::test(cases(200))]
fn failed_create_or_open_drains_cleanly_for_immediate_retry(tc: TestCase) {
    assert_eq!(failed_create_or_open(&tc), Ok(()));
}

/// The case of [`failed_create_or_open_drains_cleanly_for_immediate_retry`]:
/// what cannot go on fails it.
fn failed_create_or_open(tc: &TestCase) -> TestResult {
    let mut rig = rig_of(int(tc, 1, 1000), 6, 512)?;
    let ahead = int(tc, 1, 48);
    let fault = pick(tc, &FAULTS);
    if flag(tc) {
        let policy = if flag(tc) {
            Policy::Alone
        } else {
            Policy::Report
        };
        failed_open(&mut rig, ahead, fault, policy)
    } else {
        failed_create(&mut rig, ahead, fault)
    }
}
