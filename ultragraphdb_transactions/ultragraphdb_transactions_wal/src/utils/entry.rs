// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A log's entry in the table, as bytes (contract C8): whether its slot
//! holds a log, and the log's whole extent: its beginning, its chain of
//! chunks, and its two ends with their checksums. Everything a restart
//! reads of a log it reads through this.

use crate::types::bounds::Bounds;
use crate::types::end::End;
use crate::types::entry::Entry;
use crate::types::link::Link;
use crate::types::place::Place;
use crate::utils::disk::put_u32;
use crate::utils::disk::put_u64;
use crate::utils::disk::put_u128;
use crate::utils::disk::u32_at;
use crate::utils::disk::u64_at;
use crate::utils::disk::u128_at;
use crate::utils::geometry::ENTRY_HEAD;
use crate::utils::geometry::ENTRY_LINK;

/// Held: the prefix ends before `t`, with ops missing or unjudged.
pub(crate) const HOLD_SHORT: u32 = 1;

/// Held: the log's table block was read from one copy.
pub(crate) const HOLD_TABLE: u32 = 2;

/// Held: the log names a chunk, or has an identity, that another log has.
pub(crate) const HOLD_CHUNK: u32 = 4;

/// Not a hold: an entry of the open log is being repaired in place, and
/// an opening writes again what it takes above the mark's prefix.
pub(crate) const REPAIRING: u32 = 8;

const HOLDS: u32 = HOLD_SHORT | HOLD_TABLE | HOLD_CHUNK | REPAIRING;

fn put_end(out: &mut [u8], at: usize, place: usize, end: &End) {
    put_u64(out, at, end.op);
    put_u128(out, at + 8, end.sum);
    put_u32(out, place, end.at.pos);
    put_u32(out, place + 4, end.at.off);
}

fn end_at(bytes: &[u8], at: usize, place: usize) -> End {
    End {
        op: u64_at(bytes, at),
        sum: u128_at(bytes, at + 8),
        at: Place {
            pos: u32_at(bytes, place),
            off: u32_at(bytes, place + 4),
        },
    }
}

/// Write `entry` into `out`, an entry's bytes, with an empty chain; its
/// links are put by [`put_link`].
pub(crate) fn put_entry(out: &mut [u8], entry: &Entry) {
    out.fill(0);
    put_u32(out, 0, u32::from(entry.live));
    put_u32(out, 4, entry.links);
    put_u64(out, 8, entry.identity);
    put_u64(out, 16, entry.born);
    put_u64(out, 24, entry.begin_op);
    put_u128(out, 32, entry.begin_parent);
    put_end(out, 48, 100, &entry.flushed);
    put_end(out, 72, 108, &entry.target);
    put_u32(out, 96, entry.begin_off);
    put_u32(out, 116, entry.hold);
    put_u64(out, 120, entry.hold_prefix);
}

/// Set the target of an entry. Nothing but a deliberate bug does, which
/// the explorations must find (`wal_held_entry_rewritten`).
pub(crate) fn put_target(out: &mut [u8], target: &End) {
    put_end(out, 72, 108, target);
}

/// Set the mark of an entry: why its log is held, and the prefix found.
pub(crate) fn put_mark(out: &mut [u8], hold: u32, prefix: u64) {
    put_u32(out, 116, hold);
    put_u64(out, 120, if hold == 0 { 0 } else { prefix });
}

fn link_at(i: u32) -> usize {
    ENTRY_HEAD as usize + i as usize * ENTRY_LINK as usize
}

/// Set chunk `i` of the chain in an entry [`put_entry`] wrote.
pub(crate) fn put_link(out: &mut [u8], i: u32, link: Link) {
    let at = link_at(i);
    put_u32(out, at, link.chunk);
    put_u32(out, at + 4, link.used);
}

/// Chunk `i` of the chain of an entry [`entry_of`] took.
pub(crate) fn link_of(bytes: &[u8], i: u32) -> Link {
    let at = link_at(i);
    Link {
        chunk: u32_at(bytes, at),
        used: u32_at(bytes, at + 4),
    }
}

