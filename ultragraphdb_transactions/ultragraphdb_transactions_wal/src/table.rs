// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A block of the table, as bytes (contract C8): the entries of some log
//! slots of one class under a head, ending in a checksum of the whole
//! block. Each block is kept in two copies; a barrier writes its new
//! version to the copy that does not hold the newest.

use crate::disk::{put_u32, put_u64, seal_tail, tail_holds, u32_at, u64_at};
use crate::geometry::{TABLE_HEAD, TAIL_SUM};

const MAGIC: u64 = u64::from_le_bytes(*b"LSWALTB3");

/// What a table block says of itself: where it lies and what it holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Head {
    /// The block's index in the table.
    pub(crate) index: u32,
    /// Its copy, 0 or 1.
    pub(crate) copy: u32,
    /// The class of its entries.
    pub(crate) class: u32,
    /// Its entries.
    pub(crate) count: u32,
}

/// Start a table block in `out`, a whole block: the head of the version
/// barrier `barrier` writes, and every entry empty.
pub(crate) fn start_block(out: &mut [u8], barrier: u64, head: &Head) {
    out.fill(0);
    put_u64(out, 0, MAGIC);
    put_u64(out, 8, barrier);
    put_u32(out, 16, head.index);
    put_u32(out, 20, head.copy);
    put_u32(out, 24, head.class);
    put_u32(out, 28, head.count);
}

/// Finish a block: its checksum.
pub(crate) fn seal_block(out: &mut [u8]) {
    seal_tail(out);
}

/// The barrier number of the table block in `block`, if it is the block
/// `head` describes and its checksum holds. A block written whole to
/// another place, or of another plan, is not taken.
pub(crate) fn block_barrier(block: &[u8], head: &Head) -> Option<u64> {
    if block.len() < (TABLE_HEAD + TAIL_SUM) as usize || !tail_holds(block) {
        return None;
    }
    let read = Head {
        index: u32_at(block, 16),
        copy: u32_at(block, 20),
        class: u32_at(block, 24),
        count: u32_at(block, 28),
    };
    (u64_at(block, 0) == MAGIC && read == *head).then(|| u64_at(block, 8))
}
