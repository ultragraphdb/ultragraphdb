// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! An entry of the table just over one edge of what `entry.rs` takes,
//! each edge one that a mutant of cargo-mutants moved without any other
//! test seeing: the sum at `F` when `F` is the beginning, a chunk of the
//! chain used past its blocks, and the beginning at its chunk's end; and
//! the least block the pool's header is read from.

use super::blocks::extent;
use super::rig::{limits, sizes};
use hegel::TestCase;
use hegel::generators as gs;
use longshore_file::check::must;
use ultragraphdb_transactions_wal::{
    CLASSES_MOST, WalConfig, entry_get, entry_len, entry_put, pool_check, pool_put,
};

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

/// The pool's header is read only from a block that holds every class a
/// plan may have: its head of 40 bytes, 24 bytes for each of
/// [`CLASSES_MOST`] classes, and its checksum of 8 (`disk.rs`'s
/// `check_pool`). A byte fewer is no header, whatever it holds; the
/// least that holds them is one.
#[test]
fn a_header_shorter_than_every_class_it_may_hold_is_no_pool() {
    let (_, config) = must(WalConfig::plan(limits(), sizes()), "the plan");
    let least = 40 + CLASSES_MOST * 24 + 8;
    for (len, found) in [(least - 1, None), (least, Some(true))] {
        let mut block = vec![0u8; len];
        pool_put(&mut block, &config, 7);
        assert_eq!(pool_check(&block, &config, 7), found, "{len} bytes");
    }
}
