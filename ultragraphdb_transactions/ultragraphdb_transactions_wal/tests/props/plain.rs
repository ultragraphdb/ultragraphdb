// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The default format (contract C3): a body is fed in pieces, since an
//! entry may lie in several spans, and the pieces are the caller's to
//! choose. Fed in any pieces, a body sums as it does whole.

use super::common::between;
use hegel::generators as gs;
use hegel::TestCase;
use longshore_wal::{Format, Plain, PlainBody};

/// A body of up to `most` bytes, its length at the edges often: empty, a
/// byte, and around the sizes where a checksum's kernels change.
fn body(tc: &TestCase, most: u32) -> Vec<u8> {
    let edge = tc.draw(gs::sampled_from(vec![
        None,
        Some(0u32),
        Some(1),
        Some(15),
        Some(16),
        Some(255),
        Some(256),
        Some(257),
        Some(4096 - 64),
    ]));
    let len = edge.unwrap_or_else(|| between(tc, 0, most)).min(most);
    let seed = tc.draw(gs::integers::<u64>());
    // Bytes that follow from the seed, so that a long body costs one draw.
    let mut state = seed | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state.to_le_bytes()[0]
        })
        .collect()
}

/// A header sealed over `body` fed whole.
fn sealed(body: &[u8]) -> [u8; 64] {
    let mut header = [0u8; 64];
    let size = u32::try_from(64 + body.len()).unwrap_or(u32::MAX);
    Plain::start(&mut header, size, 1, [0; 16]);
    let mut whole = PlainBody::default();
    Plain::body_add(&mut whole, body);
    Plain::seal(&mut header, &whole, 9, 3, 4);
    header
}

#[hegel::test(derandomize = true, database = None::<String>, test_cases = 300)]
fn a_body_fed_in_pieces_sums_as_the_whole(tc: TestCase) {
    let body = body(&tc, 70_000);
    let header = sealed(&body);
    assert!(Plain::header_holds(&header));
    let mut pieces = PlainBody::default();
    let mut at = 0;
    while at < body.len() {
        // Pieces of nothing, of a few bytes, of some hundreds and of
        // thousands, in any order.
        let most = tc.draw(gs::sampled_from(vec![0u32, 16, 300, 9000]));
        let step = between(&tc, 0, most) as usize;
        let to = (at + step).min(body.len());
        Plain::body_add(&mut pieces, &body[at..to]);
        at = to;
        // A piece of nothing moves nothing: go on by a byte at least
        // every other time.
        if step == 0 && at < body.len() {
            Plain::body_add(&mut pieces, &body[at..=at]);
            at += 1;
        }
    }
    assert!(
        Plain::body_holds(&header, &pieces),
        "{} bytes in pieces",
        body.len()
    );
    // And a body that differs in one byte does not.
    if let Some(last) = body.len().checked_sub(1) {
        let mut other = body;
        other[last] ^= 1;
        let mut changed = PlainBody::default();
        Plain::body_add(&mut changed, &other);
        assert!(!Plain::body_holds(&header, &changed));
    }
}
