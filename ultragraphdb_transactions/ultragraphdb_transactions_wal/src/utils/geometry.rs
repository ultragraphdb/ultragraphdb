// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Where everything lies in the pool file (contract C4): copy 0 of the
//! header, of every table block and of every log slot's record; then the
//! chunks; then copy 1 of each, in the same order. The two copies of
//! anything lie on either side of the chunks, so no one write that lands
//! in the wrong place covers both. Places are in blocks.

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
