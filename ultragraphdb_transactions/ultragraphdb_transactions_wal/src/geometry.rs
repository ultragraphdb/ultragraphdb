// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Where everything lies in the pool file (contract C4): the header's two
//! copies, the flush table's two copies, two record blocks a log slot, and
//! the chunks. Places are in blocks.

/// Blocks of the pool's header: two copies of one block.
pub(crate) const HEADER_BLOCKS: u32 = 2;

/// Bytes of a flush table before its entries: magic, sequence number, the
/// count of entries and padding.
pub(crate) const TABLE_HEAD: u32 = 24;
/// Bytes of one entry of the flush table: a log's `flushed` and its
/// barrier's target.
pub(crate) const TABLE_ENTRY: u32 = 16;
/// Bytes of the checksum that ends a copy of the header, the table or a
/// record.
pub(crate) const TAIL_SUM: u32 = 8;

/// Bytes of a log's record before the user's area.
pub(crate) const RECORD_HEAD: u32 = 112;

/// Bytes of the user's area in a record of `block` bytes.
pub(crate) const fn record_area(block: u32) -> u32 {
    block.saturating_sub(RECORD_HEAD + TAIL_SUM)
}

/// The pool's layout, fixed by the plan.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Geometry {
    /// Bytes of a block.
    pub(crate) block: u32,
    /// Blocks of a chunk, its header's among them.
    pub(crate) chunk_blocks: u32,
    /// Chunks of the pool.
    pub(crate) chunks: u32,
    /// Log slots of every class.
    pub(crate) logs: u32,
    /// Blocks of one copy of the flush table.
    pub(crate) table_blocks: u32,
}

impl Geometry {
    /// Blocks one copy of a flush table of `logs` entries takes, with
    /// blocks of `block` bytes.
    pub(crate) fn table_blocks_for(logs: u32, block: u32) -> Option<u32> {
        let bytes = u64::from(logs)
            .checked_mul(u64::from(TABLE_ENTRY))?
            .checked_add(u64::from(TABLE_HEAD + TAIL_SUM))?;
        u32::try_from(bytes.div_ceil(u64::from(block))).ok()
    }

    /// The first block of copy `copy` (0 or 1) of the flush table.
    pub(crate) const fn table_at(&self, copy: u32) -> u64 {
        HEADER_BLOCKS as u64 + copy as u64 * self.table_blocks as u64
    }

    /// The first block of the records.
    pub(crate) const fn records_at(&self) -> u64 {
        self.table_at(2)
    }

    /// The block of copy `copy` (0 or 1) of log slot `slot`'s record.
    pub(crate) const fn record_at(&self, slot: u32, copy: u32) -> u64 {
        self.records_at() + slot as u64 * 2 + copy as u64
    }

    /// The first block of the chunks.
    pub(crate) const fn chunks_at(&self) -> u64 {
        self.records_at() + self.logs as u64 * 2
    }

    /// The first block of chunk `chunk`: its header.
    pub(crate) const fn chunk_at(&self, chunk: u32) -> u64 {
        self.chunks_at() + chunk as u64 * self.chunk_blocks as u64
    }

    /// Blocks of the whole pool file.
    pub(crate) const fn blocks(&self) -> u64 {
        self.chunk_at(self.chunks)
    }

    /// Bytes of the whole pool file.
    pub(crate) const fn bytes(&self) -> u64 {
        self.blocks() * self.block as u64
    }

    /// The byte offset of block `block` of the file.
    pub(crate) const fn offset(&self, block: u64) -> u64 {
        block * self.block as u64
    }

    /// Bytes of a chunk.
    pub(crate) const fn chunk_bytes(&self) -> u64 {
        self.chunk_blocks as u64 * self.block as u64
    }

    /// Blocks an entry of `size` bytes fills.
    pub(crate) const fn blocks_of(&self, size: u32) -> u32 {
        size.div_ceil(self.block)
    }
}
