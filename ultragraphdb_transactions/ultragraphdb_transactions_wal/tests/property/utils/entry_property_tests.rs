// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A log's entry in the table, as bytes (contract C8): it reads back as it
//! was written, with its chain, and an entry whose numbers leave their
//! bounds is never taken for one.
//!
//! An entry of the table just over one edge of what `entry.rs` takes,
//! each edge one that a mutant of cargo-mutants moved without any other
//! test seeing: the sum at `F` when `F` is the beginning, a chunk of the
//! chain used past its blocks, and the beginning at its chunk's end.

use crate::utils_test::blocks_draw::extent;
use crate::utils_test::draw::between;
use hegel::TestCase;
use hegel::generators as gs;
use ultragraphdb_transactions_wal::{EntryFields, entry_get, entry_len, entry_link, entry_put};

#[hegel::test(test_cases = 300)]
fn a_logs_entry_reads_back_with_its_chain(tc: TestCase) {
    let (fields, chain, bounds) = extent(&tc);
    let len = entry_len(bounds[0]).unwrap_or(0);
    let mut bytes = vec![0x77u8; len];
    assert!(entry_put(&mut bytes, &fields, &chain));
    let links = u32::try_from(chain.len()).unwrap_or(0);
    let read = entry_get(&bytes, bounds);
    assert_eq!(
        read,
        Some(Some((fields, links))),
        "{fields:?} {chain:?} {bounds:?}"
    );
    for (i, link) in (0u32..).zip(&chain) {
        assert_eq!(entry_link(&bytes, i), *link);
    }
}

/// The ways an entry's numbers can leave their bounds, one at a time.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Out {
    ChainOverQuota,
    ChunkOutsideThePool,
    FlushedAboveTarget,
    FlushedBelowTheBeginning,
    BeginningAtOpZero,
    TargetBeyondItsChunk,
    TargetNotInTheLastChunk,
    PlacesOutOfOrder,
    AHoldOfNoKind,
    AHoldsPrefixBeyondTheTarget,
    APrefixWithoutAHold,
}

const OUTS: [Out; 11] = [
    Out::ChainOverQuota,
    Out::ChunkOutsideThePool,
    Out::FlushedAboveTarget,
    Out::FlushedBelowTheBeginning,
    Out::BeginningAtOpZero,
    Out::TargetBeyondItsChunk,
    Out::TargetNotInTheLastChunk,
    Out::PlacesOutOfOrder,
    Out::AHoldOfNoKind,
    Out::AHoldsPrefixBeyondTheTarget,
    Out::APrefixWithoutAHold,
];

#[hegel::test(test_cases = 300)]
fn an_entry_out_of_its_bounds_is_not_taken(tc: TestCase) {
    let (mut f, mut chain, mut bounds) = extent(&tc);
    let out = tc.draw(gs::sampled_from(OUTS.to_vec()));
    let len = entry_len(bounds[0].max(13)).unwrap_or(0);
    match out {
        Out::ChainOverQuota => {
            bounds[0] = u32::try_from(chain.len()).unwrap_or(0).saturating_sub(1)
        }
        Out::ChunkOutsideThePool => match chain.first_mut() {
            Some(link) => link.0 = bounds[1],
            None => return,
        },
        Out::FlushedAboveTarget => f[5] = f[9] + 1,
        Out::FlushedBelowTheBeginning => {
            if f[2] < 2 {
                return;
            }
            f[5] = f[2] - 2;
        }
        Out::BeginningAtOpZero => f[2] = 0,
        Out::TargetBeyondItsChunk => f[12] = u128::from(bounds[2]) + 1,
        Out::TargetNotInTheLastChunk => {
            if chain.len() < 2 {
                return;
            }
            f[11] -= 1;
        }
        Out::PlacesOutOfOrder => {
            if chain.is_empty() || f[5] == f[9] {
                return;
            }
            // `F`'s place put where `t`'s is, with another op.
            f[7] = f[11];
            f[8] = f[12];
        }
        Out::AHoldOfNoKind => f[13] = 16,
        Out::AHoldsPrefixBeyondTheTarget => {
            f[13] = 1;
            f[14] = f[9] + 1;
        }
        Out::APrefixWithoutAHold => {
            f[13] = 0;
            f[14] = 1;
        }
    }
    if out == Out::ChainOverQuota && chain.is_empty() {
        return;
    }
    let mut bytes = vec![0u8; len];
    assert!(entry_put(&mut bytes, &f, &chain));
    let read = entry_get(&bytes, bounds);
    assert_eq!(read, None, "{out:?}: {f:?} {chain:?} {bounds:?}");
}

