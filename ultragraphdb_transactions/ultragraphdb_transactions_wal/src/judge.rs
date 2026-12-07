// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What opening concludes (contract C7, C13): each log as its entry gives
//! it, who owns a chunk that two entries name, which logs are held and
//! why, and, before anything is reported, what was read written again and
//! synced, the holds marked and what is reported flushed confirmed.

use crate::chunks::Chunk;
use crate::disk::u64_at;
use crate::entry::{Entry, Place, HOLD_CHUNK, HOLD_SHORT, HOLD_TABLE};
use crate::geometry::{record_area, RECORD_HEAD};
use crate::logs::{SetState, Tag};
use crate::phase::{Open, Opening, Phase};
use crate::record::record_of;
use crate::state::{Change, Slot, Stage};
use crate::{Copies, Format, Logs, Report, WalError};
use longshore_common::io::extents::Extents;
use longshore_common::io::Io;
use longshore_file::{File, FileError};

/// Which copies verified of the table block of `slot`.
fn table_copies<F: Format>(logs: &Logs<F>, slot: u32) -> [bool; 2] {
    let seat = logs.config.geometry.seat(slot);
    seat.map_or([false, false], |seat| {
        logs.blocks[seat.block as usize].valid
    })
}

fn copies(valid: [bool; 2]) -> Copies {
    match valid {
        [true, true] => Copies::Two,
        [false, false] => Copies::None,
        [true, false] | [false, true] => Copies::One,
    }
}

/// Whether a log with ops missing below its `flushed` opens at its
/// prefix, held by nothing: never, but for a deliberate bug the
/// explorations must find (`wal_missing_not_held`).
fn missing_opens(prefix: u64, flushed: u64) -> bool {
    cfg!(longshore_mutant = "wal_missing_not_held") && prefix < flushed
}

impl<F: Format> Logs<F> {
    /// The table and the records were read: load every log from its
    /// entry, then settle who owns each chunk.
    pub(crate) fn logs_loaded<IO: Io>(&mut self, io: &mut IO) {
        // Above the highest found, which is below `u64::MAX` (`copies.rs`).
        self.barrier.next = self.opening.highest + 1;
        for slot in 0..u32::try_from(self.logs.len()).unwrap_or(0) {
            match self.read_entry(io, slot) {
                Some(entry) if entry.live => self.load(io, slot, &entry),
                Some(_) => {
                    self.logs[slot as usize].area.len = 0;
                    // An empty slot of a block read from one copy: the
                    // copy lost may have held a log added since.
                    if table_copies(self, slot) != [true, true] {
                        self.logs[slot as usize].notes.unreadable = true;
                        self.eventful(slot);
                    }
                }
                None => self.logs[slot as usize].area.len = 0,
            }
        }
        self.identities_twice();
        // Whose claim is in doubt is settled before any chunk is given: a
        // claim that loses a chunk is marked, and is not claimed again.
        for slot in 0..u32::try_from(self.logs.len()).unwrap_or(0) {
            self.logs[slot as usize].doubt = self.in_doubt(slot);
        }
        // First the logs whose claim to their chunks is not in doubt.
        for doubted in [false, true] {
            for slot in 0..u32::try_from(self.logs.len()).unwrap_or(0) {
                let l = &self.logs[slot as usize];
                if l.slot() != Slot::Free && l.doubt == doubted {
                    self.claim_chain(slot);
                }
            }
        }
    }

