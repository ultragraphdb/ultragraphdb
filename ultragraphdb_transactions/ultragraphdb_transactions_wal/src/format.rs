// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What an entry looks like: the format its user declares, and the default
//! one (contract C3). The log never re-serializes an entry; it reads the
//! header's fields where the format says they lie.

use longshore_crc::{crc64_nvme, Crc64Nvme};

/// The layout of an entry's header and how its checksums are computed.
///
/// An entry is a header of [`Format::HEADER`] bytes and a body. The
/// header's checksum covers the body's checksum, so [`Format::sum`] is the
/// entry's identity and the parent of its successor. A body is fed in
/// pieces, since an entry may lie in several spans of memory.
///
/// Every function is given at least `HEADER` bytes of the header, and
/// those bytes may be anything: a header its user has not sealed yet, or
/// what a disk gave back at a place an entry should lie. [`Format::size`]
/// and [`Format::op`] are called before the header's checksum is checked,
/// and the order of the set's checks is no part of this contract, so no
/// function may panic on bytes that are no header.
///
/// The set believes none of them alone. A size is taken only if it is at
/// least the header and at most its class's largest entry, and fills
/// exactly the blocks of the spans the entry was given in, or lies within
/// the blocks that were read; an entry is taken from a disk only when its
/// header's checksum holds, its op, parent and identity are the ones its
/// log expects, and its body's checksum holds.
pub trait Format {
    /// Names the format; kept in the pool's header, so a pool is not opened
    /// with another.
    const TAG: u64;
    /// Bytes of the header: above 0, at most one block of the pool, and at
    /// most the largest entry of every class of the set
    /// ([`crate::Logs::new`] refuses anything else).
    const HEADER: usize;
    /// Bits of the format's checksum, from 1 to 128: [`Format::sum`] and
    /// [`Format::parent`] give no value with a bit above them, and
    /// [`Format::seal`] is given no parent with one. So a parent its user
    /// gives a log, with `reset`, must fit too: one that does not is
    /// refused there, since the entry sealed after it could not hold it
    /// and would not be found again.
    const SUM_BITS: u32 = 128;
    /// A body's checksum as it is fed.
    type Body: Default;

    /// Bytes of the entry, header and body.
    fn size(header: &[u8]) -> u32;
    /// The entry's op number.
    fn op(header: &[u8]) -> u64;
    /// The checksum of the entry before it.
    fn parent(header: &[u8]) -> u128;
    /// The identity of the log the entry belongs to.
    fn log(header: &[u8]) -> u64;
    /// The entry's stored checksum.
    fn sum(header: &[u8]) -> u128;
    /// Whether the header's checksum holds.
    fn header_holds(header: &[u8]) -> bool;
    /// Feed `bytes` of the body, in order.
    fn body_add(body: &mut Self::Body, bytes: &[u8]);
    /// Whether the body fed is the one the header names.
    fn body_holds(header: &[u8], body: &Self::Body) -> bool;
    /// Write `op`, `parent`, `log` and both checksums into the header, of an
    /// entry whose size the header already holds and whose body was fed.
    /// `parent` fits [`Format::SUM_BITS`].
    fn seal(header: &mut [u8], body: &Self::Body, op: u64, parent: u128, log: u64);
}

/// Whether `sum` is one a checksum of `F` can be: no bit of it lies above
/// [`Format::SUM_BITS`].
pub(crate) fn fits<F: Format>(sum: u128) -> bool {
    F::SUM_BITS >= u128::BITS || sum >> F::SUM_BITS == 0
}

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

/// A body's CRC-64/NVME as it is fed.
#[derive(Default)]
pub struct PlainBody(Crc64Nvme);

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

impl Format for Plain {
    const TAG: u64 = u64::from_le_bytes(*b"LSPLAIN1");
    const HEADER: usize = 64;
    const SUM_BITS: u32 = 64;
    type Body = PlainBody;

    fn size(header: &[u8]) -> u32 {
        let mut b = [0u8; 4];
        b.copy_from_slice(&header[SIZE..SIZE + 4]);
        u32::from_le_bytes(b)
    }

    fn op(header: &[u8]) -> u64 {
        u64_at(header, OP)
    }

    fn parent(header: &[u8]) -> u128 {
        u128::from(u64_at(header, PARENT))
    }

    fn log(header: &[u8]) -> u64 {
        u64_at(header, LOG)
    }

    fn sum(header: &[u8]) -> u128 {
        u128::from(u64_at(header, SUM))
    }

    fn header_holds(header: &[u8]) -> bool {
        u64_at(header, SUM) == crc64_nvme(&header[BODY..Self::HEADER])
    }

    fn body_add(body: &mut PlainBody, bytes: &[u8]) {
        body.0.update(bytes);
    }

    fn body_holds(header: &[u8], body: &PlainBody) -> bool {
        u64_at(header, BODY) == body.0.finish()
    }

    fn seal(header: &mut [u8], body: &PlainBody, op: u64, parent: u128, log: u64) {
        put_u64(header, BODY, body.0.finish());
        // A set gives no parent wider than `SUM_BITS`: it refuses one at
        // `reset`. Of one given by anything else the low 64 bits are kept,
        // which is not that parent, so the entry does not chain to it.
        let low = u64::try_from(parent & u128::from(u64::MAX)).unwrap_or(0);
        put_u64(header, PARENT, low);
        put_u64(header, OP, op);
        put_u64(header, LOG, log);
        let sum = crc64_nvme(&header[BODY..Self::HEADER]);
        put_u64(header, SUM, sum);
    }
}
