// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The barrier (contract C6): the set's only sync. It writes the new
//! version of every table block that holds a changed entry, every entry
//! taken at one moment, and when those writes have completed, syncs the
//! pool. When the sync completes each log's `flushed` becomes the target
//! its entry was written with, and every change of an entry takes effect.

use crate::errors::wal_error::WalError;
use crate::traits::format::Format;
use crate::types::change::Change;
use crate::types::end::End;
use crate::types::head::Head;
use crate::types::link::Link;
use crate::types::log_state::LogState;
use crate::types::logs::Logs;
use crate::types::phase::Phase;
use crate::types::repair::Repair;
use crate::types::ride::Ride;
use crate::types::set_state::SetState;
use crate::types::slot::Slot;
use crate::types::stage::Stage;
use crate::types::tag::Tag;
use crate::utils::entry::put_entry;
use crate::utils::entry::put_link;
use crate::utils::entry::put_mark;
use crate::utils::entry::put_target;
use crate::utils::table::seal_block;
use crate::utils::table::start_block;
use longshore_common::io::Io;
use longshore_common::io::extents::Extents;
use longshore_file::{File, FileError};

/// Stage a held log's entry as barrier `number` writes it: as it was
/// read, but for its mark, until its user resolves it.
fn stage_held(l: &mut LogState, bytes: &mut [u8], number: u64) {
    bytes.copy_from_slice(&l.raw);
    // A deliberate bug the explorations must find: a hold lost when a
    // barrier writes its block, the entry written as it was read and no
    // more.
    if !cfg!(longshore_mutant = "wal_hold_lost_on_rewrite") {
        put_mark(bytes, l.hold, l.hold_prefix);
    }
    // Another: a held log's entry changed in more than its mark, its
    // target written as the prefix found.
    if cfg!(longshore_mutant = "wal_held_entry_rewritten") {
        let mut prefix = l.last;
        prefix.at.pos = prefix.at.pos.wrapping_sub(l.first_pos);
        put_target(bytes, &prefix);
    }
    l.ride = Some(Ride {
        barrier: number,
        target: l.landed,
        changes: l.changes,
        shown: l.shown,
    });
}

impl<F: Format> Logs<F> {
    /// Start a barrier if one is due and none is in flight, and submit
    /// what the one in flight can now submit.
    pub(crate) fn barrier_step<IO: Io>(&mut self, io: &mut IO, x: &mut Extents) {
        let Some(pool) = self.pool else {
            return;
        };
        let taking = matches!(
            self.state,
            SetState::Ready | SetState::Closing | SetState::Opening
        );
        if !taking || self.poisoned {
            return;
        }
        if self.barrier.phase == Phase::Idle && self.due && self.polling {
            self.barrier_start(io);
        }
        if self.barrier.phase == Phase::Tables {
            self.table_writes(io, x, pool);
        }
    }

    /// Whether the log in `slot` has an entry on disk that is not what the
    /// log now is.
    fn wants_writing(&self, slot: usize) -> bool {
        let l = &self.logs[slot];
        l.stage == Stage::Staged
            || (l.slot() == Slot::Open && (l.landed.op > l.flushed.op || l.shown < l.flushed.op))
    }

    /// Take every changed log's entry, at this moment, into the staged
    /// blocks of a new barrier.
    fn barrier_start<IO: Io>(&mut self, io: &mut IO) {
        let g = self.config.geometry;
        self.due = false;
        let number = self.barrier.next;
        if number >= crate::types::logs::logs_copies::NUMBER_LIMIT {
            return self.poison(WalError::short());
        }
        self.barrier.next = number + 1;
        self.barrier.number = number;
        self.barrier.flying = 0;
        self.barrier.phase = Phase::Tables;
        for slot in 0..self.logs.len() {
            if self.wants_writing(slot) {
                let seat = u32::try_from(slot).ok().and_then(|s| g.seat(s));
                if let Some(seat) = seat {
                    self.blocks[seat.block as usize].staged = true;
                }
            }
        }
        for index in 0..g.table_blocks {
            let b = &mut self.blocks[index as usize];
            b.staged |= core::mem::take(&mut b.heal);
            if b.staged {
                self.stage_block(io, index, number);
            }
        }
        self.chunks.ride(number);
    }

