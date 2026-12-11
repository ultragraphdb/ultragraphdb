// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A format of the user's (contract C3, the spec's scenario of that name):
//! a 256-byte header whose fields lie at offsets of its own, with
//! checksums of 128 bits, through appends, a close and an opening; and
//! what `Logs::new` refuses of a format, each with `ConfigError::format()`.

use super::rig::{BLOCK, Rig, limits, opened, sizes};
use longshore_common::io::Io;
use longshore_common::io::extents::Extent;
use longshore_file::Span;
use longshore_file::check::{fail, must};
use ultragraphdb_transactions_wal::{
    ConfigError, Event, Extents, Format, Log, LogClass, Logs, Plain, PlainBody, Policy, WalConfig,
    WalSizes,
};

/// A format with nothing where `Plain` has it: a header of 256 bytes, the
/// body's checksum at 10, the op at 100, the parent at 120, the identity
/// at 150, the size at 200 and the header's checksum at 240, each
/// checksum 128 bits.
pub enum Wide {}

/// A body's checksum as it is fed.
#[derive(Default)]
pub struct WideBody(u128);

/// A hash of 128 bits, fed byte by byte: FNV-1a's.
fn mix(mut h: u128, bytes: &[u8]) -> u128 {
    for &b in bytes {
        h = (h ^ u128::from(b)).wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013B);
    }
    h
}

fn u128_at(bytes: &[u8], at: usize) -> u128 {
    let mut b = [0u8; 16];
    b.copy_from_slice(&bytes[at..at + 16]);
    u128::from_le_bytes(b)
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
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

/// `Plain`, but for a header of `HEADER` bytes and a checksum said to be
/// of `BITS` bits: a format a set is built with and never used, to see
/// what `Logs::new` takes.
enum Odd<const HEADER: usize, const BITS: u32> {}

impl<const HEADER: usize, const BITS: u32> Format for Odd<HEADER, BITS> {
    const TAG: u64 = 0x004F_4444;
    const HEADER: usize = HEADER;
    const SUM_BITS: u32 = BITS;
    type Body = PlainBody;

    fn size(h: &[u8]) -> u32 {
        Plain::size(h)
    }
    fn op(h: &[u8]) -> u64 {
        Plain::op(h)
    }
    fn parent(h: &[u8]) -> u128 {
        Plain::parent(h)
    }
    fn log(h: &[u8]) -> u64 {
        Plain::log(h)
    }
    fn sum(h: &[u8]) -> u128 {
        Plain::sum(h)
    }
    fn header_holds(h: &[u8]) -> bool {
        Plain::header_holds(h)
    }
    fn body_add(body: &mut PlainBody, bytes: &[u8]) {
        Plain::body_add(body, bytes);
    }
    fn body_holds(h: &[u8], body: &PlainBody) -> bool {
        Plain::body_holds(h, body)
    }
    fn seal(h: &mut [u8], body: &PlainBody, op: u64, parent: u128, log: u64) {
        Plain::seal(h, body, op, parent, log);
    }
}

/// What `Logs::new` says to the format `F` for `sizes`, and whether it
/// kept any of its caller's buffers.
fn built<F: Format>(sizes: WalSizes) -> (Option<ConfigError>, bool) {
    let (limits, config) = must(WalConfig::plan(limits(), sizes), "the plan");
    let mut x = Extents::new(limits.aligned(0), limits.aligned_buffers());
    let before = x.free_count();
    let refused = Logs::<F>::new(config, &limits, &mut x).err();
    let taken = before - x.free_count();
    (refused, taken != 0)
}

/// Sizes as the rig's, with entries of at most `entry_max` bytes.
fn with_entries_of(entry_max: u32) -> WalSizes {
    let class = LogClass::new(2, entry_max, 6 * u64::from(BLOCK)).with_chunks(4);
    WalSizes::new(8 * u64::from(BLOCK), 8).with_class(class)
}

#[test]
fn a_header_is_at_least_a_byte_and_at_most_a_block() {
    let refused = (Some(ConfigError::format()), false);
    assert_eq!(built::<Odd<0, 64>>(sizes()), refused, "an empty header");
    assert_eq!(built::<Odd<4097, 64>>(sizes()), refused, "over a block");
    assert_eq!(built::<Odd<8192, 64>>(sizes()), refused, "two blocks");
    // A header of a whole block is the largest there is.
    let class = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK)).with_chunks(4);
    let roomy = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(class);
    assert_eq!(built::<Odd<4096, 64>>(roomy), (None, true));
}

// A class whose largest entry is smaller than the format's header takes
// no entry at all: the set is not built.
#[test]
fn a_header_fits_the_largest_entry_of_every_class() {
    let refused = (Some(ConfigError::format()), false);
    assert_eq!(built::<Plain>(with_entries_of(10)), refused);
    assert_eq!(built::<Plain>(with_entries_of(63)), refused);
    // An entry that is a header and no body is the least.
    assert_eq!(built::<Plain>(with_entries_of(64)), (None, true));
    assert_eq!(built::<Wide>(with_entries_of(255)), refused);
    assert_eq!(built::<Wide>(with_entries_of(256)), (None, true));
    // Every class, not the first alone.
    let wide = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK));
    let small = LogClass::new(1, 100, 2 * u64::from(BLOCK));
    let both = WalSizes::new(8 * u64::from(BLOCK), 8)
        .with_class(wide)
        .with_class(small);
    assert_eq!(built::<Plain>(both), (None, true));
    assert_eq!(built::<Wide>(both), refused);
}

