// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What an entry looks like: the format its user declares, and the default
//! one (contract C3). The log never re-serializes an entry; it reads the
//! header's fields where the format says they lie.

use crate::traits::format::Format;

mod plain_format;

/// The default format: a 64-byte little-endian header with CRC-64/NVME
/// checksums, so a `sum` and a parent of 64 bits.
///
/// | Offset | Width | Field |
/// |---|---|---|
/// | 0 | 8 | `sum`: CRC-64/NVME of bytes 8 to 63 |
/// | 8 | 8 | CRC-64/NVME of the body |
/// | 16 | 8 | `parent` |
/// | 24 | 8 | `op` |
/// | 32 | 8 | `log` |
/// | 40 | 4 | `size` |
/// | 44 | 2 | `kind`, the user's |
/// | 46 | 2 | zero |
/// | 48 | 16 | the user's |
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Plain {}

const SUM: usize = 0;

const BODY: usize = 8;

const PARENT: usize = 16;

const OP: usize = 24;

const LOG: usize = 32;

const SIZE: usize = 40;

const KIND: usize = 44;

const USER: usize = 48;

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    let mut b = [0u8; 8];
    b.copy_from_slice(&bytes[at..at + 8]);
    u64::from_le_bytes(b)
}

fn put_u64(bytes: &mut [u8], at: usize, v: u64) {
    bytes[at..at + 8].copy_from_slice(&v.to_le_bytes());
}

impl Plain {
    /// Start a header: its size, header and body together, the user's
    /// `kind` and the user's 16 bytes. The rest is filled by sealing.
    pub fn start(header: &mut [u8], size: u32, kind: u16, user: [u8; 16]) {
        header[..Self::HEADER].fill(0);
        header[SIZE..SIZE + 4].copy_from_slice(&size.to_le_bytes());
        header[KIND..KIND + 2].copy_from_slice(&kind.to_le_bytes());
        header[USER..USER + 16].copy_from_slice(&user);
    }

    /// The user's `kind`.
    pub fn kind(header: &[u8]) -> u16 {
        u16::from_le_bytes([header[KIND], header[KIND + 1]])
    }

    /// The user's 16 bytes.
    pub fn user(header: &[u8]) -> [u8; 16] {
        let mut b = [0u8; 16];
        b.copy_from_slice(&header[USER..USER + 16]);
        b
    }
}
