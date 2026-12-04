// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The flush table, as bytes (contract C8): for every log slot, its
//! `flushed` and the target the barrier that writes the table takes it
//! to, in two copies taken in turn, each ending in a checksum of the whole
//! copy.

use crate::disk::{put_u32, put_u64, seal_tail, tail_holds, u32_at, u64_at};
use crate::geometry::{TABLE_ENTRY, TABLE_HEAD, TAIL_SUM};

const MAGIC: u64 = u64::from_le_bytes(*b"LSWALFT2");

/// What the table holds of one log.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct Shown {
    /// A `flushed` the log had reported.
    pub(crate) flushed: u64,
    /// The target of the barrier that wrote the table: the most it can
    /// have reported.
    pub(crate) target: u64,
}

/// Start a copy of the table in `out`, the copy's whole blocks, with
/// sequence number `seq` and room for `logs` entries, all 0.
pub(crate) fn start_table(out: &mut [u8], seq: u64, logs: u32) {
    out.fill(0);
    put_u64(out, 0, MAGIC);
    put_u64(out, 8, seq);
    put_u32(out, 16, logs);
}

fn entry_at(slot: u32) -> usize {
    TABLE_HEAD as usize + slot as usize * TABLE_ENTRY as usize
}

/// Set log slot `slot`'s entry in a copy that [`start_table`] started.
pub(crate) fn put_shown(out: &mut [u8], slot: u32, shown: Shown) {
    let at = entry_at(slot);
    put_u64(out, at, shown.flushed);
    put_u64(out, at + 8, shown.target);
}

/// Finish a copy: its checksum.
pub(crate) fn seal_table(out: &mut [u8]) {
    seal_tail(out);
}

/// The sequence number of the copy in `copy`, if it is a table of `logs`
/// entries whose checksum holds.
pub(crate) fn table_seq(copy: &[u8], logs: u32) -> Option<u64> {
    let needs = TABLE_HEAD as usize + logs as usize * TABLE_ENTRY as usize + TAIL_SUM as usize;
    if copy.len() < needs || !tail_holds(copy) {
        return None;
    }
    if u64_at(copy, 0) != MAGIC || u32_at(copy, 16) != logs {
        return None;
    }
    Some(u64_at(copy, 8))
}

/// Log slot `slot`'s entry in a copy [`table_seq`] accepted.
pub(crate) fn shown_of(copy: &[u8], slot: u32) -> Shown {
    let at = entry_at(slot);
    Shown {
        flushed: u64_at(copy, at),
        target: u64_at(copy, at + 8),
    }
}
