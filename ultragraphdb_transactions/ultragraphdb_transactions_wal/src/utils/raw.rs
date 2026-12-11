// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What opening parses from the pool, as plain functions over bytes, for
//! the fuzzer and the property tests. Not part of the API: opening reads
//! these blocks from a disk it does not control, so each parser is run
//! against arbitrary bytes, and against its own writer.

use crate::types::bounds::Bounds;
use crate::types::end::End;
use crate::types::entry::Entry;
use crate::types::head::Head;
use crate::types::link::Link;
use crate::types::part::Part;
use crate::types::place::Place;
use crate::types::pool_check::PoolCheck;
use crate::types::record::Record;
use crate::types::wal_config::WalConfig;
use crate::utils::disk::check_pool;
use crate::utils::disk::put_pool;
use crate::utils::entry::entry_of;
use crate::utils::entry::link_of;
use crate::utils::entry::put_entry;
use crate::utils::entry::put_link;
use crate::utils::geometry::RECORD_HEAD;
use crate::utils::geometry::TABLE_HEAD;
use crate::utils::geometry::TAIL_SUM;
use crate::utils::geometry::entry_bytes;
use crate::utils::record::area_max;
use crate::utils::record::area_of;
use crate::utils::record::put_record;
use crate::utils::record::record_of;
use crate::utils::table::block_barrier;
use crate::utils::table::seal_block;
use crate::utils::table::start_block;

/// A log's entry in the table, but for its chain: the identity, `born`,
/// the beginning's op, parent and block, then `F` and `t`, each an op, a
/// `sum`, a position in the chain and a block, then the hold mark and the
/// prefix it was made with.
pub type EntryFields = [u128; 15];

/// What an entry must stay within: its class's chunk quota, the pool's
/// chunks, and the blocks of a chunk.
pub type EntryBounds = [u32; 3];

/// Write the pool's header for `config` and the format tagged `tag`.
pub fn pool_put(out: &mut [u8], config: &WalConfig, tag: u64) {
    put_pool(out, config, tag);
}

/// Whether `block` is the header of a pool of `config` and `tag`: `None`
/// when it is no header at all.
pub fn pool_check(block: &[u8], config: &WalConfig, tag: u64) -> Option<bool> {
    match check_pool(block, config, tag) {
        PoolCheck::Ours => Some(true),
        PoolCheck::Mismatch => Some(false),
        PoolCheck::NotAPool => None,
    }
}

/// End `block` with the checksum of everything before its last eight
/// bytes, as the header, a table block and a record end: so that a
/// fuzzer's edit of such a block is one opening has to judge by what the
/// block says, not by its checksum.
pub fn reseal(block: &mut [u8]) {
    if block.len() >= 8 {
        crate::utils::disk::seal_tail(block);
    }
}

/// Bytes of the user's area in a record of `block` bytes.
pub fn record_area(block: u32) -> u32 {
    area_max(block)
}

/// Write copy `copy` of slot `slot`'s record, numbered `seq`, of the log
/// born at `born`, with the user's `area`; whether the area fits.
pub fn record_put(out: &mut [u8], seq: u64, place: (u32, u32), born: u64, area: &[u8]) -> bool {
    let block = u32::try_from(out.len()).unwrap_or(u32::MAX);
    let Ok(area_len) = u32::try_from(area.len()) else {
        return false;
    };
    if out.len() < (RECORD_HEAD + TAIL_SUM) as usize || area_len > area_max(block) {
        return false;
    }
    let record = Record {
        seq,
        slot: place.0,
        copy: place.1,
        born,
        area_len,
    };
    put_record(out, &record, area);
    true
}

/// The number, the `born` and the user's area of the record in `block`,
/// if it holds copy `place.1` of slot `place.0`'s.
pub fn record_get(block: &[u8], place: (u32, u32)) -> Option<(u64, u64, &[u8])> {
    let r = record_of(block, place.0, place.1)?;
    Some((r.seq, r.born, area_of(block, &r)))
}

/// Bytes of the entry of a log with a quota of `chunks`.
pub fn entry_len(chunks: u32) -> Option<usize> {
    entry_bytes(chunks).map(|n| n as usize)
}

fn bounds(b: EntryBounds) -> Bounds {
    Bounds {
        quota: b[0],
        chunks: b[1],
        chunk_blocks: b[2],
        entries: u64::MAX,
    }
}

fn end_of(f: &EntryFields, at: usize) -> Option<End> {
    Some(End {
        op: u64::try_from(f[at]).ok()?,
        sum: f[at + 1],
        at: Place {
            pos: u32::try_from(f[at + 2]).ok()?,
            off: u32::try_from(f[at + 3]).ok()?,
        },
    })
}