    /// The log in `slot` as its entry in the table gives it. Its prefix is
    /// what its walk will find.
    fn load<IO: Io>(&mut self, io: &mut IO, slot: u32, e: &Entry) {
        let g = self.config.geometry;
        let table = table_copies(self, slot);
        let (extent, at) = self.staged(self.record_stage(slot));
        let block = &io.buf(extent.buf())[at as usize..(at + g.block) as usize];
        let room = record_area(g.block) as usize;
        let l = &mut self.logs[slot as usize];
        // A record of another `born` is an earlier log's; with neither
        // copy read, the staging block holds nothing of the pool's.
        // A deliberate bug the explorations must find: a record of another
        // log's taken for a log's own.
        let any = cfg!(longshore_mutant = "wal_record_of_another_log");
        let read = l.area.valid != [false, false];
        let own = record_of(block, slot, l.area.copy).filter(|r| read && (r.born == e.born || any));
        l.area.len = own.map_or(0, |r| r.area_len);
        let len = l.area.len as usize;
        let (from, to) = (RECORD_HEAD as usize, slot as usize * room);
        self.areas[to..to + len].copy_from_slice(&block[from..from + len]);
        let _: bool = l.life(crate::life::Ev::Found);
        l.identity = e.identity;
        l.born = e.born;
        l.begin_op = e.begin_op;
        l.begin_parent = e.begin_parent;
        l.begin = Place {
            pos: 0,
            off: e.begin_off,
        };
        l.first_pos = 0;
        l.links = e.links;
        l.owned = 0;
        l.flushed = e.flushed;
        l.landed = e.target;
        l.last = l.end_of(e.begin_op - 1);
        l.shown = e.flushed.op;
        l.hold = e.hold & (HOLD_SHORT | HOLD_TABLE | HOLD_CHUNK);
        l.hold_prefix = e.hold_prefix;
        if table != [true, true] {
            l.hold |= HOLD_TABLE;
        }
        l.report = Some(Report {
            first: e.begin_op,
            prefix: e.begin_op - 1,
            flushed: e.flushed.op,
            target: e.target.op,
            hold: 0,
            table: copies(table),
            record: copies(l.area.valid),
        });
    }

    /// Whether the claim of the log in `slot` to its chunks is in doubt:
    /// its table block was read from one copy, or its entry is marked for
    /// that or for a chunk named twice.
    fn in_doubt(&self, slot: u32) -> bool {
        self.logs[slot as usize].hold & (HOLD_TABLE | HOLD_CHUNK) != 0
    }

    /// Two logs found with one identity are both held.
    fn identities_twice(&mut self) {
        for a in 0..self.logs.len() {
            for b in a + 1..self.logs.len() {
                let (x, y) = (&self.logs[a], &self.logs[b]);
                let twice =
                    x.slot() != Slot::Free && y.slot() != Slot::Free && x.identity == y.identity;
                if twice {
                    self.logs[a].hold |= HOLD_CHUNK;
                    self.logs[b].hold |= HOLD_CHUNK;
                }
            }
        }
    }

    /// Give the log in `slot` the chunks of its chain, up to the first
    /// that is not its own: its chain is cut there.
    fn claim_chain(&mut self, slot: u32) {
        let doubted = self.logs[slot as usize].doubt;
        let links = self.logs[slot as usize].links;
        for k in 0..links {
            let chunk = self.logs[slot as usize].link(k).chunk;
            match self.chunks.all[chunk as usize] {
                Chunk::Free => {
                    // A deliberate bug the explorations must find: the
                    // chunks a log is found with not taken for it, so
                    // that an append goes into a chunk another log owns.
                    if !cfg!(longshore_mutant = "wal_append_into_others_chunk") {
                        self.chunks.take(chunk, slot);
                    }
                    self.logs[slot as usize].owned += 1;
                    continue;
                }
                // Two claims of one standing: the chunk is no one's.
                Chunk::Owned(other)
                    if self.logs[other as usize].doubt == doubted && other != slot =>
                {
                    self.cut_at(other, chunk);
                    self.logs[other as usize].hold |= HOLD_CHUNK;
                }
                Chunk::Owned(_) | Chunk::Dropped { .. } | Chunk::Kept => {}
            }
            let l = &mut self.logs[slot as usize];
            l.hold |= HOLD_CHUNK;
            // A deliberate bug the explorations must find: a held log's
            // chain not cut before a chunk another log owns, so that it
            // repairs into that chunk, and frees it.
            if cfg!(longshore_mutant = "wal_held_takes_others_chunk") {
                continue;
            }
            l.links = k;
            // The chunks from the cut on that no other log owns are
            // neither the log's nor free: its entry on disk names them
            // until the set is opened again.
            for j in k + 1..links {
                let after = self.logs[slot as usize].link(j).chunk;
                if self.chunks.all[after as usize] == Chunk::Free {
                    self.chunks.keep(after);
                }
            }
            return;
        }
    }

