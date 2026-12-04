// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A log's record, as bytes (contract C8): one block, written in two
//! copies in turn, ending in a checksum of the whole block.

use crate::disk::{put_u128, put_u32, put_u64, seal_tail, tail_holds, u128_at, u32_at, u64_at};
use crate::geometry::TAIL_SUM;

const MAGIC: u64 = u64::from_le_bytes(*b"LSWALRC2");
/// Bytes of a record before the user's area.
const HEAD: u32 = 112;

/// Bytes of the user's area in a record of `block` bytes.
pub(crate) const fn area_max(block: u32) -> u32 {
    block.saturating_sub(HEAD + TAIL_SUM)
}

/// A place in a log's chain: a chunk's sequence number and a block in it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct At {
    /// The chunk's sequence number in the chain.
    pub(crate) seq: u32,
    /// The block in the chunk.
    pub(crate) off: u32,
}

/// The fields of a log's record that are the log's own.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Record {
    /// The copy's sequence number; the higher of two readable copies is
    /// the record.
    pub(crate) seq: u64,
    /// The log's slot.
    pub(crate) slot: u32,
    /// The log's class.
    pub(crate) class: u32,
    /// The log's identity.
    pub(crate) identity: u64,
    /// The log's epoch: every cut raises it.
    pub(crate) epoch: u64,
    /// The first op of the log.
    pub(crate) begin_op: u64,
    /// The parent of the log's first entry.
    pub(crate) begin_parent: u128,
    /// Where the log's first entry lies, or will.
    pub(crate) begin: At,
    /// Where the present epoch began: entries of the chunk `cut.seq` end
    /// at `cut.off`, and every later chunk is of the present epoch.
    pub(crate) cut: At,
    /// The number of the newest flush table that may hold a `flushed` of
    /// this log older than `floor_flushed`: a table numbered no higher is
    /// not believed for it.
    pub(crate) floor_seq: u64,
    /// The `flushed` set when the floor was.
    pub(crate) floor_flushed: u64,
    /// Whether the log was removed: the slot holds none, and keeps its
    /// epoch for the log added to it next.
    pub(crate) removed: bool,
    /// Bytes of the user's area.
    pub(crate) area_len: u32,
}

/// Write `record` and the user's `area` into the block `out`. `area` is at
/// most [`area_max`] bytes; what is beyond `record.area_len` is not kept.
pub(crate) fn put_record(out: &mut [u8], record: &Record, area: &[u8]) {
    out.fill(0);
    put_u64(out, 0, MAGIC);
    put_u64(out, 8, record.seq);
    put_u32(out, 16, record.slot);
    put_u32(out, 20, record.class);
    put_u64(out, 24, record.identity);
    put_u64(out, 32, record.epoch);
    put_u64(out, 40, record.begin_op);
    put_u128(out, 48, record.begin_parent);
    put_u32(out, 64, record.begin.seq);
    put_u32(out, 68, record.begin.off);
    put_u32(out, 72, record.cut.seq);
    put_u32(out, 76, record.cut.off);
    put_u64(out, 80, record.floor_seq);
    put_u64(out, 88, record.floor_flushed);
    put_u32(out, 96, record.area_len);
    put_u32(out, 100, u32::from(record.removed));
    let len = (record.area_len as usize).min(area.len());
    let at = HEAD as usize;
    out[at..at + len].copy_from_slice(&area[..len]);
    seal_tail(out);
}

/// The record in `block`, if the block holds one; its user's area is
/// [`area_of`].
pub(crate) fn record_of(block: &[u8]) -> Option<Record> {
    if block.len() < (HEAD + TAIL_SUM) as usize || !tail_holds(block) {
        return None;
    }
    if u64_at(block, 0) != MAGIC {
        return None;
    }
    let area_len = u32_at(block, 96);
    let block_len = u32::try_from(block.len()).ok()?;
    if area_len > area_max(block_len) {
        return None;
    }
    let removed = match u32_at(block, 100) {
        0 => false,
        1 => true,
        _ => return None,
    };
    Some(Record {
        seq: u64_at(block, 8),
        slot: u32_at(block, 16),
        class: u32_at(block, 20),
        identity: u64_at(block, 24),
        epoch: u64_at(block, 32),
        begin_op: u64_at(block, 40),
        begin_parent: u128_at(block, 48),
        begin: At {
            seq: u32_at(block, 64),
            off: u32_at(block, 68),
        },
        cut: At {
            seq: u32_at(block, 72),
            off: u32_at(block, 76),
        },
        floor_seq: u64_at(block, 80),
        floor_flushed: u64_at(block, 88),
        removed,
        area_len,
    })
}

/// The user's area of the record in `block`, which [`record_of`] took.
pub(crate) fn area_of<'a>(block: &'a [u8], record: &Record) -> &'a [u8] {
    let at = HEAD as usize;
    &block[at..at + record.area_len as usize]
}
