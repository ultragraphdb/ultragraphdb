// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Ephyra properties for disk fault injection: failed `create`/`open` draining
//! and immediate retries, `Open::Settle`/`Heal` error fidelity, repair
//! durability after failed syncs, and probabilistic `SimDisk` chaos.

use crate::rig::{
    append_plain, discard, make_plain_entry, make_sealed_plain_entry, opened_logs, release_ext,
    Shape, WalRig, BLOCK,
};
use ephyra::prelude::*;
use ephyra::{gens, signature, Config};
use longshore_common::io::Io;
use longshore_common::sim::{DiskFaults, PlacedFault};
use longshore_file::check::must;
use longshore_file::Span;
use longshore_wal::{Event, Format, Log, LogClass, Plain, Policy, WalError};

#[derive(Clone, Debug, ephyra::Arbitrary)]
enum FaultChoice {
    Fail,
    FailAfter,
    ShortWrite,
    TornReported,
    TornSilent,
    LostReported,
    LostSilent,
    MisdirectedWrite,
    MisdirectedRead,
}

impl FaultChoice {
    fn to_placed(&self) -> PlacedFault {
        match self {
            FaultChoice::Fail => PlacedFault::Fail,
            FaultChoice::FailAfter => PlacedFault::FailAfter,
            FaultChoice::ShortWrite => PlacedFault::ShortWrite,
            FaultChoice::TornReported => PlacedFault::TornReported,
            FaultChoice::TornSilent => PlacedFault::TornSilent,
            FaultChoice::LostReported => PlacedFault::LostReported,
            FaultChoice::LostSilent => PlacedFault::LostSilent,
            FaultChoice::MisdirectedWrite => PlacedFault::MisdirectedWrite,
            FaultChoice::MisdirectedRead => PlacedFault::MisdirectedRead,
        }
    }
}

fn step_until_set_outcome(rig: &mut WalRig) -> (Option<WalError>, bool) {
    let mut failed = None;
    let mut ready = false;
    for _ in 0..5000 {
        discard(rig.step_once(true));
        while let Some(e) = rig.events.pop() {
            match e {
                Event::Failed(err) => failed = Some(err),
                Event::Ready => ready = true,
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
        if failed.is_some() || ready {
            break;
        }
    }
    (failed, ready)
}

fn check_failed_open_retry(
    rig: &mut WalRig,
    ahead: u64,
    fault: &FaultChoice,
    alone: bool,
) -> Result<(), String> {
    let ev = rig.create("/pool");
    assert!(ev.contains(&Event::Ready));
    let log = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 1), "add");
    discard(rig.settle());
    for tag in 1u8..=3 {
        discard(append_plain(rig, log, 200, tag));
    }
    discard(rig.settle());
    discard(rig.corrupt_bit("/pool", u64::from(BLOCK) + 64, 0));
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    discard(rig.settle());

    rig.place_fault(rig.submitted() + ahead, fault.to_placed());
    let policy = if alone { Policy::Alone } else { Policy::Report };
    must(
        rig.logs.open(&mut rig.io, &mut rig.x, "/pool", policy),
        "open",
    );
    let (failed, _) = step_until_set_outcome(rig);
    if failed.is_some() {
        if rig.io.outstanding() > 0 {
            signature("open_failed_with_io_in_flight");
            return Err(format!("{} ops still in flight", rig.io.outstanding()));
        }
        rig.logs
            .open(&mut rig.io, &mut rig.x, "/pool", policy)
            .map_err(|r| format!("immediate retry refused: {r:?}"))?;
        let ev2 = rig.settle();
        if !ev2.contains(&Event::Ready) {
            signature("immediate_open_retry_failed");
            return Err(format!("retry did not reach Ready: {ev2:?}"));
        }
    }
    Ok(())
}

fn check_failed_create_retry(
    rig: &mut WalRig,
    ahead: u64,
    fault: &FaultChoice,
) -> Result<(), String> {
    rig.place_fault(rig.submitted() + ahead, fault.to_placed());
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    let (failed, _) = step_until_set_outcome(rig);
    if failed.is_some() {
        if rig.io.outstanding() > 0 {
            signature("create_failed_with_io_in_flight");
            return Err(format!("{} ops still in flight", rig.io.outstanding()));
        }
        rig.logs
            .create(&mut rig.io, &mut rig.x, "/pool2")
            .map_err(|r| format!("immediate create retry refused: {r:?}"))?;
        let ev2 = rig.settle();
        if !ev2.contains(&Event::Ready) {
            signature("immediate_create_retry_failed");
            return Err(format!("create retry did not reach Ready: {ev2:?}"));
        }
    }
    Ok(())
}

