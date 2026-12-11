// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The campaigns, and the pool and simulated disk an explored run is on:
//! three logs in a pool of six chunks, two of them in one block of the
//! table and one in another, being of two classes, with chunks and
//! entries as small as the plan takes, so that a few appends fill a
//! chunk, a few more a log's quota, and a world is copied and digested
//! for little.

use super::rig::Rig;
use longshore_common::io::{Completions, Limits};
use longshore_common::sim::choose::Chooser;
use longshore_common::sim::{DiskConfig, Faults, SimIo};
use longshore_file::check::{Spy, must};
use ultragraphdb_transactions_wal::raw::{Part, part_at};
use ultragraphdb_transactions_wal::{Extents, LogClass, Logs, WalConfig, WalSizes};

/// What a campaign does to the set between its operations.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Campaign {
    /// Closes and reopens.
    Clean,
    /// Power losses.
    Power,
    /// Syncs that fail, and power losses.
    Syncs,
    /// A bit flipped on the medium of a closed pool, anywhere in it.
    Bits,
    /// Entry writes that the disk loses, tears or puts elsewhere, and
    /// reports done (W11).
    Silent,
    /// Operations the disk reports failed, before or after they took
    /// effect, cut short, torn or lost; and power losses.
    Errors,
    /// The process ended with what it wrote kept.
    Exits,
    /// The power lost, and lost again while the pool is being opened.
    Opening,
    /// Power losses on a disk whose sectors are an eighth of the pool's
    /// block, so that a block can be torn within itself (*What a torn
    /// block costs*).
    Sectors,
}

impl Campaign {
    /// Every campaign, by the name `WAL_MODEL` gives it.
    pub const ALL: [Campaign; 9] = [
        Campaign::Clean,
        Campaign::Power,
        Campaign::Syncs,
        Campaign::Bits,
        Campaign::Silent,
        Campaign::Errors,
        Campaign::Exits,
        Campaign::Opening,
        Campaign::Sectors,
    ];
}

/// Bytes of a block of an explored pool, and of a sector of its disk: a
/// block is written whole or not at all (C1).
pub const BLOCK: u32 = 4096;
/// Blocks of a chunk: two entries fill it.
pub const CHUNK_BLOCKS: u32 = 2;
/// Chunks of the pool: every log's quota, and none to spare.
pub const CHUNKS: u32 = 6;
/// Log slots: two of the first class, in the table's first block, and one
/// of the second, in its second.
pub const SLOTS: usize = 3;
/// Blocks of one copy of the table.
pub const TABLE_BLOCKS: u32 = 2;
/// Bytes of an entry an explored run appends: a header and a body of one
/// byte; or, where its entries are wide, of a block and a byte, so that
/// an entry lies in two blocks and a write of it can be torn.
pub const fn entry_bytes(wide: bool) -> u32 {
    if wide { BLOCK + 65 } else { 65 }
}
/// The buffers an explored run keeps: two a slot to append from, one to
/// read into and one to repair from.
pub const BUFFERS: usize = 2 * SLOTS + 2;

/// The slots of each class: its first, and how many.
pub const CLASSES: [(usize, usize); 2] = [(0, 2), (2, 1)];

/// The pool's sizes: a log owns two chunks, so four entries fill it, or
/// two wide ones; it may have two entries appended and not flushed; four
/// entry writes are in flight at most, and two logs walked at once.
pub fn sizes(wide: bool) -> WalSizes {
    let block = u64::from(BLOCK);
    let entry = if wide { 2 * BLOCK } else { BLOCK };
    let class = |logs: u32| {
        LogClass::new(logs, entry, 2 * u64::from(entry))
            .with_chunks(2)
            .with_entries(8)
    };
    WalSizes::new(u64::from(CHUNK_BLOCKS) * block, CHUNKS)
        .with_class(class(2))
        .with_class(class(1))
        .with_writes(4)
        .with_reads(2)
        .with_spans(1)
}

/// The backend's limits before the set's plan: buffers of two blocks.
fn limits() -> Limits {
    Limits::BASE
        .with_buffers(1)
        .with_buffer_size(2 * BLOCK)
        .with_small_buffer_size(1024)
        .with_aligned_buffers(u32::try_from(BUFFERS).unwrap_or(0))
        .with_aligned_buffer_size(2 * BLOCK)
        .with_block_size(BLOCK)
}

/// Blocks of one copy of what the pool keeps beside its chunks: its
/// header, its table and a record a slot (C4).
const SIDE: u64 = 1 + TABLE_BLOCKS as u64 + SLOTS as u64;

