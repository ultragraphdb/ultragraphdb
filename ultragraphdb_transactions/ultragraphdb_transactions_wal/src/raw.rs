// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What opening parses from the pool, as plain functions over bytes, for
//! the fuzzer and the property tests. Not part of the API: opening reads
//! these blocks from a disk it does not control, so each parser is run
//! against arbitrary bytes, and against its own writer.

use crate::disk::{check_pool, chunk_of, put_chunk, put_pool, ChunkHead, PoolCheck};
use crate::record::{area_max, area_of, put_record, record_of, At, Record};
use crate::table::{put_shown, seal_table, shown_of, start_table, table_seq, Shown};
use crate::WalConfig;

/// The fields of a chunk's header: slot, identity, epoch, sequence number,
/// first op, and the blocks used of the chunk before.
pub type ChunkFields = [u64; 6];

/// The fields of a record that are the log's own: the copy's number,
/// slot, class, identity, epoch, the beginning's op and parent, the
/// beginning's sequence number and offset, the cut's, the floor's table
/// number and `flushed`, and whether the log was removed (0 or 1).
pub type RecordFields = [u128; 14];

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

/// Write a chunk's header; whether the fields fit theirs.
pub fn chunk_put(out: &mut [u8], f: ChunkFields) -> bool {
    let (Ok(slot), Ok(seq), Ok(prev_end)) = (
        u32::try_from(f[0]),
        u32::try_from(f[3]),
        u32::try_from(f[5]),
    ) else {
        return false;
    };
    let head = ChunkHead {
        slot,
        identity: f[1],
        epoch: f[2],
        seq,
        first_op: f[4],
        prev_end,
    };
    put_chunk(out, &head);
    true
}

/// The chunk header in `block`, if it holds one.
pub fn chunk_get(block: &[u8]) -> Option<ChunkFields> {
    let h = chunk_of(block)?;
    Some([
        u64::from(h.slot),
        h.identity,
        h.epoch,
        u64::from(h.seq),
        h.first_op,
        u64::from(h.prev_end),
    ])
}

/// Bytes of the user's area in a record of `block` bytes.
pub fn record_area(block: u32) -> u32 {
    area_max(block)
}

/// Write a record with the user's `area`; whether the fields fit theirs
/// and the area fits the block.
pub fn record_put(out: &mut [u8], f: RecordFields, area: &[u8]) -> bool {
    let low = |v: u128| u32::try_from(v).ok();
    let wide = |v: u128| u64::try_from(v).ok();
    let block = u32::try_from(out.len()).unwrap_or(u32::MAX);
    let fields = (|| {
        Some(Record {
            seq: wide(f[0])?,
            slot: low(f[1])?,
            class: low(f[2])?,
            identity: wide(f[3])?,
            epoch: wide(f[4])?,
            begin_op: wide(f[5])?,
            begin_parent: f[6],
            begin: At {
                seq: low(f[7])?,
                off: low(f[8])?,
            },
            cut: At {
                seq: low(f[9])?,
                off: low(f[10])?,
            },
            floor_seq: wide(f[11])?,
            floor_flushed: wide(f[12])?,
            removed: match f[13] {
                0 => false,
                1 => true,
                _ => return None,
            },
            area_len: u32::try_from(area.len()).ok()?,
        })
    })();
    match fields {
        Some(record) if record.area_len <= area_max(block) && area_max(block) > 0 => {
            put_record(out, &record, area);
            true
        }
        Some(_) | None => false,
    }
}

/// The record in `block` and its user's area, if the block holds one.
pub fn record_get(block: &[u8]) -> Option<(RecordFields, &[u8])> {
    let r = record_of(block)?;
    let fields = [
        u128::from(r.seq),
        u128::from(r.slot),
        u128::from(r.class),
        u128::from(r.identity),
        u128::from(r.epoch),
        u128::from(r.begin_op),
        r.begin_parent,
        u128::from(r.begin.seq),
        u128::from(r.begin.off),
        u128::from(r.cut.seq),
        u128::from(r.cut.off),
        u128::from(r.floor_seq),
        u128::from(r.floor_flushed),
        u128::from(r.removed),
    ];
    Some((fields, area_of(block, &r)))
}

/// Bytes a copy of a flush table of `logs` entries needs before it is
/// rounded up to blocks.
pub fn table_bytes(logs: u32) -> usize {
    use crate::geometry::{TABLE_ENTRY, TABLE_HEAD, TAIL_SUM};
    (TABLE_HEAD + TAIL_SUM) as usize + logs as usize * TABLE_ENTRY as usize
}

/// Write a copy of the flush table numbered `seq`, each entry a log's
/// `flushed` and its target; whether `out` holds it.
pub fn table_put(out: &mut [u8], seq: u64, entries: &[(u64, u64)]) -> bool {
    let Ok(logs) = u32::try_from(entries.len()) else {
        return false;
    };
    if out.len() < table_bytes(logs) {
        return false;
    }
    start_table(out, seq, logs);
    for (slot, &(flushed, target)) in (0u32..).zip(entries) {
        put_shown(out, slot, Shown { flushed, target });
    }
    seal_table(out);
    true
}

/// The number of the table copy in `copy`, if it is one of `logs` entries.
pub fn table_get(copy: &[u8], logs: u32) -> Option<u64> {
    if copy.len() < table_bytes(logs) {
        return None;
    }
    table_seq(copy, logs)
}

/// Log slot `slot`'s `flushed` and target in a copy [`table_get`] took.
pub fn table_entry(copy: &[u8], slot: u32) -> (u64, u64) {
    let shown = shown_of(copy, slot);
    (shown.flushed, shown.target)
}
