// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Edits of a closed pool behind the set's back, drawn and applied: a
//! bit flipped anywhere, a field of a log's table entry or of its record
//! set to a value at an edge, two logs given one chunk or one identity, a
//! target past what the class holds, an empty log whose sums disagree.
//! Most are resealed, so that only the set's own checks can refuse them.

use crate::utils_test::set_draw::{flag, int, pick};
use crate::utils_test::set_rig::{BLOCK, Rig};
use hegel::TestCase;
use ultragraphdb_tool_bdd::{Context, TestResult};
use ultragraphdb_transactions_wal::{Part, TABLE_EDGES, entry_len, part_at};

/// An edit of a pool.
#[derive(Clone, Copy, Debug)]
pub enum PoolEdit {
    FlipBit {
        block: u64,
        byte: usize,
        bit: u8,
        reseal: bool,
    },
    TableField {
        copy: bool,
        field: usize,
        val: u64,
        reseal: bool,
    },
    RecordField {
        copy: bool,
        slot0: bool,
        born: bool,
        val: u64,
        reseal: bool,
    },
    ShareChunk {
        copy: bool,
        chunk: u8,
    },
    DuplicateIdentity {
        copy: bool,
    },
    TargetPastEntries {
        copy: bool,
        ops: u64,
    },
    EmptyLogMismatchedSum {
        copy: bool,
    },
}

/// Values at the edges of a number of a barrier, of a record or of an op:
/// small ones, and those about `2^63` and `u64::MAX`.
const EDGES: [u64; 12] = [
    0,
    1,
    2,
    5,
    10,
    16,
    64,
    (1 << 63) - 1,
    1 << 63,
    u64::MAX - 2,
    u64::MAX - 1,
    u64::MAX,
];

/// An edge, or any number one time in five.
fn edge(tc: &TestCase) -> u64 {
    if int(tc, 0, 4) == 0 {
        int(tc, 0, u64::MAX)
    } else {
        pick(tc, &EDGES)
    }
}

/// An edit, the fields of the table and the records drawn more often than
/// the rest: they are where the set's own checks stand.
pub fn draw_edit(tc: &TestCase) -> PoolEdit {
    let copy = flag(tc);
    match pick(tc, &[0u8, 1, 1, 1, 2, 2, 2, 3, 4, 5, 6]) {
        0 => PoolEdit::FlipBit {
            block: int(tc, 0, 63),
            byte: int(tc, 0, 4095) as usize,
            bit: u8::try_from(int(tc, 0, 7)).unwrap_or(0),
            reseal: flag(tc),
        },
        1 => PoolEdit::TableField {
            copy,
            field: int(tc, 0, 14) as usize,
            val: edge(tc),
            reseal: tc.draw(hegel::generators::weighted_booleans(0.8)),
        },
        2 => PoolEdit::RecordField {
            copy,
            slot0: flag(tc),
            born: flag(tc),
            val: edge(tc),
            reseal: tc.draw(hegel::generators::weighted_booleans(0.8)),
        },
        3 => PoolEdit::ShareChunk {
            copy,
            chunk: u8::try_from(int(tc, 0, 255)).unwrap_or(0),
        },
        4 => PoolEdit::DuplicateIdentity { copy },
        5 => PoolEdit::TargetPastEntries {
            copy,
            ops: int(tc, 5, 12),
        },
        _ => PoolEdit::EmptyLogMismatchedSum { copy },
    }
}

/// Where the pool's tables and records lie, and where the first two
/// entries of a table block begin.
pub struct Layout {
    table: [Option<u64>; 2],
    record: [[Option<u64>; 2]; 2],
    e0: usize,
    e1: usize,
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    let mut a = [0u8; 4];
    a.copy_from_slice(&bytes[at..at + 4]);
    u32::from_le_bytes(a)
}

/// The layout of the pool of `rig`.
pub fn layout(rig: &Rig) -> TestResult<Layout> {
    let mut table = [None; 2];
    let mut record = [[None; 2]; 2];
    for b in 0..rig.pool_blocks {
        let part = part_at(&rig.config, b);
        if let Some(Part::Table(c @ 0..2, 0)) = part {
            table[c as usize] = Some(b);
        }
        if let Some(Part::Record(c @ 0..2, s @ 0..2)) = part {
            record[c as usize][s as usize] = Some(b);
        }
    }
    let e0 = TABLE_EDGES.0;
    let e1 = e0 + entry_len(3).context("an entry's length")?;
    Ok(Layout {
        table,
        record,
        e0,
        e1,
    })
}