/// The entry in `bytes`, if they are one that keeps `bounds`: every number
/// a walk indexes with is checked here, once.
pub(crate) fn entry_of(bytes: &[u8], bounds: &Bounds) -> Option<Entry> {
    if bytes.len() < link_at(bounds.quota) {
        return None;
    }
    let live = match u32_at(bytes, 0) {
        0 => return Some(Entry::default()),
        1 => true,
        _ => return None,
    };
    let entry = Entry {
        live,
        links: u32_at(bytes, 4),
        identity: u64_at(bytes, 8),
        born: u64_at(bytes, 16),
        begin_op: u64_at(bytes, 24),
        begin_parent: u128_at(bytes, 32),
        flushed: end_at(bytes, 48, 100),
        target: end_at(bytes, 72, 108),
        begin_off: u32_at(bytes, 96),
        hold: u32_at(bytes, 116),
        hold_prefix: u64_at(bytes, 120),
    };
    (ops_hold(&entry, bounds) && chain_holds(bytes, &entry, bounds)).then_some(entry)
}

/// The ops of an entry are in order: the log begins at or after op 1, and
/// `F` lies from the op before the beginning to `t`, which is below
/// `u64::MAX` as every op appended is; a hold's prefix lies there too, and
/// there is none without a hold.
fn ops_hold(e: &Entry, bounds: &Bounds) -> bool {
    if e.begin_op == 0 || e.target.op == u64::MAX {
        return false;
    }
    let before = e.begin_op - 1;
    let mark_holds = if e.hold == 0 {
        e.hold_prefix == 0
    } else {
        e.hold & !HOLDS == 0 && e.hold_prefix >= before && e.hold_prefix <= e.target.op
    };
    let sums_hold = (e.flushed.op != before || e.flushed.sum == e.begin_parent)
        && (e.flushed.op != e.target.op || e.flushed.sum == e.target.sum)
        && (e.links > 0 || e.target.sum == e.begin_parent);
    e.flushed.op >= before
        && e.flushed.op <= e.target.op
        && e.target.op - before <= bounds.entries
        && mark_holds
        && sums_hold
}

/// The chain and the places of an entry keep `bounds`, and the places are
/// in order: the beginning, then where `F` ends, then where `t` ends, in
/// the chain's last chunk.
fn chain_holds(bytes: &[u8], e: &Entry, bounds: &Bounds) -> bool {
    if e.links > bounds.quota {
        return false;
    }
    let begin = Place {
        pos: 0,
        off: e.begin_off,
    };
    if e.links == 0 {
        // A log that holds no entry owns no chunk.
        let nil = Place::default();
        return e.target.op == e.begin_op - 1
            && begin == nil
            && e.flushed.at == nil
            && e.target.at == nil;
    }
    for i in 0..e.links {
        let link = link_of(bytes, i);
        let last = i + 1 == e.links;
        let used_holds = if last {
            link.used == 0
        } else {
            link.used >= 1 && link.used <= bounds.chunk_blocks
        };
        if link.chunk >= bounds.chunks || !used_holds {
            return false;
        }
    }
    let within = |p: Place| {
        p.pos < e.links
            && if p.pos + 1 == e.links {
                p.off <= bounds.chunk_blocks
            } else {
                p.off <= link_of(bytes, p.pos).used
            }
    };
    e.target.op >= e.begin_op
        && e.begin_off < bounds.chunk_blocks
        && within(begin)
        && within(e.flushed.at)
        && within(e.target.at)
        && e.target.at.pos + 1 == e.links
        && e.target.at.off >= 1
        && begin <= e.flushed.at
        && e.flushed.at <= e.target.at
        && (e.flushed.op == e.target.op) == (e.flushed.at == e.target.at)
        && (e.flushed.op == e.begin_op - 1) == (e.flushed.at == begin)
}