#[test]
fn failed_create_or_open_drains_cleanly_for_immediate_retry() {
    let gen = (
        gens::int(1u64..=1000),
        gens::bool(),
        gens::int(1u64..=24),
        ephyra::any::<FaultChoice>(),
        gens::bool(),
    );
    let report = check(
        &Config::default()
            .name("wal_failed_open_create_retry")
            .seed(41)
            .tests(160)
            .no_regressions(),
        gen,
        |(seed, fault_on_open, ahead, fault, alone): (u64, bool, u64, FaultChoice, bool)| {
            let class = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK))
                .with_chunks(3)
                .with_entries(32);
            let mut rig = WalRig::with_shape(&Shape {
                seed,
                classes: &[class],
                chunk_blocks: 6,
                chunks: 6,
                sector: 512,
                writes: 4,
                reads: 2,
                durable_writes: false,
            });
            if fault_on_open {
                check_failed_open_retry(&mut rig, ahead, &fault, alone)
            } else {
                check_failed_create_retry(&mut rig, ahead, &fault)
            }
        },
    );
    report.assert_passed();
}

#[test]
fn open_faults_resume_short_writes_and_preserve_file_errors() {
    let gen = (gens::int(1u64..=300), gens::int(1u64..=28), gens::bool());
    let report = check(
        &Config::default()
            .name("wal_open_fault_fidelity")
            .seed(43)
            .tests(120)
            .no_regressions(),
        gen,
        |(seed, ahead, short_write): (u64, u64, bool)| -> Result<(), String> {
            let class = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK))
                .with_chunks(3)
                .with_entries(32);
            let mut rig = WalRig::with_shape(&Shape {
                seed,
                classes: &[class],
                chunk_blocks: 8,
                chunks: 6,
                sector: 512,
                writes: 4,
                reads: 2,
                durable_writes: false,
            });
            discard(rig.create("/pool"));
            let log = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 7), "add");
            discard(rig.settle());
            for tag in 1u8..=3 {
                discard(append_plain(&mut rig, log, 200, tag));
            }
            discard(rig.settle());
            discard(append_plain(&mut rig, log, 200, 4));
            rig.step_no_drain(4);
            rig.power_loss();
            discard(rig.corrupt_bit("/pool", 64, 0));

            let fault = if short_write {
                PlacedFault::ShortWrite
            } else {
                PlacedFault::Fail
            };
            rig.place_fault(rig.submitted() + ahead, fault);
            let before = rig.io.inner().disk_fault_counters();
            let ev = rig.open("/pool", Policy::Report);
            let after = rig.io.inner().disk_fault_counters();
            if short_write
                && after.short_write() > before.short_write()
                && ev.contains(&Event::Ready)
            {
                // `Files` resumes partial writes to completion; closing and
                // reopening must still recover a clean, ready pool.
                must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
                discard(rig.settle());
                let ev2 = rig.open("/pool", Policy::Report);
                if !ev2.contains(&Event::Ready) {
                    signature("short_write_during_open_left_unopenable_pool");
                    return Err(format!("reopen after short-write open failed: {ev2:?}"));
                }
            }
            if !short_write
                && after.placed_fail() > before.placed_fail()
                && matches!(ev.last(), Some(Event::Failed(WalError::Short)))
            {
                signature("eio_write_during_open_reported_as_short");
                return Err("FileError during open misreported as WalError::Short".into());
            }
            Ok(())
        },
    );
    report.assert_passed();
}

fn setup_six_ops(seed: u64) -> (WalRig, longshore_wal::Log, Vec<u128>) {
    let class = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK))
        .with_chunks(3)
        .with_entries(32);
    let mut rig = WalRig::with_shape(&Shape {
        seed,
        classes: &[class],
        chunk_blocks: 8,
        chunks: 6,
        sector: 4096,
        writes: 4,
        reads: 2,
        durable_writes: false,
    });
    assert!(rig.create("/pool").contains(&Event::Ready));
    let log = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 42), "add");
    discard(rig.settle());
    let mut sums = vec![0u128];
    for op in 1u64..=6 {
        let (ext, len) = make_plain_entry(&mut rig, 200, op as u8);
        let spans = [Span::Extent {
            extent: ext,
            at: 0,
            len,
        }];
        let got = must(
            rig.logs.append(&mut rig.io, &mut rig.x, log, &spans),
            "append",
        );
        assert_eq!(got, op);
        sums.push(Plain::sum(&rig.io.buf(ext.buf())[..Plain::HEADER]));
        release_ext(&mut rig.x, ext);
        discard(rig.settle());
    }
    (rig, log, sums)
}

