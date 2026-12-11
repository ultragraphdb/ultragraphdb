// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Spans the set must refuse before it reads or seals into them: a page
//! that is no page, a span past its buffer's end, an extent given back.
//! A refusal leaves the caller's header and the log as they were. And a
//! chain of chunks whose ring is no power of two wraps cleanly.

use super::entries::opened_logs;
use super::rig::{release, Rig, Shape, BLOCK};
use super::{cases, flag, int, int32, pick};
use hegel::generators as gs;
use hegel::TestCase;
use longshore_common::io::{BufId, Io};
use longshore_file::check::{must, some};
use longshore_file::Span;
use longshore_wal::{Event, Format, Log, LogClass, Plain, Policy, Refused};

/// A made pool with one log of identity 9, of entries up to four blocks.
fn with_log() -> (Rig, Log) {
    let class = LogClass::new(2, 4 * BLOCK, 16 * u64::from(BLOCK))
        .with_chunks(3)
        .with_entries(32);
    let mut rig = Rig::with_shape(&Shape {
        seed: 1,
        classes: &[class],
        chunk_blocks: 8,
        chunks: 6,
        sector: 512,
        writes: 4,
        reads: 2,
        durable_writes: false,
    });
    assert!(rig.create("/pool").contains(&Event::Ready));
    let log = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 9), "add");
    let _: Vec<Event> = rig.settle();
    (rig, log)
}

/// A buffer id that is no page of the backend's: one of the far ones,
/// or any.
fn no_page(tc: &TestCase, rig: &Rig) -> BufId {
    let far = pick(tc, &[Some(100u32), Some(1000), Some(u32::MAX), None]);
    let raw = far.unwrap_or_else(|| tc.draw(gs::integers::<u32>()));
    let id = BufId::new(raw);
    tc.assume(!rig.limits.is_page(id));
    id
}

/// A second span that runs past its buffer's end by one block or more.
fn past_the_end(tc: &TestCase, rig: &mut Rig, log: Log) {
    let (ext1, _) = rig.entry(2 * BLOCK, 0x55);
    let ext2 = some(rig.x.take(), "an extent");
    let cap = rig.limits.aligned_buffer_size();
    let len = int32(tc, 1, 4) * BLOCK;
    let over = int32(tc, 1, 3) * BLOCK;
    let at = (cap + over).saturating_sub(len);
    let spans = [
        Span::Extent {
            extent: ext1,
            at: 0,
            len: BLOCK,
        },
        Span::Extent {
            extent: ext2,
            at,
            len,
        },
    ];
    let before = rig.io.buf(ext1.buf())[..Plain::HEADER].to_vec();
    let res = rig.logs.append(&mut rig.io, &mut rig.x, log, &spans);
    let after = rig.io.buf(ext1.buf())[..Plain::HEADER].to_vec();
    release(&mut rig.x, ext1);
    release(&mut rig.x, ext2);
    assert!(res.is_err(), "a span past its buffer was taken: {res:?}");
    assert_eq!(
        after, before,
        "a refused append changed the caller's header"
    );
}

/// An extent given back, its header zeroed since: refused as an extent.
fn given_back(rig: &mut Rig, log: Log) {
    let (ext, len) = rig.entry(200, 0x33);
    release(&mut rig.x, ext);
    rig.io.buf(ext.buf())[..Plain::HEADER].fill(0);
    let spans = [Span::Extent {
        extent: ext,
        at: 0,
        len,
    }];
    let res = rig.logs.append(&mut rig.io, &mut rig.x, log, &spans);
    assert_eq!(res, Err(Refused::Extent));
}

/// Each bad span is refused; and after it, the log takes an entry at
/// the op it would have taken anyway.
#[hegel::test(cases(80), derandomize = true, database = None::<String>)]
fn bad_spans_never_panic_or_mutate_header(tc: TestCase) {
    let (mut rig, log) = with_log();
    let mut next = 1;
    match int(&tc, 0, 3) {
        0 => {
            let page = no_page(&tc, &rig);
            let span = [Span::Page {
                page,
                off: 0,
                len: BLOCK,
            }];
            let res = if flag(&tc) {
                rig.logs.append_sealed(&mut rig.io, &mut rig.x, log, &span)
            } else {
                rig.logs.append(&mut rig.io, &mut rig.x, log, &span)
            };
            assert!(res.is_err(), "page {page:?} was taken");
        }
        1 => past_the_end(&tc, &mut rig, log),
        2 => given_back(&mut rig, log),
        _ => {
            assert_eq!(rig.append(log, 200, 1), Some(1));
            let _: Vec<Event> = rig.settle();
            next = 2;
            let page = no_page(&tc, &rig);
            let span = [Span::Page {
                page,
                off: 0,
                len: BLOCK,
            }];
            let res = rig.logs.repair(&mut rig.io, &mut rig.x, log, &span);
            assert!(res.is_err(), "a repair from page {page:?} was taken");
        }
    }
    assert_eq!(rig.append(log, 300, 2), Some(next), "after a refusal");
    assert!(!rig.settle().iter().any(|e| matches!(e, Event::Poisoned(_))));
}

/// A log whose class holds a chain of three to seven chunks, two blocks
/// each, appends and trims behind itself past many wraps of the ring;
/// every entry reads back as appended, and after a close the log opens
/// as it was.
#[hegel::test(cases(60), derandomize = true, database = None::<String>)]
fn non_power_of_two_chunk_ring_cycles_cleanly(tc: TestCase) {
    let quota = int32(&tc, 3, 7);
    let class = LogClass::new(1, 2 * BLOCK, 6 * u64::from(BLOCK))
        .with_chunks(quota)
        .with_entries(16);
    let mut rig = Rig::with_shape(&Shape {
        seed: int(&tc, 1, 1000),
        classes: &[class],
        chunk_blocks: 2,
        chunks: quota + 1,
        sector: 512,
        writes: 4,
        reads: 2,
        durable_writes: false,
    });
    assert!(rig.create("/pool").contains(&Event::Ready));
    let log = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 77), "add");
    let _: Vec<Event> = rig.settle();
    let rounds = int(&tc, 1, 3 * u64::from(quota) + 6);
    for round in 1..=rounds {
        let size = pick(&tc, &[2 * BLOCK, BLOCK, BLOCK + 1, 200]);
        let tag = u8::try_from(round % 251).unwrap_or(0);
        let op = some(rig.append(log, size, tag), "an append");
        assert_eq!(op, round);
        let _: Vec<Event> = rig.settle();
        let back = must(rig.read(log, op), "a read");
        assert_eq!((back.size, back.op, back.log), (size, op, 77));
        if round >= 2 {
            must(
                rig.logs.trim(&mut rig.io, &mut rig.x, log, round - 1),
                "trim",
            );
            let _: Vec<Event> = rig.settle();
        }
    }
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    let _: Vec<Event> = rig.settle();
    let opened = rig.open("/pool", Policy::Report);
    let (log2, rep) = opened_logs(&opened)[0];
    assert!(!rep.held(), "{rep:?}");
    // Trimmed through the op before the last: the last alone is left.
    assert_eq!((rep.first(), rep.prefix()), (rounds, rounds));
    let back = must(rig.read(log2, rounds), "a read after opening");
    assert_eq!((back.op, back.log), (rounds, 77));
}
