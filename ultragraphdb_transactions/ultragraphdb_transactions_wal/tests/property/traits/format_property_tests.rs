// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Formats of the user's own: a header as wide as a block, and a sum of
//! 65 bits. Entries appended in either are found again after a close or a
//! power loss, after a reset to an op of the user's choosing too.

use crate::utils_test::must::must;
use crate::utils_test::set_draw::{cases, flag, int};
use crate::utils_test::set_entries::opened_logs;
use crate::utils_test::set_rig::{BLOCK, EXTENT, Rig, release};
use hegel::TestCase;
use longshore_common::io::{Io, Limits};
use longshore_file::Span;
use ultragraphdb_tool_bdd::{Context, TestResult};
use ultragraphdb_transactions_wal::{Event, Format, LogClass, Policy, RefusedError, WalSizes};

/// A body's sum, of 128 bits.
#[derive(Clone, Copy, Default)]
pub struct Sum128Body(u128);

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    let mut a = [0u8; 4];
    a.copy_from_slice(&bytes[at..at + 4]);
    u32::from_le_bytes(a)
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    let mut a = [0u8; 8];
    a.copy_from_slice(&bytes[at..at + 8]);
    u64::from_le_bytes(a)
}

fn u128_at(bytes: &[u8], at: usize) -> u128 {
    let mut a = [0u8; 16];
    a.copy_from_slice(&bytes[at..at + 16]);
    u128::from_le_bytes(a)
}

/// A header's sum: over its fields and the body's sum, not over itself.
fn fnv128(header: &[u8]) -> u128 {
    let mut h = 0xcbf2_9ce4_8422_2325u128;
    for &b in header[0..48].iter().chain(&header[64..80]) {
        h = (h ^ u128::from(b)).wrapping_mul(0x0100_0000_01b3);
    }
    h
}

/// A format whose header is a whole block.
#[derive(Clone, Copy, Default)]
pub struct FullBlockFormat;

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
        u32_at(h, 0)
    }
    fn op(h: &[u8]) -> u64 {
        u64_at(h, 8)
    }
    fn parent(h: &[u8]) -> u128 {
        u128_at(h, 16)
    }
    fn log(h: &[u8]) -> u64 {
        u64_at(h, 32)
    }
    fn sum(h: &[u8]) -> u128 {
        u128_at(h, 48)
    }
    fn header_holds(h: &[u8]) -> bool {
        Self::sum(h) == fnv128(h)
    }
    fn body_holds(h: &[u8], body: &Self::Body) -> bool {
        u128_at(h, 64) == body.0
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

const MASK65: u128 = (1u128 << 65) - 1;

/// A format whose sums and parents are of 65 bits.
#[derive(Clone, Copy, Default)]
pub struct Odd65Format;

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
        FullBlockFormat::parent(h) & MASK65
    }
    fn log(h: &[u8]) -> u64 {
        FullBlockFormat::log(h)
    }
    fn sum(h: &[u8]) -> u128 {
        FullBlockFormat::sum(h) & MASK65
    }
    fn header_holds(h: &[u8]) -> bool {
        Self::sum(h) == (fnv128(h) & MASK65)
    }
    fn body_holds(h: &[u8], body: &Self::Body) -> bool {
        FullBlockFormat::body_holds(h, body)
    }
    fn seal(h: &mut [u8], body: &Self::Body, op: u64, parent: u128, log: u64) {
        h[8..16].copy_from_slice(&op.to_le_bytes());
        h[16..32].copy_from_slice(&(parent & MASK65).to_le_bytes());
        h[32..40].copy_from_slice(&log.to_le_bytes());
        h[64..80].copy_from_slice(&body.0.to_le_bytes());
        let sum = fnv128(h) & MASK65;
        h[48..64].copy_from_slice(&sum.to_le_bytes());
    }
}

/// What a run of a format does.
struct Run {
    count: u8,
    crash: bool,
    /// Bytes of each entry, its header included.
    size: u32,
    reset_at: Option<(u64, u128)>,
}

