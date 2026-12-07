// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Ephyra coverage-guided fuzzing of corrupt and resealed on-disk pool images,
//! verifying clean opening (`Report` and `Alone`), post-open read integrity,
//! hold resolution, appends, records, and persistence across a second open.

use crate::rig::{append_plain, discard, opened_logs, read_plain, take_some, Shape, WalRig, BLOCK};
use ephyra::loops::{self, Fifo};
use ephyra::{gens, signature, Config, Run};
use longshore_file::check::must;
use longshore_wal::{raw, Event, LogClass, Policy};

type ExpectedLog = (u32, u64, Option<Vec<u8>>);

#[derive(Clone, Debug, ephyra::Arbitrary)]
enum PoolEdit {
    FlipBit {
        #[ephyra(gen = gens::int(0u64..=63))]
        block: u64,
        #[ephyra(gen = gens::int(0usize..=4095))]
        byte: usize,
        #[ephyra(gen = gens::int(0u8..=7))]
        bit: u8,
        reseal: bool,
    },
    MutateTableField {
        copy: bool,
        #[ephyra(gen = gens::int(0usize..=14))]
        field_kind: usize,
        #[ephyra(gen = gens::pick_from(vec![
            0u64, 1, 2, 5, 10, 16, 64,
            (1u64 << 63) - 1, 1u64 << 63,
            u64::MAX - 2, u64::MAX - 1, u64::MAX,
        ]))]
        val: u64,
        reseal: bool,
    },
    MutateRecordField {
        copy: bool,
        slot0: bool,
        is_born: bool,
        #[ephyra(gen = gens::pick_from(vec![
            0u64, 1, 2, 10,
            (1u64 << 63) - 1, 1u64 << 63,
            u64::MAX - 2, u64::MAX - 1, u64::MAX,
        ]))]
        val: u64,
        reseal: bool,
    },
    ShareChunk {
        copy: bool,
        chunk_idx: u8,
    },
    DuplicateIdentity {
        copy: bool,
    },
    BumpTargetPastEntries {
        copy: bool,
        #[ephyra(gen = gens::int(5u64..=12))]
        extra_ops: u64,
    },
    EmptyLogMismatchedSum {
        copy: bool,
    },
}

#[derive(Clone, Debug, ephyra::Arbitrary)]
struct CorruptCase {
    alone: bool,
    #[ephyra(gen = gens::int(0u8..=3))]
    ops_log0: u8,
    #[ephyra(gen = gens::int(0u8..=2))]
    ops_log1: u8,
    #[ephyra(gen = gens::vec(ephyra::any::<PoolEdit>()).len(1..=4))]
    edits: Vec<PoolEdit>,
    do_record: bool,
    do_trim: bool,
}

struct Layout {
    table: [Option<u64>; 2],
    record: [[Option<u64>; 2]; 2],
    e0: usize,
    e1: usize,
}

fn read_u32(bytes: &[u8], at: usize) -> u32 {
    let mut a = [0u8; 4];
    a.copy_from_slice(&bytes[at..at + 4]);
    u32::from_le_bytes(a)
}

fn find_layout(rig: &WalRig) -> Layout {
    let mut table = [None; 2];
    let mut record = [[None; 2]; 2];
    for b in 0..rig.pool_blocks {
        match raw::part_at(&rig.config, b) {
            Some(raw::Part::Table(c, 0)) if (c as usize) < 2 => table[c as usize] = Some(b),
            Some(raw::Part::Record(c, s)) if (c as usize) < 2 && (s as usize) < 2 => {
                record[c as usize][s as usize] = Some(b);
            }
            Some(
                raw::Part::Header(_)
                | raw::Part::Table(_, _)
                | raw::Part::Record(_, _)
                | raw::Part::Chunk(_)
                | _,
            )
            | None => {}
        }
    }
    let e0 = raw::TABLE_EDGES.0;
    let e1 = e0 + take_some(raw::entry_len(3), "entry_len");
    Layout {
        table,
        record,
        e0,
        e1,
    }
}

fn apply_table_field(data: &mut [u8], e0: usize, field_kind: usize, val: u64) {
    let v32 = (val as u32).to_le_bytes();
    let v64 = val.to_le_bytes();
    match field_kind {
        0 => data[8..16].copy_from_slice(&v64),
        1 => data[e0..e0 + 4].copy_from_slice(&v32),
        2 => data[e0 + 4..e0 + 8].copy_from_slice(&v32),
        3 => data[e0 + 8..e0 + 16].copy_from_slice(&v64),
        4 => data[e0 + 16..e0 + 24].copy_from_slice(&v64),
        5 => data[e0 + 24..e0 + 32].copy_from_slice(&v64),
        6 => data[e0 + 32..e0 + 40].copy_from_slice(&v64),
        7 => data[e0 + 48..e0 + 56].copy_from_slice(&v64),
        8 => data[e0 + 56..e0 + 64].copy_from_slice(&v64),
        9 => data[e0 + 72..e0 + 80].copy_from_slice(&v64),
        10 => data[e0 + 80..e0 + 88].copy_from_slice(&v64),
        11 => data[e0 + 96..e0 + 100].copy_from_slice(&v32),
        12 => data[e0 + 116..e0 + 120].copy_from_slice(&v32),
        13 => data[e0 + 120..e0 + 128].copy_from_slice(&v64),
        _ => data[e0 + 108..e0 + 112].copy_from_slice(&v32),
    }
}