/// Write a live entry with its chain, each link a chunk and its blocks
/// used; whether the fields fit theirs and `out` holds the chain.
pub fn entry_put(out: &mut [u8], f: &EntryFields, chain: &[(u32, u32)]) -> bool {
    let fields = (|| {
        Some(Entry {
            live: true,
            identity: u64::try_from(f[0]).ok()?,
            born: u64::try_from(f[1]).ok()?,
            begin_op: u64::try_from(f[2]).ok()?,
            begin_parent: f[3],
            begin_off: u32::try_from(f[4]).ok()?,
            flushed: end_of(f, 5)?,
            target: end_of(f, 9)?,
            links: u32::try_from(chain.len()).ok()?,
            hold: u32::try_from(f[13]).ok()?,
            hold_prefix: u64::try_from(f[14]).ok()?,
        })
    })();
    let Some(entry) = fields else {
        return false;
    };
    if entry_len(entry.links).is_none_or(|n| out.len() < n) {
        return false;
    }
    put_entry(out, &entry);
    for (i, &(chunk, used)) in (0u32..).zip(chain) {
        put_link(out, i, Link { chunk, used });
    }
    true
}

/// The entry in `bytes`, if they are one that keeps `b`: `None` in the
/// option when its slot holds no log, else its fields and its chain's
/// length.
pub fn entry_get(bytes: &[u8], b: EntryBounds) -> Option<Option<(EntryFields, u32)>> {
    let e = entry_of(bytes, &bounds(b))?;
    if !e.live {
        return Some(None);
    }
    let fields = [
        u128::from(e.identity),
        u128::from(e.born),
        u128::from(e.begin_op),
        e.begin_parent,
        u128::from(e.begin_off),
        u128::from(e.flushed.op),
        e.flushed.sum,
        u128::from(e.flushed.at.pos),
        u128::from(e.flushed.at.off),
        u128::from(e.target.op),
        e.target.sum,
        u128::from(e.target.at.pos),
        u128::from(e.target.at.off),
        u128::from(e.hold),
        u128::from(e.hold_prefix),
    ];
    Some(Some((fields, e.links)))
}

/// Chunk `i` of the chain of an entry [`entry_get`] took, and its blocks
/// used.
pub fn entry_link(bytes: &[u8], i: u32) -> (u32, u32) {
    let link = link_of(bytes, i);
    (link.chunk, link.used)
}

/// Bytes of a table block before its entries, and of the checksum that
/// ends it.
pub const TABLE_EDGES: (usize, usize) = (TABLE_HEAD as usize, TAIL_SUM as usize);

fn head(place: [u32; 4]) -> Head {
    Head {
        index: place[0],
        copy: place[1],
        class: place[2],
        count: place[3],
    }
}

/// Start a table block of barrier `barrier` in the block `out`: `place` is
/// its index, its copy, its class and its count of entries, all empty.
pub fn table_start(out: &mut [u8], barrier: u64, place: [u32; 4]) -> bool {
    if out.len() < TABLE_EDGES.0 + TABLE_EDGES.1 {
        return false;
    }
    start_block(out, barrier, &head(place));
    true
}

/// Finish a table block [`table_start`] started: its checksum.
pub fn table_seal(out: &mut [u8]) {
    seal_block(out);
}

/// The barrier number of the table block in `block`, if it is the one at
/// `place`.
pub fn table_get(block: &[u8], place: [u32; 4]) -> Option<u64> {
    block_barrier(block, &head(place))
}

/// What block `block` of the pool that `config` plans is, for a test that
/// damages one and must know what it damaged; `None` beyond the pool.
pub fn part_at(config: &WalConfig, block: u64) -> Option<Part> {
    let g = &config.geometry;
    let (side, second) = (g.chunks_at(), g.header_at(1));
    let (copy, within) = if block < side {
        (0, block)
    } else if block < second {
        let chunk = (block - side) / u64::from(g.chunk_blocks);
        return u32::try_from(chunk).ok().map(Part::Chunk);
    } else if block < second + side {
        (1, block - second)
    } else {
        return None;
    };
    let within = u32::try_from(within).ok()?;
    let table = g.table_at(0, 0) as u32;
    let records = g.record_at(0, 0) as u32;
    Some(if within < table {
        Part::Header(copy)
    } else if within < records {
        Part::Table(copy, within - table)
    } else {
        Part::Record(copy, within - records)
    })
}
