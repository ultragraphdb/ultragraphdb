// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Adding, removing, truncating, trimming and resetting a log (contract
//! C10): each is one change of the log's entry in the table, in effect and
//! reported when the barrier that wrote it completes. Nothing on disk is
//! written over or zeroed for any of them.

use crate::errors::refused_error::RefusedError;
use crate::traits::format::Format;
use crate::types::change::Change;
use crate::types::link::Link;
use crate::types::log::Log;
use crate::types::logs::Logs;
use crate::types::repair::Repair;
use crate::types::slot::Slot;
use crate::types::stage::Stage;
use longshore_common::io::Io;
use longshore_common::io::extents::Extents;

impl<F: Format> Logs<F> {
    /// Add a log to a free slot of class `class`, with the identity its
    /// user gives; `Added` reports it, and the log takes appends from
    /// then. `Range` for a class there is not, or an identity a log of the
    /// set already has; `Full` when the class has no free slot.
    pub fn add<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        class: u32,
        identity: u64,
    ) -> Result<Log, RefusedError> {
        let _pool = self.ready()?;
        let g = self.config.geometry;
        let share = *g
            .shares()
            .get(class as usize)
            .ok_or(RefusedError::range())?;
        if self
            .logs
            .iter()
            .any(|l| l.slot() != Slot::Free && l.identity == identity)
        {
            return Err(RefusedError::range());
        }
        let slots = share.first_slot..share.first_slot + share.logs;
        let slot = slots
            .into_iter()
            .find(|&s| {
                let l = &self.logs[s as usize];
                l.slot() == Slot::Free && !l.notes.queued && l.owned == 0
            })
            .ok_or(RefusedError::full())?;
        let l = &mut self.logs[slot as usize];
        let _: bool = l.life(crate::types::ev::Ev::Add(identity));
        l.change = Change::Add;
        l.stage = Stage::Staged;
        self.due = true;
        let log = l.handle(slot);
        self.turn(io, x);
        Ok(log)
    }

    /// The slot of `log` for a change of its entry: `Busy` while another
    /// is in flight or its event not taken.
    fn changeable(&self, log: Log) -> Result<u32, RefusedError> {
        let _pool = self.ready()?;
        let slot = self.live(log)?;
        let l = &self.logs[slot as usize];
        let busy = l.slot() == Slot::Adding
            || l.change != Change::None
            || l.repair != Repair::None
            || l.notes.done.is_some()
            || l.notes.repaired.is_some();
        if busy {
            return Err(RefusedError::busy());
        }
        Ok(slot)
    }

    /// End the log after op `after`, from the op before its beginning to
    /// its last. Appends are refused from now until `Truncated` reports
    /// it; the log's entry writes in flight are waited for first.
    pub fn truncate<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        log: Log,
        after: u64,
    ) -> Result<(), RefusedError> {
        let slot = self.changeable(log)?;
        let l = &self.logs[slot as usize];
        if after < l.begin_op - 1 || after > l.last.op {
            return Err(RefusedError::range());
        }
        self.change(io, x, slot, Change::Truncate { after });
        Ok(())
    }

    /// Empty the log and continue it after op `after`, at or above its
    /// last, with `parent` as the parent of its first entry. `Range` for
    /// an `after` below the last op or with no op left after it, and for
    /// a `parent` wider than the format's checksum
    /// ([`Format::SUM_BITS`]): the entry sealed after it could not hold
    /// it, and an opening would not find that entry again.
    pub fn reset<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        log: Log,
        after: u64,
        parent: u128,
    ) -> Result<(), RefusedError> {
        let slot = self.changeable(log)?;
        let l = &self.logs[slot as usize];
        // A held log is given up from its target on.
        // The last op is never `u64::MAX`: the op after it is the next.
        if after < l.last.op.max(l.landed.op) || after >= u64::MAX - 1 {
            return Err(RefusedError::range());
        }
        if !crate::traits::format::fits::<F>(parent) {
            return Err(RefusedError::range());
        }
        self.change(io, x, slot, Change::Reset { after, parent });
        Ok(())
    }

    /// Remove the log from its slot. From now it takes nothing but reads;
    /// every write of it in flight is waited for first.
    pub fn remove<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        log: Log,
    ) -> Result<(), RefusedError> {
        let slot = self.changeable(log)?;
        self.change(io, x, slot, Change::Remove);
        Ok(())
    }

    /// Drop the log's entries through op `through`, from its beginning to
    /// its `flushed`. Appends go on meanwhile.
    pub fn trim<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        log: Log,
        through: u64,
    ) -> Result<(), RefusedError> {
        let slot = self.changeable(log)?;
        let l = &self.logs[slot as usize];
        if l.slot() != Slot::Open {
            return Err(RefusedError::held());
        }
        if through < l.begin_op || through > l.flushed.op {
            return Err(RefusedError::range());
        }
        self.trim_now(slot, through);
        self.turn(io, x);
        Ok(())
    }

    /// Take `change` for the log in `slot`: it waits for the log's writes
    /// in flight, then takes effect in memory.
    fn change<IO: Io>(&mut self, io: &mut IO, x: &mut Extents, slot: u32, change: Change) {
        let l = &mut self.logs[slot as usize];
        l.change = change;
        l.stage = Stage::Waiting;
        self.change_ready(slot);
        self.turn(io, x);
    }

    /// Put the change of the log in `slot` in effect in memory, if it
    /// waited for the log's writes and none is in flight now: a write of a
    /// voided entry that landed after a new one at its place would replace
    /// it.
    pub(crate) fn change_ready(&mut self, slot: u32) {
        let l = &self.logs[slot as usize];
        let record_flying = l.area.writing && !l.area.landed && l.area.riding.is_none();
        let waits = match l.change {
            // A deliberate bug the explorations must find: a removal that
            // does not wait for a write of the log's record.
            Change::Remove => {
                l.flying > 0
                    || (record_flying && !cfg!(longshore_mutant = "wal_remove_before_record"))
            }
            // A deliberate bug the explorations must find: a truncation
            // takes effect with a write of the log in flight.
            Change::Truncate { .. } => {
                l.flying > 0 && !cfg!(longshore_mutant = "wal_truncate_in_flight")
            }
            Change::Reset { .. } => l.flying > 0,
            Change::None
            | Change::Add
            | Change::Trim
            | Change::Opening
            | Change::Mark
            | Change::Unmark => return,
        };
        if l.stage != Stage::Waiting || waits {
            return;
        }
        match l.change {
            Change::Truncate { after } => self.truncate_now(slot, after),
            Change::Reset { after, parent } => {
                // C10/W7: writes the reset waited for report as their own
                // before `Reset`.
                let landed = l.notes.landed;
                self.empty_now(slot, after, parent);
                self.logs[slot as usize].notes.landed = landed;
            }
            Change::Remove => {
                // At its own `flushed`: a removal raises nothing. The
                // writes it waited for report as their own (C10), each
                // `Landed` naming its op for the holder of its span (C5):
                // emptying the log does not cap what they landed.
                let (flushed, landed) = (l.flushed, l.notes.landed);
                self.empty_now(slot, flushed.op, flushed.sum);
                self.logs[slot as usize].notes.landed = landed;
            }
            Change::None
            | Change::Add
            | Change::Trim
            | Change::Opening
            | Change::Mark
            | Change::Unmark => {}
        }
        let log = &mut self.logs[slot as usize];
        log.changes = log.changes.wrapping_add(1);
        log.stage = Stage::Staged;
        self.due = true;
    }

    /// Drop the chunks of the log in `slot` at chain positions from `from`
    /// to before `to`. They stay the log's, in its quota, until the
    /// barrier that writes its entry without them has completed.
    pub(crate) fn drop_chunks(&mut self, slot: u32, from: u32, to: u32) {
        let l = &self.logs[slot as usize];
        let mut pos = from;
        while pos != to {
            self.chunks.drop_one(l.link(pos).chunk, slot);
            pos = pos.wrapping_add(1);
        }
        // With the deliberate bug of `Chunks::drop_one`, the chunks are
        // out of the log's quota at once too.
        if cfg!(longshore_mutant = "wal_dropped_chunk_free") {
            let dropped = to.wrapping_sub(from);
            let log = &mut self.logs[slot as usize];
            log.owned = log.owned.saturating_sub(dropped);
        }
    }

    /// The log in `slot` holds no entry: every chunk dropped, and it
    /// continues after `after`.
    fn empty_now(&mut self, slot: u32, after: u64, parent: u128) {
        let l = &self.logs[slot as usize];
        let (from, to, begin) = (l.first_pos, l.next_pos(), l.begin_op);
        self.drop_chunks(slot, from, to);
        let emptied = &mut self.logs[slot as usize];
        emptied.empty_after(after, parent);
        emptied.cap_notes(after, begin);
    }

    /// The log in `slot` ends after `after`: its end, its target and, if
    /// it was above, its `flushed` are there, and the chunks after the one
    /// `after` ends in are dropped.
    pub(crate) fn truncate_now(&mut self, slot: u32, after: u64) {
        let l = &self.logs[slot as usize];
        if after < l.begin_op {
            let parent = l.begin_parent;
            return self.empty_now(slot, after, parent);
        }
        let end = l.end_of(after);
        let (from, to) = (end.at.pos.wrapping_add(1), l.next_pos());
        self.drop_chunks(slot, from, to);
        let log = &mut self.logs[slot as usize];
        log.links = end.at.pos.wrapping_sub(log.first_pos) + 1;
        log.set_link(
            end.at.pos,
            Link {
                used: 0,
                ..log.link(end.at.pos)
            },
        );
        log.last = end;
        log.landed = end;
        if log.flushed.op > after {
            log.flushed = end;
        }
        // An op truncated away is not reported landed or flushed.
        let begin = log.begin_op;
        log.cap_notes(after, begin);
    }

    /// The log in `slot` begins after `through`: every chunk before the
    /// beginning's is dropped, and all of them if nothing is left.
    fn trim_now(&mut self, slot: u32, through: u64) {
        let l = &self.logs[slot as usize];
        let parent = l.end_of(through).sum;
        if through == l.last.op {
            self.empty_now(slot, through, parent);
        } else {
            let begin = l.note(through + 1).at;
            let from = l.first_pos;
            self.drop_chunks(slot, from, begin.pos);
            let log = &mut self.logs[slot as usize];
            let dropped = begin.pos.wrapping_sub(from);
            log.links -= dropped;
            log.ring_head = (log.ring_head + dropped as usize) % log.chain.len().max(1);
            log.first_pos = begin.pos;
            log.begin_op = through + 1;
            log.begin_parent = parent;
            log.begin = begin;
            // An end at the op before the beginning lies where it does.
            if log.flushed.op == through {
                log.flushed.at = begin;
            }
            if log.landed.op == through {
                log.landed.at = begin;
            }
        }
        let trimmed = &mut self.logs[slot as usize];
        trimmed.change = Change::Trim;
        trimmed.stage = Stage::Staged;
        self.due = true;
    }
}
