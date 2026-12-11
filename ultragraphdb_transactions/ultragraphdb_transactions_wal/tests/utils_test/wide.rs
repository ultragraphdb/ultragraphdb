// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A format of the user's: a 256-byte header whose fields lie at offsets of its own, with checksums
//! of 128 bits, and its entries appended and read.

use crate::utils_test::must::must;
use crate::utils_test::probe::fill;
use longshore_common::io::Io;
use longshore_common::io::extents::Extent;
use longshore_file::Span;
use ultragraphdb_tool_bdd::{Context, TestError, TestResult};
use ultragraphdb_transactions_wal::{ConfigError, Event, Extents, Format, Log, LogClass, Logs, Plain, PlainBody, Policy, TestRig, WalConfig, WalSizes};

/// A format with nothing where `Plain` has it: a header of 256 bytes, the
/// body's checksum at 10, the op at 100, the parent at 120, the identity
/// at 150, the size at 200 and the header's checksum at 240, each
/// checksum 128 bits.
pub enum Wide {}

/// A body's checksum as it is fed.
#[derive(Default)]
pub struct WideBody(u128);

/// A hash of 128 bits, fed byte by byte: FNV-1a's.
pub fn mix(mut h: u128, bytes: &[u8]) -> u128 {
    for &b in bytes {
        h = (h ^ u128::from(b)).wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013B);
    }
    h
}

pub fn u128_at(bytes: &[u8], at: usize) -> u128 {
    let mut b = [0u8; 16];
    b.copy_from_slice(&bytes[at..at + 16]);
    u128::from_le_bytes(b)
}

pub fn u64_at(bytes: &[u8], at: usize) -> u64 {
    let mut b = [0u8; 8];
    b.copy_from_slice(&bytes[at..at + 8]);
    u64::from_le_bytes(b)
}

impl Format for Wide {
    const TAG: u64 = 0x5749_4445;
    const HEADER: usize = 256;
    type Body = WideBody;

    fn size(h: &[u8]) -> u32 {
        u32::from_le_bytes([h[200], h[201], h[202], h[203]])
    }
    fn op(h: &[u8]) -> u64 {
        u64_at(h, 100)
    }
    fn parent(h: &[u8]) -> u128 {
        u128_at(h, 120)
    }
    fn log(h: &[u8]) -> u64 {
        u64_at(h, 150)
    }
    fn sum(h: &[u8]) -> u128 {
        u128_at(h, 240)
    }
    fn header_holds(h: &[u8]) -> bool {
        u128_at(h, 240) == mix(7, &h[..240])
    }
    fn body_add(body: &mut WideBody, bytes: &[u8]) {
        body.0 = mix(body.0, bytes);
    }
    fn body_holds(h: &[u8], body: &WideBody) -> bool {
        u128_at(h, 10) == body.0
    }
    fn seal(h: &mut [u8], body: &WideBody, op: u64, parent: u128, log: u64) {
        h[10..26].copy_from_slice(&body.0.to_le_bytes());
        h[100..108].copy_from_slice(&op.to_le_bytes());
        h[120..136].copy_from_slice(&parent.to_le_bytes());
        h[150..158].copy_from_slice(&log.to_le_bytes());
        let sum = mix(7, &h[..240]);
        h[240..256].copy_from_slice(&sum.to_le_bytes());
    }
}

/// An entry of `Wide` of `size` bytes in an extent of its own, its body
/// filled with `fill`; unsealed.
pub fn wide_entry(rig: &mut TestRig<Wide>, size: u32, fill: u8) -> TestResult<(Extent, u32)> {
    let Some(extent) = rig.x_mut().take() else {
        return Err(TestError::new(format!("no extent left for an entry")))
    };
    let len = size.div_ceil(TestRig::BLOCK) * TestRig::BLOCK;
    let bytes = &mut rig.io_mut().buf(extent.buf())[..len as usize];
    bytes.fill(0);
    bytes[256..size as usize].fill(fill);
    bytes[200..204].copy_from_slice(&size.to_le_bytes());
    Ok((extent, len))
}

/// Append an entry of `size` bytes filled with `fill` to `log`; the bytes
/// it was sealed as.
pub fn wide_append(rig: &mut TestRig<Wide>, log: Log, size: u32, fill: u8) -> TestResult<(u64, Vec<u8>)> {
    let (extent, len) = wide_entry(rig, size, fill)?;
    let spans = [Span::Extent { extent, at: 0, len }];
    let op = must(
        rig.call(|logs, io, x| logs.append(io, x, log, &spans)),
        "append",
    )?;
    let sealed = rig.io_mut().buf(extent.buf())[..size as usize].to_vec();
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    Ok((op, sealed))
}
