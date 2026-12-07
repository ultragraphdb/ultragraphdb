// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Ephyra properties for API span validation (`BufId` bounds, stale extents,
//! multi-span header immutability on refusal) and non-power-of-two chunk rings.

use crate::rig::{
    append_plain, discard, make_plain_entry, read_plain, release_ext, take_some, Shape, WalRig,
    BLOCK,
};
use ephyra::prelude::*;
use ephyra::{gens, signature, Config};
use longshore_common::io::{BufId, Io};
use longshore_file::check::must;
use longshore_file::Span;
use longshore_wal::{Event, Format, LogClass, Plain, Refused};

#[derive(Clone, Debug, ephyra::Arbitrary)]
enum BadSpanCase {
    OutOfRangePageBuf {
        #[ephyra(gen = gens::pick_from(vec![100u32, 1000, u32::MAX]))]
        raw_id: u32,
        sealed: bool,
    },
    SecondSpanOutOfBounds {
        #[ephyra(gen = gens::int(1u32..=4))]
        extra_blocks: u32,
    },
    StaleExtentZeroed,
    RepairOutOfRangePageBuf {
        #[ephyra(gen = gens::pick_from(vec![100u32, 1000, u32::MAX]))]
        raw_id: u32,
    },
}

fn check_bad_span(case: &BadSpanCase) -> Result<(), String> {
    let class = LogClass::new(2, 4 * BLOCK, 16 * u64::from(BLOCK))
        .with_chunks(3)
        .with_entries(32);
    let mut rig = WalRig::with_shape(&Shape {
        seed: 1,
        classes: &[class],
        chunk_blocks: 8,
        chunks: 6,
        sector: 512,
        writes: 4,
        reads: 2,
        durable_writes: false,
    });
    let ev = rig.create("/pool");
    if !ev.contains(&Event::Ready) {
        return Err(format!("create failed: {ev:?}"));
    }
    let log = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 9), "add");
    discard(rig.settle());
    match *case {
        BadSpanCase::OutOfRangePageBuf { raw_id, sealed } => {
            let span = [Span::Page {
                page: BufId::new(raw_id),
                off: 0,
                len: BLOCK,
            }];
            let res = if sealed {
                rig.logs.append_sealed(&mut rig.io, &mut rig.x, log, &span)
            } else {
                rig.logs.append(&mut rig.io, &mut rig.x, log, &span)
            };
            if res.is_ok() {
                return Err("out-of-range BufId was accepted".into());
            }
        }
        BadSpanCase::SecondSpanOutOfBounds { extra_blocks } => {
            check_oob_second_span(&mut rig, log, extra_blocks)?;
        }
        BadSpanCase::StaleExtentZeroed => check_stale_zeroed_extent(&mut rig, log)?,
        BadSpanCase::RepairOutOfRangePageBuf { raw_id } => {
            discard(append_plain(&mut rig, log, 200, 1));
            discard(rig.settle());
            let span = [Span::Page {
                page: BufId::new(raw_id),
                off: 0,
                len: BLOCK,
            }];
            if rig.logs.repair(&mut rig.io, &mut rig.x, log, &span).is_ok() {
                return Err("repair with out-of-range BufId was accepted".into());
            }
        }
    }
    Ok(())
}

fn check_stale_zeroed_extent(rig: &mut WalRig, log: longshore_wal::Log) -> Result<(), String> {
    let (ext, len) = make_plain_entry(rig, 200, 0x33);
    let buf_id = ext.buf();
    release_ext(&mut rig.x, ext);
    rig.io.buf(buf_id)[..Plain::HEADER].fill(0);
    let spans = [Span::Extent {
        extent: ext,
        at: 0,
        len,
    }];
    let res = rig.logs.append(&mut rig.io, &mut rig.x, log, &spans);
    if res != Err(Refused::Extent) {
        signature("stale_zeroed_extent_wrong_refusal");
        return Err(format!("expected Refused::Extent, got {res:?}"));
    }
    Ok(())
}

fn check_oob_second_span(
    rig: &mut WalRig,
    log: longshore_wal::Log,
    extra_blocks: u32,
) -> Result<(), String> {
    let (ext1, _) = make_plain_entry(rig, 2 * BLOCK, 0x55);
    let ext2 = take_some(rig.x.take(), "ext2");
    let buf_len = rig.limits.aligned_buffer_size();
    let spans = [
        Span::Extent {
            extent: ext1,
            at: 0,
            len: BLOCK,
        },
        Span::Extent {
            extent: ext2,
            at: buf_len,
            len: extra_blocks.min(1) * BLOCK,
        },
    ];
    let before = rig.io.buf(ext1.buf())[..Plain::HEADER].to_vec();
    let res = rig.logs.append(&mut rig.io, &mut rig.x, log, &spans);
    let after = rig.io.buf(ext1.buf())[..Plain::HEADER].to_vec();
    release_ext(&mut rig.x, ext1);
    release_ext(&mut rig.x, ext2);
    if res.is_ok() {
        return Err("OOB second span was accepted".into());
    }
    if after != before {
        signature("refused_oob_second_span_mutated_header");
        return Err("refused append with OOB second span mutated caller header".into());
    }
    Ok(())
}

#[test]
fn bad_spans_never_panic_or_mutate_header() {
    let report = check(
        &Config::default()
            .name("wal_api_bad_spans")
            .seed(37)
            .tests(60)
            .no_regressions(),
        ephyra::any::<BadSpanCase>(),
        |case: BadSpanCase| check_bad_span(&case),
    );
    report.assert_passed();
}

#[test]
fn non_power_of_two_chunk_ring_cycles_cleanly() {
    let class = LogClass::new(1, 2 * BLOCK, 6 * u64::from(BLOCK))
        .with_chunks(3)
        .with_entries(16);
    let mut rig = WalRig::with_shape(&Shape {
        seed: 5,
        classes: &[class],
        chunk_blocks: 2,
        chunks: 4,
        sector: 512,
        writes: 4,
        reads: 2,
        durable_writes: false,
    });
    let ev = rig.create("/pool");
    assert!(ev.contains(&Event::Ready));
    let log = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 77), "add");
    discard(rig.settle());
    for round in 1u64..=12 {
        let op = take_some(
            append_plain(&mut rig, log, 2 * BLOCK, round as u8),
            "append",
        );
        assert_eq!(op, round);
        discard(rig.settle());
        let (_, h_op, h_log, _, _) = must(read_plain(&mut rig, log, op), "read");
        assert_eq!((h_op, h_log), (op, 77));
        if round >= 2 {
            must(
                rig.logs.trim(&mut rig.io, &mut rig.x, log, round - 1),
                "trim",
            );
            discard(rig.settle());
        }
    }
}
