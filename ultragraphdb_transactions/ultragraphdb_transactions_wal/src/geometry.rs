// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Where everything lies in the pool file (contract C4): copy 0 of the
//! header, of every table block and of every log slot's record; then the
//! chunks; then copy 1 of each, in the same order. The two copies of
//! anything lie on either side of the chunks, so no one write that lands
//! in the wrong place covers both. Places are in blocks.

use crate::sizes::{WalSizes, CLASSES_MOST};

/// Blocks of one copy of the pool's header.
pub(crate) const HEADER_BLOCKS: u32 = 1;

/// Bytes of a table block before its entries: magic, the barrier's number,
/// the block's index, its copy, its class and its count of entries.
pub(crate) const TABLE_HEAD: u32 = 32;
/// Bytes of a log's entry before its chain.
pub(crate) const ENTRY_HEAD: u32 = 128;
/// Bytes of one chunk of a chain in a log's entry: its number and the
/// blocks used of it.
pub(crate) const ENTRY_LINK: u32 = 8;
/// Bytes of the checksum that ends a copy of the header, a table block or
/// a record.
pub(crate) const TAIL_SUM: u32 = 8;

/// Bytes of a log's record before the user's area.
pub(crate) const RECORD_HEAD: u32 = 40;

/// Bytes of the user's area in a record of `block` bytes.
pub(crate) const fn record_area(block: u32) -> u32 {
    block.saturating_sub(RECORD_HEAD + TAIL_SUM)
}

/// Bytes of the table entry of a log with a quota of `chunks`.
pub(crate) const fn entry_bytes(chunks: u32) -> Option<u32> {
    match chunks.checked_mul(ENTRY_LINK) {
        Some(links) => links.checked_add(ENTRY_HEAD),
        None => None,
    }
}

/// One class's share of the table.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Share {
    /// The class's first log slot.
    pub(crate) first_slot: u32,
    /// Its log slots.
    pub(crate) logs: u32,
    /// Its chunk quota.
    pub(crate) quota: u32,
    /// Bytes of one of its entries.
    pub(crate) entry: u32,
    /// Entries in one table block.
    pub(crate) per_block: u32,
    /// Its first table block.
    pub(crate) first_block: u32,
    /// Its table blocks.
    pub(crate) blocks: u32,
}

impl Share {
    pub(crate) const NONE: Share = Share {
        first_slot: 0,
        logs: 0,
        quota: 0,
        entry: 0,
        per_block: 0,
        first_block: 0,
        blocks: 0,
    };
}

/// The pool's layout, fixed by the plan.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Geometry {
    /// Bytes of a block.
    pub(crate) block: u32,
    /// Blocks of a chunk.
    pub(crate) chunk_blocks: u32,
    /// Chunks of the pool.
    pub(crate) chunks: u32,
    /// Log slots of every class.
    pub(crate) logs: u32,
    /// Blocks of one copy of the table.
    pub(crate) table_blocks: u32,
    /// Each class's share of the table.
    pub(crate) shares: [Share; CLASSES_MOST],
    /// Classes.
    pub(crate) classes: u32,
}

/// Where a log slot's entry lies in the table.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Seat {
    /// The slot's class.
    pub(crate) class: u32,
    /// The table block.
    pub(crate) block: u32,
    /// The entry's first byte in the block.
    pub(crate) at: u32,
    /// The entry's bytes.
    pub(crate) len: u32,
}

impl Geometry {
    /// The layout for `sizes` with blocks of `block` bytes and chunks of
    /// `chunk_blocks`; `None` when a class's entry does not fit a table
    /// block or a count overflows.
    pub(crate) fn new(block: u32, chunk_blocks: u32, sizes: &WalSizes) -> Option<Geometry> {
        let room = block.checked_sub(TABLE_HEAD + TAIL_SUM)?;
        let mut shares = [Share::NONE; CLASSES_MOST];
        let (mut slot, mut at) = (0u32, 0u32);
        for (share, class) in shares.iter_mut().zip(sizes.classes()) {
            let entry = entry_bytes(class.chunks)?;
            let per_block = room / entry;
            if per_block == 0 {
                return None;
            }
            let blocks = class.logs.div_ceil(per_block);
            *share = Share {
                first_slot: slot,
                logs: class.logs,
                quota: class.chunks,
                entry,
                per_block,
                first_block: at,
                blocks,
            };
            slot = slot.checked_add(class.logs)?;
            at = at.checked_add(blocks)?;
        }
        Some(Geometry {
            block,
            chunk_blocks,
            chunks: sizes.chunks,
            logs: slot,
            table_blocks: at,
            shares,
            classes: sizes.class_count,
        })
    }

    /// The shares of the classes there are.
    pub(crate) fn shares(&self) -> &[Share] {
        &self.shares[..(self.classes as usize).min(CLASSES_MOST)]
    }

    /// Where log slot `slot`'s entry lies; `None` for a slot there is not.
    pub(crate) fn seat(&self, slot: u32) -> Option<Seat> {
        for (class, share) in (0u32..).zip(self.shares()) {
            let Some(nth) = slot.checked_sub(share.first_slot) else {
                continue;
            };
            if nth < share.logs {
                return Some(Seat {
                    class,
                    block: share.first_block + nth / share.per_block,
                    at: TABLE_HEAD + (nth % share.per_block) * share.entry,
                    len: share.entry,
                });
            }
        }
        None
    }

    /// The class of table block `index`, its first log slot and how many
    /// entries it holds; `None` for a block there is not.
    pub(crate) fn seats(&self, index: u32) -> Option<(u32, u32, u32)> {
        for (class, share) in (0u32..).zip(self.shares()) {
            let Some(nth) = index.checked_sub(share.first_block) else {
                continue;
            };
            if nth < share.blocks {
                let first = nth * share.per_block;
                let count = share.per_block.min(share.logs - first);
                return Some((class, share.first_slot + first, count));
            }
        }
        None
    }

    /// Blocks of one copy of what the set keeps beside the chunks: the
    /// header, the table and the records.
    const fn side(&self) -> u64 {
        HEADER_BLOCKS as u64 + self.table_blocks as u64 + self.logs as u64
    }

    /// The first block of copy `copy` (0 or 1) of the set's own blocks:
    /// before the chunks, or after them.
    const fn side_at(&self, copy: u32) -> u64 {
        if copy == 0 {
            0
        } else {
            self.side() + self.chunks as u64 * self.chunk_blocks as u64
        }
    }

    /// The block of copy `copy` (0 or 1) of the pool's header.
    pub(crate) const fn header_at(&self, copy: u32) -> u64 {
        self.side_at(copy)
    }

    /// The block of copy `copy` (0 or 1) of table block `index`.
    pub(crate) const fn table_at(&self, copy: u32, index: u32) -> u64 {
        self.side_at(copy) + HEADER_BLOCKS as u64 + index as u64
    }

    /// The block of copy `copy` (0 or 1) of log slot `slot`'s record.
    pub(crate) const fn record_at(&self, slot: u32, copy: u32) -> u64 {
        self.side_at(copy) + HEADER_BLOCKS as u64 + self.table_blocks as u64 + slot as u64
    }

    /// The first block of the chunks.
    pub(crate) const fn chunks_at(&self) -> u64 {
        self.side()
    }

    /// The first block of chunk `chunk`.
    pub(crate) const fn chunk_at(&self, chunk: u32) -> u64 {
        self.chunks_at() + chunk as u64 * self.chunk_blocks as u64
    }

    /// Blocks of the whole pool file.
    pub(crate) const fn blocks(&self) -> u64 {
        self.chunk_at(self.chunks) + self.side()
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