    /// Stage table block `index` as barrier `number` writes it: every
    /// entry in it as it now stands.
    fn stage_block<IO: Io>(&mut self, io: &mut IO, index: u32, number: u64) {
        let g = self.config.geometry;
        let Some((class, first, count)) = g.seats(index) else {
            return;
        };
        let head = Head {
            index,
            copy: 1 - self.blocks[index as usize].newest,
            class,
            count,
        };
        let durable = self.config.sizes.durable_writes;
        let (extent, at) = self.staged(index);
        let out = &mut io.buf(extent.buf())[at as usize..(at + g.block) as usize];
        start_block(out, number, &head);
        for slot in first..first + count {
            let Some(seat) = g.seat(slot) else {
                continue;
            };
            let l = &mut self.logs[slot as usize];
            if l.stage == Stage::Staged {
                l.stage = Stage::Riding(number);
                if l.change == Change::Add {
                    l.born = number;
                }
            }
            let bytes = &mut out[seat.at as usize..(seat.at + seat.len) as usize];
            let resolving = matches!(l.stage, Stage::Riding(_))
                && matches!(
                    l.change,
                    Change::Truncate { .. }
                        | Change::Reset { .. }
                        | Change::Remove
                        | Change::Unmark
                );
            if l.slot() == Slot::Held && !resolving {
                stage_held(l, bytes, number);
                continue;
            }
            let mut entry = l.shown_entry();
            // A deliberate bug the explorations must find: an entry of
            // the table written with a `flushed` that no completed
            // barrier made durable.
            if durable || cfg!(longshore_mutant = "wal_table_flushed_unsynced") {
                // Every entry write it covers was durable when it completed.
                entry.flushed = entry.target;
            }
            // A change that resolves a hold writes the entry without its
            // mark.
            if !resolving {
                entry.hold = l.hold;
                entry.hold_prefix = l.hold_prefix;
            }
            put_entry(bytes, &entry);
            for k in 0..entry.links {
                let link = l.link(l.first_pos.wrapping_add(k));
                let used = if k + 1 == entry.links { 0 } else { link.used };
                put_link(bytes, k, Link { used, ..link });
            }
            l.ride = Some(Ride {
                barrier: number,
                target: l.landed,
                changes: l.changes,
                shown: entry.flushed.op,
            });
        }
        seal_block(out);
    }

    /// Submit the staged blocks not yet submitted, and when every one has
    /// completed, the sync.
    fn table_writes<IO: Io>(&mut self, io: &mut IO, x: &mut Extents, pool: File) {
        let g = self.config.geometry;
        let mut waiting = false;
        for index in 0..g.table_blocks {
            let b = self.blocks[index as usize];
            if !b.staged || b.sent {
                continue;
            }
            let (extent, at) = self.staged(index);
            let copy = 1 - b.newest;
            let bytes = &mut io.buf(extent.buf())[at as usize..(at + g.block) as usize];
            if crate::utils::disk::u32_at(bytes, 20) != copy {
                crate::utils::disk::recopy(bytes, copy);
            }
            let off = g.offset(g.table_at(copy, index));
            match self.files.write_at(io, x, pool, (extent, at, g.block), off) {
                Ok(ticket) => {
                    self.tag(ticket, Tag::Table { index });
                    self.blocks[index as usize].sent = true;
                    self.barrier.flying += 1;
                    self.busy += 1;
                }
                // No room now: again on the next turn.
                Err(FileError::Full) => waiting = true,
                Err(e) => {
                    self.poison(WalError::file(e));
                    return;
                }
            }
        }
        // A deliberate bug the explorations must find: the sync submitted
        // before the barrier's table writes have completed.
        let flying = self.barrier.flying > 0 && !cfg!(longshore_mutant = "wal_sync_before_tables");
        if waiting || flying {
            return;
        }
        if self.config.sizes.durable_writes {
            self.cover_records();
            self.barrier_done(io);
            return;
        }
        match self.files.sync(io, pool, true) {
            Ok(ticket) => {
                self.tag(ticket, Tag::Sync);
                self.busy += 1;
                self.barrier.phase = Phase::Sync;
                self.cover_records();
            }
            Err(FileError::Full) => {}
            Err(e) => self.poison(WalError::file(e)),
        }
    }

    /// The barrier's sync is asked for: it covers every record write and
    /// every repair that has completed.
    fn cover_records(&mut self) {
        let number = self.barrier.number;
        for l in &mut *self.logs {
            if l.area.landed {
                l.area.landed = false;
                l.area.riding = Some(number);
            }
            if let Repair::Landed { to } = l.repair {
                l.repair = Repair::Riding {
                    to,
                    barrier: number,
                };
            }
        }
    }

    /// A table block's write finished.
    /// A table write finished. A block neither of whose copies opening
    /// read is written again, over the other copy, before the sync.
    pub(crate) fn table_done(&mut self, index: u32, result: Result<u64, FileError>) {
        self.barrier.flying = self.barrier.flying.saturating_sub(1);
        let whole = u64::from(self.config.geometry.block);
        match result {
            Ok(n) if n == whole => {}
            Ok(_) => return self.poison(WalError::short()),
            Err(e) => return self.poison(WalError::file(e)),
        }
        let b = &mut self.blocks[index as usize];
        if b.valid == [false, false] {
            b.valid = [true, true];
            b.newest = 1 - b.newest;
            b.sent = false;
        }
    }