/// The first byte of copy `copy` of the pool's side blocks.
const fn side_at(copy: u64) -> u64 {
    copy * (SIDE + CHUNKS as u64 * CHUNK_BLOCKS as u64) * BLOCK as u64
}

/// The first byte of copy `copy` of the pool's header.
pub const fn header_at(copy: u64) -> u64 {
    side_at(copy)
}

/// The first byte of copy `copy` of table block `index`.
pub const fn table_at(copy: u64, index: u64) -> u64 {
    side_at(copy) + (1 + index) * BLOCK as u64
}

/// The first byte of copy `copy` of the record of the log in `slot`.
pub const fn record_at(copy: u64, slot: u64) -> u64 {
    side_at(copy) + (1 + TABLE_BLOCKS as u64 + slot) * BLOCK as u64
}

/// Where C4 places a pool's parts, block by block: its header, `tables`
/// table blocks and a record for each of `slots` slots; then `chunks`
/// chunks of `chunk_blocks` blocks; then the header, the table blocks and
/// the records again. The model's own statement of the layout, which the
/// set's is held to (`the_explored_pools_layout_is_the_sets`), so the
/// model never asks the set where a byte it damaged lies.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct Layout {
    pub tables: u64,
    pub slots: u64,
    pub chunk_blocks: u64,
    pub chunks: u64,
}

impl Layout {
    /// Blocks of one copy of the side: the header, the table, the records.
    const fn side(self) -> u64 {
        1 + self.tables + self.slots
    }

    /// Blocks of the pool.
    pub const fn blocks(self) -> u64 {
        2 * self.side() + self.chunks * self.chunk_blocks
    }

    /// What block `block` of the pool is; `None` beyond it.
    pub fn part(self, block: u64) -> Option<Part> {
        let (side, second) = (self.side(), self.side() + self.chunks * self.chunk_blocks);
        let (copy, within) = if block < side {
            (0, block)
        } else if block < second {
            let chunk = (block - side) / self.chunk_blocks;
            return u32::try_from(chunk).ok().map(Part::Chunk);
        } else if block < second + side {
            (1, block - second)
        } else {
            return None;
        };
        let at = |n: u64| u32::try_from(n).ok();
        if within == 0 {
            Some(Part::Header(copy))
        } else if within < 1 + self.tables {
            at(within - 1).map(|t| Part::Table(copy, t))
        } else {
            at(within - 1 - self.tables).map(|r| Part::Record(copy, r))
        }
    }
}

/// The explored pool's layout: one table block a class, as each holds
/// fewer slots than a block takes entries.
pub const EXPLORED: Layout = Layout {
    tables: TABLE_BLOCKS as u64,
    slots: SLOTS as u64,
    chunk_blocks: CHUNK_BLOCKS as u64,
    chunks: CHUNKS as u64,
};

#[test]
fn the_explored_pools_layout_is_the_sets() {
    for wide in [false, true] {
        let (_, config) = must(WalConfig::plan(limits(), sizes(wide)), "the plan");
        assert_eq!(config.pool_bytes(), EXPLORED.blocks() * u64::from(BLOCK));
        for block in 0..=EXPLORED.blocks() {
            assert_eq!(
                EXPLORED.part(block),
                part_at(&config, block),
                "block {block}"
            );
        }
    }
}

/// A set for an exploration, every decision of its simulator answered by
/// `chooser`, on a disk with room for the pool and what a short run
/// writes before a sync; its logs take entries of two blocks if `wide`.
pub fn explored_rig(chooser: Chooser, wide: bool) -> Rig {
    let disk = DiskConfig::BASE
        .with_max_files(2)
        .with_max_dirs(2)
        .with_max_bytes_per_file(96 << 10)
        .with_max_name_len(16)
        .with_write_log_entries(64)
        .with_write_log_bytes(160 << 10)
        .with_read_error_sectors(4)
        .with_sector_size(BLOCK);
    let (limits, config) = must(WalConfig::plan(limits(), sizes(wide)), "the plan");
    let mut sim = SimIo::with_chooser(limits, 1, Faults::NONE, chooser);
    sim.setup_disk(disk);
    let io = Spy::new(sim, 64);
    let mut x = Extents::new(limits.aligned(0), limits.aligned_buffers());
    let logs = must(Logs::new(config, &limits, &mut x), "the set");
    Rig {
        io,
        logs,
        x,
        config,
        out: Completions::new(64),
        events: Vec::with_capacity(16),
        block: BLOCK,
        synced: None,
    }
}