fn check_repair_durability(seed: u64) -> Result<(), String> {
    let (mut rig, log, sums) = setup_six_ops(seed);
    must(
        rig.corrupt_bit("/pool", 8 * u64::from(BLOCK) + 100, 1),
        "corrupt 5",
    );
    let (ext, len) = make_sealed_plain_entry(&mut rig, 200, 5, 5, sums[4], 42);
    let spans = [Span::Extent {
        extent: ext,
        at: 0,
        len,
    }];
    must(
        rig.logs.repair(&mut rig.io, &mut rig.x, log, &spans),
        "open repair",
    );
    release_ext(&mut rig.x, ext);
    rig.place_fault(rig.submitted() + 4, PlacedFault::Fail);
    let ev = rig.settle();
    if !ev.iter().any(|e| matches!(e, Event::Poisoned(_))) {
        return Ok(());
    }
    let before_close = rig.submitted();
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close poisoned");
    discard(rig.settle());
    if rig.writes_since(before_close) > 0 {
        signature("poisoned_close_submitted_writes");
        return Err("close() on poisoned set submitted disk writes".into());
    }
    must(
        rig.corrupt_bit("/pool", 7 * u64::from(BLOCK) + 100, 2),
        "corrupt 4",
    );
    let oev = rig.open("/pool", Policy::Report);
    let (log2, rep) = opened_logs(&oev)[0];
    assert!(rep.held() && rep.prefix() == 3);
    let (ext4, len4) = make_sealed_plain_entry(&mut rig, 200, 4, 4, sums[3], 42);
    let spans4 = [Span::Extent {
        extent: ext4,
        at: 0,
        len: len4,
    }];
    must(
        rig.logs.repair(&mut rig.io, &mut rig.x, log2, &spans4),
        "repair 4",
    );
    release_ext(&mut rig.x, ext4);
    let rev = rig.settle();
    assert!(rev.contains(&Event::Repaired {
        log: log2,
        prefix: 6
    }));
    rig.power_loss();
    let aev = rig.open("/pool", Policy::Report);
    let (_, rep_after) = opened_logs(&aev)[0];
    if rep_after.prefix() < 6 || rep_after.held() {
        signature("walk_sure_repair_data_loss");
        return Err(format!("op 5 lost after Repaired(6): {rep_after:?}"));
    }
    Ok(())
}

#[test]
fn held_log_repair_walk_rewrites_nondurable_entries_above_hold_prefix() {
    let report = check(
        &Config::default()
            .name("wal_walk_sure_repair_durability")
            .seed(47)
            .tests(25)
            .no_regressions(),
        gens::int(1u64..=100),
        check_repair_durability,
    );
    report.assert_passed();
}

#[derive(Clone, Debug, ephyra::Arbitrary)]
struct ChaosRun {
    #[ephyra(gen = gens::int(1u64..=100_000))]
    seed: u64,
    any_sectors: bool,
    #[ephyra(gen = gens::int(0u32..=120_000))]
    short_write_ppm: u32,
    #[ephyra(gen = gens::int(0u32..=80_000))]
    sync_fail_ppm: u32,
    #[ephyra(gen = gens::int(0u32..=80_000))]
    misdirect_ppm: u32,
    #[ephyra(gen = gens::int(0u32..=80_000))]
    torn_ppm: u32,
    #[ephyra(gen = gens::vec(gens::int(0u8..=11)).len(5..=30))]
    actions: Vec<u8>,
}