fn rewrite_table(rig: &mut WalRig, layout: &Layout, copy: bool, f: impl FnOnce(&mut [u8])) {
    if let Some(b) = layout.table[usize::from(copy)] {
        let mut data = rig.read_raw_block("/pool", b);
        f(&mut data);
        raw::reseal(&mut data);
        rig.write_raw_block("/pool", b, &data);
    }
}

fn rewrite_block(rig: &mut WalRig, block: u64, reseal: bool, f: impl FnOnce(&mut [u8])) {
    let mut data = rig.read_raw_block("/pool", block);
    f(&mut data);
    if reseal {
        raw::reseal(&mut data);
    }
    rig.write_raw_block("/pool", block, &data);
}

fn apply_edit(rig: &mut WalRig, layout: &Layout, edit: &PoolEdit) {
    match *edit {
        PoolEdit::FlipBit {
            block,
            byte,
            bit,
            reseal,
        } => {
            let b = block % rig.pool_blocks;
            rewrite_block(rig, b, reseal, |d| {
                d[byte % (BLOCK as usize)] ^= 1 << (bit & 7);
            });
        }
        PoolEdit::MutateTableField {
            copy,
            field_kind,
            val,
            reseal,
        } => {
            if let Some(b) = layout.table[usize::from(copy)] {
                rewrite_block(rig, b, reseal, |d| {
                    apply_table_field(d, layout.e0, field_kind, val);
                });
            }
        }
        PoolEdit::MutateRecordField {
            copy,
            slot0,
            is_born,
            val,
            reseal,
        } => {
            if let Some(b) = layout.record[usize::from(copy)][usize::from(!slot0)] {
                let off = if is_born { 24 } else { 8 };
                rewrite_block(rig, b, reseal, |d| {
                    d[off..off + 8].copy_from_slice(&val.to_le_bytes());
                });
            }
        }
        PoolEdit::ShareChunk { copy, chunk_idx } => rewrite_table(rig, layout, copy, |data| {
            apply_share_chunk(data, layout, chunk_idx);
        }),
        PoolEdit::DuplicateIdentity { copy } => rewrite_table(rig, layout, copy, |data| {
            let mut id0 = [0u8; 8];
            id0.copy_from_slice(&data[layout.e0 + 8..layout.e0 + 16]);
            data[layout.e1 + 8..layout.e1 + 16].copy_from_slice(&id0);
        }),
        PoolEdit::BumpTargetPastEntries { copy, extra_ops } => {
            rewrite_table(rig, layout, copy, |data| {
                apply_bump_target(data, layout.e0, extra_ops);
            });
        }
        PoolEdit::EmptyLogMismatchedSum { copy } => rewrite_table(rig, layout, copy, |data| {
            if read_u32(data, layout.e0 + 4) == 0 {
                data[layout.e0 + 80..layout.e0 + 88].copy_from_slice(&0xdead_beefu64.to_le_bytes());
            }
        }),
    }
}

fn apply_share_chunk(data: &mut [u8], layout: &Layout, chunk_idx: u8) {
    let (l0, l1) = (read_u32(data, layout.e0 + 4), read_u32(data, layout.e1 + 4));
    if l0 > 0 && l1 > 0 {
        let ch0 = read_u32(data, layout.e0 + 128);
        let ch = if chunk_idx.is_multiple_of(2) {
            ch0
        } else {
            u32::from(chunk_idx % 6)
        };
        data[layout.e1 + 128..layout.e1 + 132].copy_from_slice(&ch.to_le_bytes());
    }
}

fn apply_bump_target(data: &mut [u8], e0: usize, extra_ops: u64) {
    if read_u32(data, e0 + 4) > 0 {
        data[e0 + 72..e0 + 80].copy_from_slice(&extra_ops.to_le_bytes());
        data[e0 + 48..e0 + 56].copy_from_slice(&extra_ops.to_le_bytes());
        let off6 = 6u32.to_le_bytes();
        data[e0 + 104..e0 + 108].copy_from_slice(&off6);
        data[e0 + 112..e0 + 116].copy_from_slice(&off6);
    }
}

fn build_populated_pool(case: &CorruptCase) -> WalRig {
    let class = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK))
        .with_chunks(3)
        .with_entries(4);
    let mut rig = WalRig::with_shape(&Shape {
        seed: 1,
        classes: &[class],
        chunk_blocks: 8,
        chunks: 6,
        sector: 4096,
        writes: 4,
        reads: 2,
        durable_writes: false,
    });
    assert!(rig.create("/pool").contains(&Event::Ready));
    let log0 = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 11), "add 0");
    let log1 = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 22), "add 1");
    discard(rig.settle());
    for i in 1..=case.ops_log0 {
        discard(append_plain(&mut rig, log0, 200, i));
        discard(rig.settle());
    }
    for i in 1..=case.ops_log1 {
        discard(append_plain(&mut rig, log1, 200, 100 + i));
        discard(rig.settle());
    }
    discard(rig.logs.set_record(&mut rig.io, &mut rig.x, log0, b"init"));
    discard(rig.settle());
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    discard(rig.settle());
    rig
}