    /// Cut the chain of the log in `slot` before `chunk`, which it had
    /// claimed: that chunk and those after it are kept, no log's.
    fn cut_at(&mut self, slot: u32, chunk: u32) {
        let l = &mut self.logs[slot as usize];
        let Some(k) = (0..l.links).find(|&k| l.link(k).chunk == chunk) else {
            return;
        };
        for j in k..l.links {
            self.chunks.keep(l.link(j).chunk);
            l.owned = l.owned.saturating_sub(1);
        }
        l.links = k;
    }

    /// Write again, in place, the copy that was read of every table block
    /// and of every record; then sync.
    pub(crate) fn settle_step<IO: Io>(&mut self, io: &mut IO, x: &mut Extents, pool: File) {
        let g = self.config.geometry;
        let count = g.table_blocks + g.logs;
        while self.opening.step == Open::Settle && self.opening.cursor < count {
            let k = self.opening.cursor;
            let (valid, stage, at) = if k < g.table_blocks {
                let b = self.blocks[k as usize];
                (b.valid, k, g.table_at(b.newest, k))
            } else {
                let slot = k - g.table_blocks;
                let area = self.logs[slot as usize].area;
                (
                    area.valid,
                    self.record_stage(slot),
                    g.record_at(slot, area.copy),
                )
            };
            if valid != [false, false] {
                let (extent, off) = self.staged(stage);
                let range = (extent, off, g.block);
                match self.files.write_at(io, x, pool, range, g.offset(at)) {
                    Ok(ticket) => {
                        self.tag(ticket, Tag::Settle);
                        self.opening.flying += 1;
                        self.busy += 1;
                    }
                    Err(FileError::Full) => return,
                    Err(e) => return self.fail(io, WalError::File(e)),
                }
            }
            self.opening.cursor += 1;
        }
        if self.opening.step == Open::Settle && self.opening.flying == 0 {
            self.opening.step = Open::Heal;
            self.opening.cursor = 0;
        }
        if self.opening.step == Open::Heal {
            self.heal_step(io, x, pool);
        }
        if self.opening.flying > 0 || self.opening.step != Open::Heal {
            return;
        }
        match self.files.sync(io, pool, true) {
            Ok(ticket) => {
                self.tag(ticket, Tag::Settle);
                self.opening.flying += 1;
                self.busy += 1;
                self.opening.step = Open::Sync;
            }
            Err(FileError::Full) => {}
            Err(e) => self.fail(io, WalError::File(e)),
        }
    }

    /// Write the copy of the header, or of a record, that did not verify
    /// from the one that did, one at a time: redundancy lost to one fault
    /// is back before a second can take the other copy.
    fn heal_step<IO: Io>(&mut self, io: &mut IO, x: &mut Extents, pool: File) {
        let g = self.config.geometry;
        while self.opening.flying == 0 && self.opening.cursor <= g.logs {
            let k = self.opening.cursor;
            self.opening.cursor += 1;
            let out = self.scan[0];
            let at = if k == 0 {
                let Some(bad) = self.opening.header.iter().position(|v| !v) else {
                    continue;
                };
                let bytes = &mut io.buf(out.buf())[..g.block as usize];
                crate::disk::put_pool(bytes, &self.config, F::TAG);
                g.header_at(u32::try_from(bad).unwrap_or(0))
            } else {
                let slot = k - 1;
                let area = self.logs[slot as usize].area;
                if area.valid[0] == area.valid[1] {
                    continue;
                }
                // The same record, as the other copy.
                let other = 1 - area.copy;
                let (from, off) = self.staged(self.record_stage(slot));
                let len = g.block as usize;
                crate::copies::copy_block(io, (from.buf(), off as usize), (out.buf(), 0), len);
                let bytes = &mut io.buf(out.buf())[..len];
                crate::disk::put_u32(bytes, 20, other);
                crate::disk::seal_tail(bytes);
                g.record_at(slot, other)
            };
            match self
                .files
                .write_at(io, x, pool, (out, 0, g.block), g.offset(at))
            {
                Ok(ticket) => {
                    self.tag(ticket, Tag::Settle);
                    self.opening.flying += 1;
                    self.busy += 1;
                }
                Err(FileError::Full) => self.opening.cursor -= 1,
                Err(e) => return self.fail(io, WalError::File(e)),
            }
            return;
        }
    }