/// A log of format `F`, reset first if `run` says so, takes `count`
/// entries with ops in order; closed or crashed and opened, it reports
/// them all, and each reads back as it was appended.
fn round_trip<F: Format>(run: &Run) -> TestResult {
    // Entries of up to a chunk, six blocks: four take at most four chunks.
    let class = LogClass::new(2, 6 * BLOCK, 12 * u64::from(BLOCK))
        .with_chunks(4)
        .with_entries(16);
    let sizes = WalSizes::new(6 * u64::from(BLOCK), 8).with_class(class);
    let base = Limits::BASE
        .with_small_buffer_size(1024)
        .with_aligned_buffers(8)
        .with_aligned_buffer_size(EXTENT)
        .with_block_size(BLOCK);
    let mut rig = Rig::<F>::built(base, sizes, 7, 512)?;
    assert!(rig.create("/pool")?.contains(&Event::Ready));
    let log = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 1), "add")?;
    let _: Vec<Event> = rig.settle()?;
    let base_op = match run.reset_at {
        Some((after, parent)) => {
            let wide = rig
                .logs
                .reset(&mut rig.io, &mut rig.x, log, after, 1u128 << 65);
            assert_eq!(
                wide,
                Err(RefusedError::range()),
                "a parent wider than the sum"
            );
            must(
                rig.logs.reset(&mut rig.io, &mut rig.x, log, after, parent),
                "reset",
            )?;
            let _: Vec<Event> = rig.settle()?;
            after
        }
        None => 0,
    };
    let sz = run.size;
    let len = sz.div_ceil(BLOCK) * BLOCK;
    for i in 1..=run.count {
        let ext = rig.x.take().context("an extent")?;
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
        )?;
        assert_eq!(op, base_op + u64::from(i));
        release(&mut rig.x, ext)?;
        let _: Vec<Event> = rig.settle()?;
    }
    if run.crash {
        rig.power_loss();
    } else {
        must(rig.logs.close(&mut rig.io, &mut rig.x), "close")?;
        let _: Vec<Event> = rig.settle()?;
    }
    let opened = rig.open("/pool", Policy::Report)?;
    assert!(opened.contains(&Event::Ready), "reopen: {opened:?}");
    let (log2, rep) = *opened_logs(&opened).first().context("the log opened")?;
    assert_eq!(
        (rep.first(), rep.prefix()),
        (base_op + 1, base_op + u64::from(run.count)),
        "{rep:?}"
    );
    for i in 1..=run.count {
        read_back(&mut rig, log2, base_op + u64::from(i), sz, i)?;
    }
    Ok(())
}

/// Op `op` of `log` reads back as an entry of `size` bytes with that op,
/// of log 1, its body filled with `fill`.
fn read_back<F: Format>(
    rig: &mut Rig<F>,
    log: ultragraphdb_transactions_wal::Log,
    op: u64,
    size: u32,
    fill: u8,
) -> TestResult {
    let ext = rig.x.take().context("an extent")?;
    must(
        rig.logs
            .read(&mut rig.io, &mut rig.x, log, op, (ext, 0, EXTENT)),
        "read",
    )?;
    let events = rig.settle()?;
    let read = events.iter().find_map(|e| {
        if let Event::Read { op: o, result, .. } = *e {
            (o == op).then_some(result)
        } else {
            None
        }
    });
    assert_eq!(read.context("the read's event")?, Ok(size), "read of {op}");
    let bytes = &rig.io.buf(ext.buf())[..size as usize];
    assert_eq!((F::op(bytes), F::log(bytes), F::size(bytes)), (op, 1, size));
    assert!(
        bytes[F::HEADER..].iter().all(|&b| b == fill),
        "body of {op}"
    );
    release(&mut rig.x, ext)
}

/// Either format, one to four entries of up to six blocks, closed or
/// crashed; the 65-bit format after a reset whose parent needs its 65th
/// bit.
#[hegel::test(cases(100))]
fn custom_formats_round_trip_across_reopen(tc: TestCase) {
    let full_block = flag(&tc);
    let header = if full_block {
        FullBlockFormat::HEADER
    } else {
        Odd65Format::HEADER
    };
    // As many entries of each length in blocks, and any length within.
    let blocks = int(&tc, 1, 6);
    let least = ((blocks - 1) * u64::from(BLOCK) + 1).max(header as u64);
    let size = int(&tc, least, blocks * u64::from(BLOCK));
    let run = Run {
        count: u8::try_from(int(&tc, 1, 4)).unwrap_or(1),
        crash: flag(&tc),
        size: u32::try_from(size).unwrap_or(BLOCK),
        reset_at: (!full_block).then_some((int(&tc, 0, 9), (1u128 << 64) | 0x1234)),
    };
    if full_block {
        assert_eq!(round_trip::<FullBlockFormat>(&run), Ok(()));
    } else {
        assert_eq!(round_trip::<Odd65Format>(&run), Ok(()));
    }
}