/// Found by the fuzzer (`wal_blocks`): ops at the edge of their width must
/// be compared without arithmetic that overflows.
#[test]
fn an_entry_with_ops_at_the_edge_is_parsed_without_a_panic() {
    // The last op a log takes is `u64::MAX - 1`: the one after it is
    // never appended.
    let last = u128::from(u64::MAX - 1);
    for begin in [1, last] {
        // identity, born, the beginning, then `F` and `t` at the last op,
        // both ending at block 2 of the one chunk.
        let fields: EntryFields = [7, 1, begin, 9, 0, last, 5, 0, 2, last, 5, 0, 2, 1, last];
        let mut bytes = vec![0u8; entry_len(2).unwrap_or(0)];
        assert!(entry_put(&mut bytes, &fields, &[(3, 0)]));
        let read = entry_get(&bytes, [2, 8, 8]);
        assert_eq!(read, Some(Some((fields, 1))), "a log beginning at {begin}");
    }
}

/// An op at `u64::MAX` is one no append makes: an entry whose `F` and `t`
/// name it, else whole, is no entry, so no opening walks past it.
#[test]
fn an_entry_with_an_op_no_append_makes_is_no_entry() {
    let top = u128::from(u64::MAX);
    for begin in [1, top] {
        let fields: EntryFields = [7, 1, begin, 9, 0, top, 5, 0, 2, top, 5, 0, 2, 0, 0];
        let mut bytes = vec![0u8; entry_len(2).unwrap_or(0)];
        assert!(entry_put(&mut bytes, &fields, &[(3, 0)]));
        let read = entry_get(&bytes, [2, 8, 8]);
        assert_eq!(read, None, "`t` at u64::MAX, from {begin}");
    }
}

#[hegel::test]
fn an_empty_slots_entry_holds_no_log(tc: TestCase) {
    let quota = between(&tc, 0, 12);
    let bytes = vec![0u8; entry_len(quota).unwrap_or(0)];
    assert_eq!(entry_get(&bytes, [quota, 8, 8]), Some(None));
    // Fewer bytes than the quota's entry are no entry.
    assert_eq!(entry_get(&bytes[..bytes.len() - 1], [quota, 8, 8]), None);
}

/// The edges, one at a time.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Edge {
    /// `F` at the beginning with a sum other than the beginning's parent,
    /// in a log that owns chunks (`ops_hold`'s `sums_hold`).
    FlushedSumNotTheParent,
    /// A chunk of the chain, not its last, used for more blocks than a
    /// chunk has (`chain_holds`'s `used_holds`).
    LinkUsedPastItsChunk,
    /// The beginning at its chunk's end, where no entry can lie.
    BeginningAtTheChunksEnd,
}

const EDGES: [Edge; 3] = [
    Edge::FlushedSumNotTheParent,
    Edge::LinkUsedPastItsChunk,
    Edge::BeginningAtTheChunksEnd,
];

#[hegel::test(test_cases = 300)]
fn an_entry_just_over_an_edge_is_not_taken(tc: TestCase) {
    let (mut f, mut chain, bounds) = extent(&tc);
    let edge = tc.draw(gs::sampled_from(EDGES.to_vec()));
    let chunk_blocks = bounds[2];
    match edge {
        Edge::FlushedSumNotTheParent => {
            // `F` is at the beginning: the op before it, and its place.
            if chain.is_empty() || f[5] + 1 != f[2] {
                return;
            }
            f[6] = f[3] ^ 1;
        }
        Edge::LinkUsedPastItsChunk => {
            if chain.len() < 2 {
                return;
            }
            chain[0].1 = chunk_blocks + 1;
        }
        Edge::BeginningAtTheChunksEnd => {
            if chain.len() < 2 || f[7] == 0 {
                return;
            }
            // The first chunk used whole, and the beginning after it.
            chain[0].1 = chunk_blocks;
            f[4] = u128::from(chunk_blocks);
        }
    }
    let len = entry_len(bounds[0]).unwrap_or(0);
    let mut bytes = vec![0u8; len];
    assert!(entry_put(&mut bytes, &f, &chain));
    let read = entry_get(&bytes, bounds);
    assert_eq!(read, None, "{edge:?}: {f:?} {chain:?} {bounds:?}");
}