fn check_chaos_events(
    events: &[Event],
    poisoned: &mut bool,
    flushed_seen: &mut u64,
) -> Result<(), String> {
    for &e in events {
        match e {
            Event::Poisoned(_) => *poisoned = true,
            Event::Flushed { op, .. } => {
                if op == 0 {
                    signature("chaos_flushed_op_zero");
                    return Err("Event::Flushed emitted op=0".into());
                }
                if *poisoned {
                    signature("chaos_flushed_after_poisoned");
                    return Err("Event::Flushed arrived after Poisoned".into());
                }
                *flushed_seen = (*flushed_seen).max(op);
            }
            Event::Landed { op, .. } => {
                if op == 0 {
                    signature("chaos_landed_op_zero");
                    return Err("Event::Landed emitted op=0".into());
                }
            }
            Event::Added { .. }
            | Event::Truncated { .. }
            | Event::Trimmed { .. }
            | Event::Reset { .. }
            | Event::Removed { .. }
            | Event::RecordSet { .. }
            | Event::Repaired { .. }
                if *poisoned =>
            {
                signature("chaos_commit_event_after_poisoned");
                return Err(format!("commit event {e:?} arrived after Poisoned"));
            }
            Event::Ready
            | Event::Failed(_)
            | Event::Closed
            | Event::Added { .. }
            | Event::Removed { .. }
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
    Ok(())
}

fn run_chaos_step(
    rig: &mut WalRig,
    act: u8,
    log0: &mut Option<Log>,
    poisoned: &mut bool,
    flushed_seen: u64,
) -> Result<(), String> {
    match act {
        0..=3 => {
            if let Some(l) = *log0 {
                discard(append_plain(rig, l, 200, act));
            }
        }
        4 => discard(rig.step_once(true)),
        5 => {
            if let Some(l) = *log0 {
                discard(rig.logs.set_record(&mut rig.io, &mut rig.x, l, b"chaos"));
            }
        }
        6 => {
            if let Some(l) = *log0 {
                if let Ok(last) = rig.logs.last(l) {
                    if last > 0 {
                        discard(rig.logs.truncate(&mut rig.io, &mut rig.x, l, last - 1));
                    }
                }
            }
        }
        7 => {
            if let Some(l) = *log0 {
                if let (Ok(fl), Ok(bg)) = (rig.logs.flushed(l), rig.logs.beginning(l)) {
                    if fl >= bg {
                        discard(rig.logs.trim(&mut rig.io, &mut rig.x, l, bg));
                    }
                }
            }
        }
        8 => {
            if let Some(l) = *log0 {
                discard(
                    rig.logs
                        .reset(&mut rig.io, &mut rig.x, l, flushed_seen + 5, 0),
                );
            }
        }
        9 => {
            let before_close = rig.submitted();
            let was_poisoned = *poisoned;
            if rig.logs.close(&mut rig.io, &mut rig.x).is_ok() {
                let ev = rig.settle();
                if was_poisoned && rig.writes_since(before_close) > 0 {
                    signature("chaos_poisoned_close_submitted_write");
                    return Err("poisoned close submitted writes".into());
                }
                if ev.contains(&Event::Closed) {
                    *poisoned = false;
                    let oev = rig.open("/pool", Policy::Alone);
                    *log0 = oev
                        .contains(&Event::Ready)
                        .then(|| opened_logs(&oev).first().map(|(l, _)| *l))
                        .flatten();
                }
            }
        }
        _ => {
            rig.power_loss();
            *poisoned = false;
            let oev = rig.open("/pool", Policy::Report);
            *log0 = oev
                .contains(&Event::Ready)
                .then(|| opened_logs(&oev).first().map(|(l, _)| *l))
                .flatten();
        }
    }
    Ok(())
}

#[test]
fn simdisk_chaos_preserves_poison_and_event_invariants() {
    let report = check(
        &Config::default()
            .name("wal_simdisk_chaos")
            .seed(53)
            .tests(120)
            .no_regressions(),
        ephyra::any::<ChaosRun>(),
        |case: ChaosRun| -> Result<(), String> {
            let class = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK))
                .with_chunks(3)
                .with_entries(16);
            let mut rig = WalRig::with_shape(&Shape {
                seed: case.seed,
                classes: &[class],
                chunk_blocks: 6,
                chunks: 6,
                sector: 512,
                writes: 4,
                reads: 2,
                durable_writes: false,
            });
            assert!(rig.create("/pool").contains(&Event::Ready));
            let mut log0 = Some(must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 1), "add 0"));
            discard(rig.settle());
            let faults = DiskFaults::NONE
                .with_short_write(case.short_write_ppm)
                .with_sync_fail(case.sync_fail_ppm)
                .with_misdirected_write(case.misdirect_ppm)
                .with_torn_silent(case.torn_ppm)
                .with_any_sectors(case.any_sectors);
            rig.set_disk_faults(faults);
            let mut poisoned = false;
            let mut flushed_seen = 0u64;
            for &act in &case.actions {
                run_chaos_step(&mut rig, act, &mut log0, &mut poisoned, flushed_seen)?;
                let ev = rig.drain_events();
                check_chaos_events(&ev, &mut poisoned, &mut flushed_seen)?;
            }
            Ok(())
        },
    );
    report.assert_passed();
}