/// The bytes of field `field` of the table entry at `e0`.
fn table_field(e0: usize, field: usize) -> core::ops::Range<usize> {
    let (at, len) = match field {
        0 => return 8..16,
        1 => (0, 4),
        2 => (4, 4),
        3 => (8, 8),
        4 => (16, 8),
        5 => (24, 8),
        6 => (32, 8),
        7 => (48, 8),
        8 => (56, 8),
        9 => (72, 8),
        10 => (80, 8),
        11 => (96, 4),
        12 => (116, 4),
        13 => (120, 8),
        _ => (108, 4),
    };
    e0 + at..e0 + at + len
}

fn rewrite(rig: &mut Rig, block: u64, reseal: bool, f: impl FnOnce(&mut [u8])) -> TestResult {
    let mut data = rig.read_raw_block("/pool", block)?;
    f(&mut data);
    if reseal {
        ultragraphdb_transactions_wal::reseal(&mut data);
    }
    rig.write_raw_block("/pool", block, &data)
}

/// Apply `edit` to the pool of `rig`, laid out as `at` says.
pub fn apply(rig: &mut Rig, at: &Layout, edit: PoolEdit) -> TestResult {
    let table = |copy: bool| at.table[usize::from(copy)];
    match edit {
        PoolEdit::FlipBit {
            block,
            byte,
            bit,
            reseal,
        } => rewrite(rig, block % rig.pool_blocks, reseal, |d| {
            d[byte % BLOCK as usize] ^= 1 << (bit & 7);
        })?,
        PoolEdit::TableField {
            copy,
            field,
            val,
            reseal,
        } => {
            if let Some(b) = table(copy) {
                rewrite(rig, b, reseal, |d| {
                    let r = table_field(at.e0, field);
                    let n = r.len();
                    d[r].copy_from_slice(&val.to_le_bytes()[..n]);
                })?;
            }
        }
        PoolEdit::RecordField {
            copy,
            slot0,
            born,
            val,
            reseal,
        } => {
            if let Some(b) = at.record[usize::from(copy)][usize::from(!slot0)] {
                let off = if born { 24 } else { 8 };
                rewrite(rig, b, reseal, |d| {
                    d[off..off + 8].copy_from_slice(&val.to_le_bytes());
                })?;
            }
        }
        PoolEdit::ShareChunk { copy, chunk } => {
            if let Some(b) = table(copy) {
                rewrite(rig, b, true, |d| share_chunk(d, at, chunk))?;
            }
        }
        PoolEdit::DuplicateIdentity { copy } => {
            if let Some(b) = table(copy) {
                rewrite(rig, b, true, |d| {
                    d.copy_within(at.e0 + 8..at.e0 + 16, at.e1 + 8);
                })?;
            }
        }
        PoolEdit::TargetPastEntries { copy, ops } => {
            if let Some(b) = table(copy) {
                rewrite(rig, b, true, |d| target_past(d, at.e0, ops))?;
            }
        }
        PoolEdit::EmptyLogMismatchedSum { copy } => {
            if let Some(b) = table(copy) {
                rewrite(rig, b, true, |d| {
                    if u32_at(d, at.e0 + 4) == 0 {
                        d[at.e0 + 80..at.e0 + 88].copy_from_slice(&0xdead_beefu64.to_le_bytes());
                    }
                })?;
            }
        }
    }
    Ok(())
}

/// The second log's first chunk set to the first's, or to another.
fn share_chunk(d: &mut [u8], at: &Layout, chunk: u8) {
    if u32_at(d, at.e0 + 4) > 0 && u32_at(d, at.e1 + 4) > 0 {
        let ch = if chunk.is_multiple_of(2) {
            u32_at(d, at.e0 + 128)
        } else {
            u32::from(chunk % 6)
        };
        d[at.e1 + 128..at.e1 + 132].copy_from_slice(&ch.to_le_bytes());
    }
}

/// The first log's target and flushed ops set to `ops`, at offset 6.
fn target_past(d: &mut [u8], e0: usize, ops: u64) {
    if u32_at(d, e0 + 4) > 0 {
        d[e0 + 72..e0 + 80].copy_from_slice(&ops.to_le_bytes());
        d[e0 + 48..e0 + 56].copy_from_slice(&ops.to_le_bytes());
        d[e0 + 104..e0 + 108].copy_from_slice(&6u32.to_le_bytes());
        d[e0 + 112..e0 + 116].copy_from_slice(&6u32.to_le_bytes());
    }
}