    /// A write of what was read, or the sync after them, finished.
    pub(crate) fn settle_done<IO: Io>(&mut self, io: &mut IO, result: Result<u64, FileError>) {
        self.opening.flying = self.opening.flying.saturating_sub(1);
        if let Err(e) = result {
            return self.fail(io, WalError::File(e));
        }
        if self.opening.step == Open::Sync {
            // Everything read is durable: judge it.
            self.judged();
        }
    }

    /// Judge every log by its prefix; opening's barrier is next.
    pub(crate) fn judged(&mut self) {
        for slot in 0..u32::try_from(self.logs.len()).unwrap_or(0) {
            if self.logs[slot as usize].slot() != Slot::Free {
                self.judge(slot);
            }
        }
        // A table block with a copy that did not verify is written by
        // opening's barrier, over that copy.
        for b in &mut *self.blocks {
            if b.valid != [true, true] {
                b.heal = true;
                self.due = true;
            }
        }
        self.opening.step = Open::Marks;
    }

    /// Judge the log in `slot` by its prefix: open, or held and why. What
    /// its entry on disk must then say is written by opening's barrier.
    fn judge(&mut self, slot: u32) {
        let alone = self.opening.alone;
        let l = &mut self.logs[slot as usize];
        let (was, was_prefix) = (crate::disk::u32_at(&l.raw, 116), u64_at(&l.raw, 120));
        let prefix = l.last.op;
        if prefix < l.landed.op {
            l.hold |= HOLD_SHORT;
        } else {
            // Marked for missing or unjudged ops, and found whole to `t`.
            l.hold &= !HOLD_SHORT;
        }
        let mut report = l.report.take();
        if let Some(r) = report.as_mut() {
            r.prefix = prefix;
            r.hold = l.hold;
        }
        if l.hold == 0 {
            // Whole: what was taken is durable through `t`.
            l.last = l.landed;
            l.flushed = l.landed;
            l.hold_prefix = 0;
        } else if l.hold == HOLD_SHORT
            && ((alone && prefix >= l.flushed.op) || missing_opens(prefix, l.flushed.op))
        {
            // A log without peers, with nothing but an unjudged tail: it
            // ends at its prefix.
            l.hold = 0;
            l.hold_prefix = 0;
            if let Some(r) = report.as_mut() {
                r.hold = 0;
            }
            l.report = report;
            self.alone_truncate(slot, prefix);
            return;
        } else {
            let _: bool = l.life(crate::life::Ev::Held);
            l.hold_prefix = if was == 0 {
                prefix
            } else {
                was_prefix.min(prefix)
            };
        }
        l.report = report;
        let marked = (l.hold, l.hold_prefix) != (was, if was == 0 { 0 } else { was_prefix });
        if marked || l.shown < l.flushed.op {
            if marked {
                l.change = Change::Opening;
                l.stage = Stage::Staged;
            }
            self.due = true;
        }
    }

    /// The lone policy's truncation of the log in `slot` at its prefix.
    fn alone_truncate(&mut self, slot: u32, prefix: u64) {
        self.truncate_now(slot, prefix);
        let l = &mut self.logs[slot as usize];
        l.changes = l.changes.wrapping_add(1);
        l.change = Change::Opening;
        l.stage = Stage::Staged;
        self.due = true;
    }

    /// Opening's barrier: the holds marked, the lone policy's truncations,
    /// and what is reported flushed confirmed. When nothing more is due,
    /// every log is reported, and then the set is ready.
    pub(crate) fn marks_step<IO: Io>(&mut self, io: &mut IO, x: &mut Extents) {
        self.barrier_step(io, x);
        if self.due || self.barrier.phase != Phase::Idle || self.poisoned {
            return;
        }
        for slot in 0..u32::try_from(self.logs.len()).unwrap_or(0) {
            if self.logs[slot as usize].report.is_some() {
                self.eventful(slot);
            }
        }
        self.opening = Opening::IDLE;
        self.state = SetState::Ready;
        self.ready_pending = true;
    }
}
