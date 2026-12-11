// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The default format (contract C3): a sealed entry checks, and a flipped
//! bit anywhere in it does not.

use ultragraphdb_transactions_wal::{Format, Plain, PlainBody};

fn sealed(body: &[u8], op: u64, parent: u128, log: u64) -> Vec<u8> {
    let size = u32::try_from(Plain::HEADER + body.len()).unwrap_or(u32::MAX);
    let mut entry = vec![0u8; Plain::HEADER + body.len()];
    Plain::start(&mut entry, size, 7, [9; 16]);
    entry[Plain::HEADER..].copy_from_slice(body);
    let mut fed = PlainBody::default();
    // Fed in two pieces, as an entry in two spans is.
    let (a, b) = body.split_at(body.len() / 2);
    Plain::body_add(&mut fed, a);
    Plain::body_add(&mut fed, b);
    Plain::seal(&mut entry[..Plain::HEADER], &fed, op, parent, log);
    entry
}

fn holds(entry: &[u8]) -> bool {
    let (header, body) = entry.split_at(Plain::HEADER);
    let mut fed = PlainBody::default();
    Plain::body_add(&mut fed, body);
    Plain::header_holds(header) && Plain::body_holds(header, &fed)
}

#[test]
fn a_sealed_entry_reads_back_and_holds() {
    let entry = sealed(b"the body of an entry", 42, 0xfeed, 0x1234_5678);
    let header = &entry[..Plain::HEADER];
    assert!(holds(&entry));
    assert_eq!(Plain::op(header), 42);
    assert_eq!(Plain::parent(header), 0xfeed);
    assert_eq!(Plain::log(header), 0x1234_5678);
    assert_eq!(Plain::size(header) as usize, entry.len());
    assert_eq!(Plain::kind(header), 7);
    assert_eq!(Plain::user(header), [9; 16]);
    assert_ne!(Plain::sum(header), 0);
}

#[test]
fn a_flipped_bit_anywhere_fails() {
    let entry = sealed(b"the body of an entry", 3, 1, 2);
    for byte in 0..entry.len() {
        let mut bad = entry.clone();
        bad[byte] ^= 0x10;
        assert!(!holds(&bad), "a flipped bit in byte {byte} went unseen");
    }
}

/// Two entries alike but for their bodies have different sums: the
/// header's sum takes in the body's, so the next entry's parent names the
/// body it follows, not only the header.
#[test]
fn the_sum_covers_the_body() {
    let one = sealed(b"one", 1, 0, 5);
    let uno = sealed(b"uno", 1, 0, 5);
    assert_ne!(
        Plain::sum(&one[..Plain::HEADER]),
        Plain::sum(&uno[..Plain::HEADER])
    );
}

#[test]
fn an_empty_body_seals() {
    let entry = sealed(b"", 1, 0, 1);
    assert!(holds(&entry));
}
