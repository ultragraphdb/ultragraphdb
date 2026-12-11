// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A log's record, as bytes (contract C8): the area its user owns, in one
//! block, written in two copies in turn, ending in a checksum of the whole
//! block. It takes no part in where the log begins or ends.

use crate::types::record::Record;
use crate::utils::disk::put_u32;
use crate::utils::disk::put_u64;
use crate::utils::disk::seal_tail;
use crate::utils::disk::tail_holds;
use crate::utils::disk::u32_at;
use crate::utils::disk::u64_at;
use crate::utils::geometry::RECORD_HEAD;
use crate::utils::geometry::TAIL_SUM;

const MAGIC: u64 = u64::from_le_bytes(*b"LSWALRC3");

/// Bytes of the user's area in a record of `block` bytes.
pub(crate) const fn area_max(block: u32) -> u32 {
    block.saturating_sub(RECORD_HEAD + TAIL_SUM)
}

/// Write `record` and the user's `area` into the block `out`. `area` is at
/// most [`area_max`] bytes; what is beyond `record.area_len` is not kept.
pub(crate) fn put_record(out: &mut [u8], record: &Record, area: &[u8]) {
    out.fill(0);
    put_u64(out, 0, MAGIC);
    put_u64(out, 8, record.seq);
    put_u32(out, 16, record.slot);
    put_u32(out, 20, record.copy);
    put_u64(out, 24, record.born);
    put_u32(out, 32, record.area_len);
    let len = (record.area_len as usize).min(area.len());
    let at = RECORD_HEAD as usize;
    out[at..at + len].copy_from_slice(&area[..len]);
    seal_tail(out);
}

/// The record in `block`, if the block holds copy `copy` of slot `slot`'s;
/// its user's area is [`area_of`].
pub(crate) fn record_of(block: &[u8], slot: u32, copy: u32) -> Option<Record> {
    if block.len() < (RECORD_HEAD + TAIL_SUM) as usize || !tail_holds(block) {
        return None;
    }
    let record = Record {
        seq: u64_at(block, 8),
        slot: u32_at(block, 16),
        copy: u32_at(block, 20),
        born: u64_at(block, 24),
        area_len: u32_at(block, 32),
    };
    let block_len = u32::try_from(block.len()).ok()?;
    let ours = u64_at(block, 0) == MAGIC && record.slot == slot && record.copy == copy;
    (ours && record.area_len <= area_max(block_len)).then_some(record)
}

/// The user's area of the record in `block`, which [`record_of`] took.
pub(crate) fn area_of<'a>(block: &'a [u8], record: &Record) -> &'a [u8] {
    let at = RECORD_HEAD as usize;
    &block[at..at + record.area_len as usize]
}