    /// The barrier's sync finished.
    pub(crate) fn sync_done<IO: Io>(&mut self, io: &mut IO, result: Result<u64, FileError>) {
        match result {
            Ok(_) => self.barrier_done(io),
            Err(e) => self.poison(WalError::file(e)),
        }
    }

    /// The barrier completed: everything it wrote and covered is durable.
    fn barrier_done<IO: Io>(&mut self, io: &mut IO) {
        let number = self.barrier.number;
        self.barrier.phase = Phase::Idle;
        self.barriers_done += 1;
        for b in &mut *self.blocks {
            if b.staged {
                b.newest = 1 - b.newest;
                b.staged = false;
                b.sent = false;
            }
        }
        for slot in 0..u32::try_from(self.logs.len()).unwrap_or(0) {
            self.log_settled(io, slot, number);
        }
        let logs = &mut self.logs;
        self.chunks.settle(number, |slot| {
            let l = &mut logs[slot as usize];
            l.owned = l.owned.saturating_sub(1);
        });
    }

    /// What barrier `number` made durable of the log in `slot`.
    fn log_settled<IO: Io>(&mut self, io: &mut IO, slot: u32, number: u64) {
        let l = &mut self.logs[slot as usize];
        let mut eventful = false;
        if let Some(ride) = l.ride.take_if(|r| r.barrier == number) {
            l.shown = ride.shown;
            // A truncation, a reset or a removal that took effect since
            // changed the log under the barrier: it raises nothing.
            // A deliberate bug the explorations must find: a barrier
            // raising `flushed` of a log truncated under it.
            let unchanged = ride.changes == l.changes
                || cfg!(longshore_mutant = "wal_barrier_raises_truncated");
            let raises = l.slot() == Slot::Open && unchanged;
            // Another: `flushed` raised past an entry not durable, to
            // what has landed since the barrier took its target.
            let reached = if cfg!(longshore_mutant = "wal_flushed_past_durable") {
                l.landed
            } else {
                ride.target
            };
            if raises && reached.op > l.flushed.op {
                // A trim since may have moved the beginning up to it.
                l.flushed = End {
                    at: l.end_of(reached.op).at,
                    ..reached
                };
                l.notes.flushed = Some(reached.op);
                eventful = true;
            }
            if l.slot() == Slot::Open && l.change != Change::Remove && l.shown < l.flushed.op {
                // The entry on disk shows less flushed than was reported:
                // another barrier confirms it.
                self.due = true;
            }
        }
        let recorded = l.area.riding == Some(number);
        if recorded {
            l.area.riding = None;
            l.area.writing = false;
            l.notes.record_set = true;
        }
        let riding = l.stage == Stage::Riding(number);
        let repaired = matches!(l.repair, Repair::Riding { barrier, .. } if barrier == number);
        if repaired {
            self.repair_covered(slot);
        }
        if recorded {
            self.record_kept(io, slot);
        }
        if riding {
            self.change_done(slot);
        }
        if eventful || recorded || riding || repaired {
            self.eventful(slot);
        }
    }

    /// The change of the log in `slot` is in effect: its barrier
    /// completed.
    fn change_done(&mut self, slot: u32) {
        let l = &mut self.logs[slot as usize];
        let change = core::mem::replace(&mut l.change, Change::None);
        l.stage = Stage::Idle;
        l.notes.done = Some(change);
        match change {
            Change::Add => {
                let _: bool = l.life(crate::types::ev::Ev::Added);
            }
            Change::Remove => {
                let _: bool = l.life(crate::types::ev::Ev::Removed);
            }
            Change::Truncate { .. } | Change::Reset { .. } => {
                // A held log's user resolved it. What it took above the
                // `flushed` its entry showed is flushed by the next barrier.
                let _: bool = l.life(crate::types::ev::Ev::Cut);
                if l.landed.op > l.flushed.op || l.shown < l.flushed.op {
                    self.due = true;
                }
            }
            Change::Opening => l.notes.done = None,
            Change::Mark => {
                l.notes.done = None;
                if let Repair::Marking { op } = l.repair {
                    l.repair = Repair::Marked { op };
                    self.repairs += 1;
                }
            }
            Change::Unmark => {
                l.notes.done = None;
                if let Repair::Unmarking { to } = l.repair {
                    l.notes.repaired = Some(to);
                }
                l.repair = Repair::None;
                // The last repair of a held log: it is whole to `t`.
                if l.life(crate::types::ev::Ev::Repaired) {
                    self.due = true;
                }
            }
            Change::None | Change::Trim => {}
        }
    }
}
