// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What the set itself writes to the pool, as bytes: the pool's header and
//! a chunk's header (contract C4), and the helpers every such block
//! shares. Everything is little-endian. A block of the header, the table
//! or a record ends in a CRC-64/NVME of everything before it, so a write
//! torn at any sector fails its check.

use crate::geometry::TAIL_SUM;
use crate::{LogClass, WalConfig, CLASSES_MOST};
use longshore_crc::crc64_nvme;

/// A `u32` at `at`.
pub(crate) fn u32_at(bytes: &[u8], at: usize) -> u32 {
    let mut b = [0u8; 4];
    b.copy_from_slice(&bytes[at..at + 4]);
    u32::from_le_bytes(b)
}

/// A `u64` at `at`.
pub(crate) fn u64_at(bytes: &[u8], at: usize) -> u64 {
    let mut b = [0u8; 8];
    b.copy_from_slice(&bytes[at..at + 8]);
    u64::from_le_bytes(b)
}

/// A `u128` at `at`.
pub(crate) fn u128_at(bytes: &[u8], at: usize) -> u128 {
    let mut b = [0u8; 16];
    b.copy_from_slice(&bytes[at..at + 16]);
    u128::from_le_bytes(b)
}

/// Write a `u32` at `at`.
pub(crate) fn put_u32(bytes: &mut [u8], at: usize, v: u32) {
    bytes[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

/// Write a `u64` at `at`.
pub(crate) fn put_u64(bytes: &mut [u8], at: usize, v: u64) {
    bytes[at..at + 8].copy_from_slice(&v.to_le_bytes());
}

/// Write a `u128` at `at`.
pub(crate) fn put_u128(bytes: &mut [u8], at: usize, v: u128) {
    bytes[at..at + 16].copy_from_slice(&v.to_le_bytes());
}

/// End `bytes` with the checksum of everything before its last eight.
pub(crate) fn seal_tail(bytes: &mut [u8]) {
    let at = bytes.len() - TAIL_SUM as usize;
    let sum = crc64_nvme(&bytes[..at]);
    put_u64(bytes, at, sum);
}

/// Whether `bytes` ends with the checksum of everything before it.
pub(crate) fn tail_holds(bytes: &[u8]) -> bool {
    let Some(at) = bytes.len().checked_sub(TAIL_SUM as usize) else {
        return false;
    };
    u64_at(bytes, at) == crc64_nvme(&bytes[..at])
}

const POOL_MAGIC: u64 = u64::from_le_bytes(*b"LSWALPL2");
const POOL_VERSION: u32 = 1;
/// Bytes of one class in the pool's header.
const CLASS_BYTES: usize = 24;
const CLASSES_AT: usize = 40;

/// What reading the pool's header found.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PoolCheck {
    /// The header is this plan's and this format's.
    Ours,
    /// Not a header: the magic or the checksum is wrong.
    NotAPool,
    /// A header of another plan or another format.
    Mismatch,
}

/// Write the pool's header for `config` and the format tagged `tag` into
/// the block `out`.
pub(crate) fn put_pool(out: &mut [u8], config: &WalConfig, tag: u64) {
    out.fill(0);
    let g = &config.geometry;
    put_u64(out, 0, POOL_MAGIC);
    put_u32(out, 8, POOL_VERSION);
    put_u32(out, 12, g.block);
    put_u64(out, 16, tag);
    put_u32(out, 24, g.chunk_blocks);
    put_u32(out, 28, g.chunks);
    put_u32(out, 32, config.sizes.class_count);
    for (i, class) in config.sizes.classes().iter().enumerate() {
        let at = CLASSES_AT + i * CLASS_BYTES;
        put_u32(out, at, class.logs);
        put_u32(out, at + 4, class.entry_max);
        put_u64(out, at + 8, class.window_bytes);
        put_u32(out, at + 16, class.chunks);
        put_u32(out, at + 20, class.entries);
    }
    seal_tail(out);
}

/// Check the block `block` as the header of a pool of `config` and the
/// format tagged `tag`.
pub(crate) fn check_pool(block: &[u8], config: &WalConfig, tag: u64) -> PoolCheck {
    let short = block.len() < CLASSES_AT + CLASSES_MOST * CLASS_BYTES + TAIL_SUM as usize;
    if short || !tail_holds(block) || u64_at(block, 0) != POOL_MAGIC {
        return PoolCheck::NotAPool;
    }
    let g = &config.geometry;
    let count = u32_at(block, 32);
    let same = u32_at(block, 8) == POOL_VERSION
        && u32_at(block, 12) == g.block
        && u64_at(block, 16) == tag
        && u32_at(block, 24) == g.chunk_blocks
        && u32_at(block, 28) == g.chunks
        && count == config.sizes.class_count
        && count as usize <= CLASSES_MOST;
    if !same {
        return PoolCheck::Mismatch;
    }
    for (i, class) in config.sizes.classes().iter().enumerate() {
        let at = CLASSES_AT + i * CLASS_BYTES;
        let read = LogClass {
            logs: u32_at(block, at),
            entry_max: u32_at(block, at + 4),
            window_bytes: u64_at(block, at + 8),
            chunks: u32_at(block, at + 16),
            entries: u32_at(block, at + 20),
        };
        if read != *class {
            return PoolCheck::Mismatch;
        }
    }
    PoolCheck::Ours
}

const CHUNK_MAGIC: u64 = u64::from_le_bytes(*b"LSWALCH2");
/// Bytes of a chunk's header that carry anything; the rest of its block is
/// zero.
const CHUNK_BYTES: usize = 56;

/// A chunk's header: who owns it and where it stands in the owner's chain.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct ChunkHead {
    /// The owning log's slot.
    pub(crate) slot: u32,
    /// The owning log's identity.
    pub(crate) identity: u64,
    /// The log's epoch when the chunk was opened.
    pub(crate) epoch: u64,
    /// The chunk's sequence number in the owner's chain; not 0.
    pub(crate) seq: u32,
    /// The first op the chunk holds.
    pub(crate) first_op: u64,
    /// The blocks of the chunk before it that were used when this one was
    /// opened: where that chunk's entries end.
    pub(crate) prev_end: u32,
}

/// Write `head` into the block `out`.
pub(crate) fn put_chunk(out: &mut [u8], head: &ChunkHead) {
    out.fill(0);
    put_u64(out, 0, CHUNK_MAGIC);
    put_u32(out, 8, head.slot);
    put_u32(out, 12, head.seq);
    put_u64(out, 16, head.identity);
    put_u64(out, 24, head.epoch);
    put_u64(out, 32, head.first_op);
    put_u32(out, 40, head.prev_end);
    let sum = crc64_nvme(&out[..CHUNK_BYTES - 8]);
    put_u64(out, CHUNK_BYTES - 8, sum);
}

/// The chunk header in `block`, if it holds one.
pub(crate) fn chunk_of(block: &[u8]) -> Option<ChunkHead> {
    if block.len() < CHUNK_BYTES || u64_at(block, 0) != CHUNK_MAGIC {
        return None;
    }
    if u64_at(block, CHUNK_BYTES - 8) != crc64_nvme(&block[..CHUNK_BYTES - 8]) {
        return None;
    }
    let seq = u32_at(block, 12);
    if seq == 0 {
        return None;
    }
    Some(ChunkHead {
        slot: u32_at(block, 8),
        seq,
        identity: u64_at(block, 16),
        epoch: u64_at(block, 24),
        first_op: u64_at(block, 32),
        prev_end: u32_at(block, 40),
    })
}