fn check_corrupt_case(case: &CorruptCase) -> Result<(), String> {
    let mut rig = build_populated_pool(case);
    let layout = find_layout(&rig);
    for edit in &case.edits {
        apply_edit(&mut rig, &layout, edit);
    }
    let policy = if case.alone {
        Policy::Alone
    } else {
        Policy::Report
    };
    let ev = rig.open("/pool", policy);
    if ev.iter().any(|e| matches!(e, Event::Failed(_))) {
        return Ok(());
    }
    if !ev.contains(&Event::Ready) {
        return Err(format!("open neither Ready nor Failed: {ev:?}"));
    }
    let expected = exercise_opened_logs(&mut rig, &ev, case)?;
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close 2");
    let cev = rig.settle();
    assert!(cev.contains(&Event::Closed));
    verify_second_open(&mut rig, &expected)
}

fn exercise_opened_logs(
    rig: &mut WalRig,
    ev: &[Event],
    case: &CorruptCase,
) -> Result<Vec<ExpectedLog>, String> {
    let mut expected = Vec::new();
    for (log, rep) in opened_logs(ev) {
        let mut seen_id = None;
        for op in rep.first()..=rep.prefix() {
            let (_, h_op, h_log, _, _) = read_plain(rig, log, op)
                .map_err(|e| format!("reported prefix op {op} failed read: {e:?}"))?;
            if h_op != op {
                signature("corrupt_open_read_wrong_op");
                return Err(format!("read({op}) returned op={h_op}"));
            }
            if let Some(prev) = seen_id {
                if h_log != prev {
                    signature("corrupt_open_inconsistent_log_id");
                    return Err(format!("read({op}) log={h_log} != {prev}"));
                }
            } else {
                seen_id = Some(h_log);
            }
        }
        if rep.held() {
            must(
                rig.logs
                    .truncate(&mut rig.io, &mut rig.x, log, rep.prefix()),
                "truncate held",
            );
            discard(rig.settle());
        }
        if case.do_trim && rep.prefix() >= rep.first() {
            discard(rig.logs.trim(&mut rig.io, &mut rig.x, log, rep.first()));
            discard(rig.settle());
        }
        let mut rec_set = None;
        if case.do_record
            && rig
                .logs
                .set_record(&mut rig.io, &mut rig.x, log, b"after-open")
                .is_ok()
        {
            let rev = rig.settle();
            if rev.contains(&Event::RecordSet { log }) {
                rec_set = Some(b"after-open".to_vec());
            }
        }
        if let Some(op) = append_plain(rig, log, 200, 0xAB) {
            let aev = rig.settle();
            if aev
                .iter()
                .any(|e| matches!(*e, Event::Flushed { log: l, op: o } if l == log && o >= op))
            {
                expected.push((log.slot(), op, rec_set));
                continue;
            }
        }
        if rec_set.is_some() {
            expected.push((log.slot(), rep.prefix(), rec_set));
        }
    }
    Ok(expected)
}

fn verify_second_open(rig: &mut WalRig, expected: &[ExpectedLog]) -> Result<(), String> {
    let ev2 = rig.open("/pool", Policy::Report);
    if !ev2.contains(&Event::Ready) {
        signature("second_open_failed");
        return Err(format!("second open failed: {ev2:?}"));
    }
    let opened2 = opened_logs(&ev2);
    for (slot, want_op, want_rec) in expected {
        let Some((log2, rep2)) = opened2.iter().find(|(l, _)| l.slot() == *slot) else {
            signature("second_open_lost_log");
            return Err(format!("slot {slot} vanished on second open: {ev2:?}"));
        };
        if rep2.prefix() < *want_op {
            signature("second_open_rolled_back_flushed");
            return Err(format!(
                "slot {slot} prefix={} < flushed {want_op}",
                rep2.prefix()
            ));
        }
        if let Some(ref rec) = want_rec {
            let got = rig.logs.record(*log2);
            if got != Ok(rec.as_slice()) {
                signature("second_open_lost_record");
                return Err(format!("slot {slot} record {got:?} != Ok({rec:?})"));
            }
        }
    }
    Ok(())
}

#[test]
fn corrupt_resealed_pools_open_and_persist_cleanly() {
    let config = Config::default()
        .name("wal_corrupt_pool_open")
        .seed(2026)
        .no_regressions();
    let gen = ephyra::any::<CorruptCase>();
    let mut run = Run::new(&config, gen, |case: CorruptCase| check_corrupt_case(&case));
    let mut pool = Fifo::new();
    loops::fuzz(&mut run, &mut pool, 150);
    let report = run.finish();
    report.assert_passed();
}
