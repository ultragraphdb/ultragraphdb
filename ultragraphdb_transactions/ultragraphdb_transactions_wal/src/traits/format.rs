// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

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