#[test]
fn a_checksum_is_of_one_to_128_bits() {
    let refused = (Some(ConfigError::format()), false);
    assert_eq!(built::<Odd<64, 0>>(sizes()), refused);
    assert_eq!(built::<Odd<64, 129>>(sizes()), refused);
    assert_eq!(built::<Odd<64, 1>>(sizes()), (None, true));
    assert_eq!(built::<Odd<64, 128>>(sizes()), (None, true));
    assert_eq!(Wide::SUM_BITS, 128, "the default");
}

/// An entry of `Wide` of `size` bytes in an extent of its own, its body
/// filled with `fill`; unsealed.
fn wide_entry(rig: &mut Rig<Wide>, size: u32, fill: u8) -> (Extent, u32) {
    let Some(extent) = rig.x.take() else {
        fail(format_args!("no extent left for an entry"))
    };
    let len = size.div_ceil(BLOCK) * BLOCK;
    let bytes = &mut rig.io.buf(extent.buf())[..len as usize];
    bytes.fill(0);
    bytes[256..size as usize].fill(fill);
    bytes[200..204].copy_from_slice(&size.to_le_bytes());
    (extent, len)
}

/// Append an entry of `size` bytes filled with `fill` to `log`; the bytes
/// it was sealed as.
fn wide_append(rig: &mut Rig<Wide>, log: Log, size: u32, fill: u8) -> (u64, Vec<u8>) {
    let (extent, len) = wide_entry(rig, size, fill);
    let spans = [Span::Extent { extent, at: 0, len }];
    let op = must(
        rig.logs.append(&mut rig.io, &mut rig.x, log, &spans),
        "append",
    );
    let sealed = rig.io.buf(extent.buf())[..size as usize].to_vec();
    let _: bool = must(rig.x.release(extent), "release");
    (op, sealed)
}

/// Read op `op` of `log`: the bytes of the entry.
fn wide_read(rig: &mut Rig<Wide>, log: Log, op: u64, size: u32) -> Vec<u8> {
    let Some(extent) = rig.x.take() else {
        fail(format_args!("no extent left to read into"))
    };
    let into = (extent, 0, 2 * BLOCK);
    must(
        rig.logs.read(&mut rig.io, &mut rig.x, log, op, into),
        "read",
    );
    let result = Ok(size);
    assert_eq!(rig.settle(), vec![Event::Read { log, op, result }]);
    let bytes = rig.io.buf(extent.buf())[..size as usize].to_vec();
    let _: bool = must(rig.x.release(extent), "release");
    bytes
}

#[test]
fn a_format_of_the_users_is_appended_read_and_found_again() {
    let mut rig = Rig::<Wide>::built(limits(), sizes(), 3, 512);
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    let log = rig.add(77);
    let mut entries = Vec::new();
    for fill in 1u8..=3 {
        let size = 256 + 1000 * u32::from(fill);
        let (op, sealed) = wide_append(&mut rig, log, size, fill);
        assert_eq!(op, u64::from(fill));
        entries.push(sealed);
    }
    rig.drive();
    let flushed = [Event::Landed { log, op: 3 }, Event::Flushed { log, op: 3 }];
    assert_eq!(rig.drain(), flushed);
    // Each entry was sealed where the format says, with the one before as
    // its parent, and with checksums no 64 bits hold.
    let mut parent = 0u128;
    for (op, entry) in (1u64..).zip(&entries) {
        assert_eq!((Wide::op(entry), Wide::log(entry)), (op, 77));
        assert_eq!(Wide::parent(entry), parent);
        parent = Wide::sum(entry);
        assert!(parent > u128::from(u64::MAX), "a sum of 128 bits");
    }
    assert_eq!(wide_read(&mut rig, log, 2, 2256), entries[1]);
    let events = rig.reopen(Policy::Report);
    let (again, report) = opened(&events, 0);
    assert_eq!((report.prefix(), report.held()), (3, false), "{report:?}");
    for (op, entry) in (1u64..).zip(&entries) {
        let size = u32::try_from(entry.len()).unwrap_or(0);
        assert_eq!(&wide_read(&mut rig, again, op, size), entry, "op {op}");
    }
    // The chain goes on from the last sum found.
    let (op, next) = wide_append(&mut rig, again, 300, 4);
    assert_eq!((op, Wide::parent(&next)), (4, parent));
}

// A parent of the full 128 bits fits a format whose checksum has them.
#[test]
fn a_reset_takes_a_parent_as_wide_as_the_formats_sum() {
    let mut rig = Rig::<Wide>::built(limits(), sizes(), 3, 512);
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    let log = rig.add(77);
    let parent = u128::MAX;
    assert_eq!(
        rig.logs.reset(&mut rig.io, &mut rig.x, log, 10, parent),
        Ok(())
    );
    assert_eq!(rig.settle(), vec![Event::Reset { log }]);
    let (op, entry) = wide_append(&mut rig, log, 300, 1);
    assert_eq!((op, Wide::parent(&entry)), (11, parent));
    let _: Vec<Event> = rig.settle();
    let events = rig.reopen(Policy::Report);
    let (_, report) = opened(&events, 0);
    assert_eq!(
        (report.first(), report.prefix(), report.held()),
        (11, 11, false)
    );
}
