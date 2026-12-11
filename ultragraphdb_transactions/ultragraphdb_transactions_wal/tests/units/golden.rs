// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The default format's bytes (contract C3), pinned: a pool written by one
//! build is read by the next only if every field of `Plain` stays where
//! the layout puts it and both checksums stay what they are.

use ultragraphdb_transactions_wal::{Format, Plain, PlainBody};

const OP: u64 = 0x1122_3344_5566_7788;
const PARENT: u64 = 0x0A0B_0C0D_0E0F_1011;
const LOG: u64 = 0x2122_2324_2526_2728;

/// The body of the catalogue's check for CRC-64/NVME, whose checksum is
/// published: `0xAE8B_1486_0A79_9888`.
const BODY: &[u8] = b"123456789";

/// A header started over bytes that are not zero, and sealed.
fn sealed(parent: u128) -> [u8; 64] {
    let mut header = [0xEE_u8; 64];
    Plain::start(&mut header, 64 + 9, 0x0102, [0xAB; 16]);
    let mut body = PlainBody::default();
    Plain::body_add(&mut body, BODY);
    Plain::seal(&mut header, &body, OP, parent, LOG);
    header
}

#[test]
fn a_sealed_header_is_these_bytes() {
    let header = sealed(u128::from(PARENT));
    #[rustfmt::skip]
    let golden: [u8; 64] = [
        // `sum`: CRC-64/NVME of bytes 8 to 63.
        0xF4, 0x4A, 0x0E, 0xD9, 0xBA, 0x6E, 0x1D, 0xE9,
        // CRC-64/NVME of the body.
        0x88, 0x98, 0x79, 0x0A, 0x86, 0x14, 0x8B, 0xAE,
        // `parent`.
        0x11, 0x10, 0x0F, 0x0E, 0x0D, 0x0C, 0x0B, 0x0A,
        // `op`.
        0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11,
        // `log`.
        0x28, 0x27, 0x26, 0x25, 0x24, 0x23, 0x22, 0x21,
        // `size`, `kind`, and two bytes of zero.
        0x49, 0x00, 0x00, 0x00, 0x02, 0x01, 0x00, 0x00,
        // The user's.
        0xAB, 0xAB, 0xAB, 0xAB, 0xAB, 0xAB, 0xAB, 0xAB,
        0xAB, 0xAB, 0xAB, 0xAB, 0xAB, 0xAB, 0xAB, 0xAB,
    ];
    assert_eq!(header, golden, "{header:02X?}");
    assert_eq!(Plain::sum(&header), u128::from_le_bytes(sum_of(&golden)));
    assert_eq!(Plain::op(&header), OP);
    assert_eq!(Plain::parent(&header), u128::from(PARENT));
    assert_eq!(Plain::log(&header), LOG);
    assert_eq!(Plain::size(&header), 73);
    assert_eq!(Plain::kind(&header), 0x0102);
    assert_eq!(Plain::user(&header), [0xAB; 16]);
    let mut fed = PlainBody::default();
    Plain::body_add(&mut fed, BODY);
    assert!(Plain::header_holds(&header) && Plain::body_holds(&header, &fed));
}

/// The first eight bytes of a header, as the `u128` a `sum` is.
fn sum_of(header: &[u8; 64]) -> [u8; 16] {
    let mut sum = [0u8; 16];
    sum[..8].copy_from_slice(&header[..8]);
    sum
}

#[test]
fn the_format_is_named_and_sized_as_the_layout_says() {
    assert_eq!(Plain::TAG.to_le_bytes(), *b"LSPLAIN1");
    assert_eq!(Plain::HEADER, 64);
    assert_eq!(Plain::SUM_BITS, 64);
}

#[test]
fn starting_a_header_zeroes_what_it_does_not_set() {
    let mut header = [0xEE_u8; 80];
    Plain::start(&mut header, 0x0403_0201, 0x0605, [7; 16]);
    let mut expected = [0u8; 80];
    expected[40..44].copy_from_slice(&[1, 2, 3, 4]);
    expected[44..46].copy_from_slice(&[5, 6]);
    expected[48..64].fill(7);
    // Beyond the header nothing is touched: the body is its user's.
    expected[64..].fill(0xEE);
    assert_eq!(header, expected);
}

// A set gives `seal` no parent wider than the format's checksum; of one
// given by anything else, the low 64 bits are kept.
#[test]
fn a_parent_wider_than_the_sum_is_sealed_by_its_low_bits() {
    let wide = (0xFFEE_u128 << 64) | u128::from(PARENT);
    let header = sealed(wide);
    assert_eq!(Plain::parent(&header), u128::from(PARENT));
    assert_eq!(header[8..], sealed(u128::from(PARENT))[8..]);
}
