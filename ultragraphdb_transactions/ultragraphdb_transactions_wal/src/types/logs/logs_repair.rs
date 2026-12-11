// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Repairing (contract C7). Of a held log: a sealed copy of the first
//! entry after its prefix, written where the table places it and refused
//! if it cannot be the entry the table names; the walk then goes on over
//! what is intact beyond it. Of an open log: an entry the index holds, by
//! the same entry, in place, after the log's entry in the table has been
//! marked for it, so that an opening after a failed sync writes it again.

use crate::errors::refused_error::RefusedError;
use crate::errors::wal_error::WalError;
use crate::traits::format::Format;
use crate::types::change::Change;
use crate::types::job::Job;
use crate::types::leg::Leg;
use crate::types::log::Log;
use crate::types::logs::Logs;
use crate::types::logs::logs_append::span_range;
use crate::types::note::Note;
use crate::types::place::Place;
use crate::types::repair::Repair;
use crate::types::slot::Slot;
use crate::types::stage::Stage;
use crate::types::tag::Tag;
use crate::types::walk::Walk;
use crate::utils::entry::HOLD_SHORT;
use crate::utils::entry::REPAIRING;
use longshore_common::io::Io;
use longshore_common::io::extents::Extents;
use longshore_file::{File, FileError, Span};

/// The most spans of an entry that repairs an open log.
const SPANS_HELD: usize = 8;

impl<F: Format> Logs<F> {
    /// Repair `log` with the sealed entry in `entry`; `Repaired` reports
    /// it once a barrier has covered what was written. `Chain` for an
    /// entry that cannot be the one the log lost or holds.
    pub fn repair<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        log: Log,
        entry: &[Span],
    ) -> Result<(), RefusedError> {
        let pool = self.ready()?;
        let slot = self.live(log)?;
        let l = &self.logs[slot as usize];
        let busy = l.repair != Repair::None || l.change != Change::None;
        if busy || l.notes.repaired.is_some() {
            return Err(RefusedError::busy());
        }
        match l.slot() {
            Slot::Held => self.repair_held(io, x, pool, slot, entry)?,
            Slot::Open => self.repair_open(io, x, slot, entry)?,
            Slot::Free | Slot::Adding => return Err(RefusedError::busy()),
        }
        self.turn(io, x);
        Ok(())
    }

    /// The first entry after a held log's prefix, written where the table
    /// places it.
    fn repair_held<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        pool: File,
        slot: u32,
        entry: &[Span],
    ) -> Result<(), RefusedError> {
        let g = self.config.geometry;
        let l = &self.logs[slot as usize];
        let op = l.last.op + 1;
        if op > l.landed.op {
            return Err(RefusedError::chain());
        }
        self.validate_spans(x, entry, false)?;
        let size = self.entry_size(io, slot, entry)?;
        let sum = self.seal_or_check(io, slot, entry, size, op, true)?;
        let blocks = g.blocks_of(size);
        let (at, room) = self
            .walk_room(slot, l.last.at)
            .ok_or(RefusedError::chain())?;
        let end = Place {
            pos: at.pos,
            off: at.off + blocks,
        };
        // At `F` and at `t` it is the entry the table names, or none.
        let named = [l.flushed, l.landed]
            .iter()
            .all(|e| e.op != op || (e.sum == sum && e.at == end));
        if blocks > room || !named {
            return Err(RefusedError::chain());
        }
        let off = g.offset(l.block_of(&g, at));
        let ticket = self
            .files
            .write_spans(io, x, pool, entry, off)
            .map_err(RefusedError::of)?;
        self.tag(ticket, Tag::Repair { slot });
        self.busy += 1;
        let log = &mut self.logs[slot as usize];
        *log.note_mut(op) = Note {
            at,
            blocks,
            size,
            sum,
            landed: true,
        };
        log.flying += 1;
        log.repair = Repair::Writing { op };
        Ok(())
    }

    /// An entry an open log holds, by the same entry: first its entry in
    /// the table is marked, and the spans are held until then.
    fn repair_open<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        slot: u32,
        entry: &[Span],
    ) -> Result<(), RefusedError> {
        self.validate_spans(x, entry, false)?;
        let size = self.entry_size(io, slot, entry)?;
        let first = entry.first().ok_or(RefusedError::unaligned())?;
        let (buf, at, _) = span_range(first);
        let body = Self::feed(io, entry, size);
        let header = io
            .buf(buf)
            .get(at..at + F::HEADER)
            .ok_or(RefusedError::unaligned())?;
        let op = F::op(header);
        let l = &self.logs[slot as usize];
        let same = l.holds(op)
            && op <= l.landed.op
            && F::header_holds(header)
            && F::log(header) == l.identity
            && F::sum(header) == l.note(op).sum
            && size == l.note(op).size
            && F::body_holds(header, &body);
        if !same {
            return Err(RefusedError::chain());
        }
        // A page of the receive area cannot be held across a barrier.
        if entry.iter().any(|s| matches!(s, Span::Page { .. })) {
            return Err(RefusedError::extent());
        }
        if entry.len() > SPANS_HELD {
            return Err(RefusedError::too_large());
        }
        // Every span is held, or none.
        if entry
            .iter()
            .any(|s| matches!(*s, Span::Extent { extent, .. } if x.holds(extent).is_none()))
        {
            return Err(RefusedError::extent());
        }
        for (held, span) in entry.iter().enumerate() {
            let Span::Extent { extent, .. } = *span else {
                continue;
            };
            if x.hold(extent).is_err() {
                for earlier in &entry[..held] {
                    if let Span::Extent { extent: e, .. } = *earlier {
                        let released = x.release(e).is_ok();
                        debug_assert!(released, "a span just held");
                    }
                }
                return Err(RefusedError::extent());
            }
        }
        let log = &mut self.logs[slot as usize];
        for (kept, span) in log.spans.iter_mut().zip(entry) {
            *kept = Some(*span);
        }
        log.hold |= REPAIRING;
        log.hold_prefix = op - 1;
        log.change = Change::Mark;
        log.stage = Stage::Staged;
        log.repair = Repair::Marking { op };
        // A deliberate bug the explorations must find: a repair of an
        // open log written before its mark is durable.
        if cfg!(longshore_mutant = "wal_repair_before_mark") {
            log.repair = Repair::Marked { op };
            self.repairs += 1;
        }
        self.due = true;
        Ok(())
    }

    /// Go on with the repairs that waited: a marked entry's write, a held
    /// log's walk, and the walks that waited for room.
    pub(crate) fn repair_step<IO: Io>(&mut self, io: &mut IO, x: &mut Extents) {
        if self.poisoned {
            return;
        }
        let Some(pool) = self.pool else {
            return;
        };
        for n in 0..self.jobs.len() {
            if let Job::Walk(walk) = self.jobs[n]
                && !walk.sent
            {
                self.walk_next(io, x, pool, n, walk);
            }
        }
        if self.repairs == 0 {
            return;
        }
        for slot in 0..u32::try_from(self.logs.len()).unwrap_or(0) {
            match self.logs[slot as usize].repair {
                Repair::Marked { op } => self.repair_write(io, x, pool, slot, op),
                Repair::Walk { op } => self.repair_walk(io, x, pool, slot, op),
                Repair::None
                | Repair::Marking { .. }
                | Repair::Writing { .. }
                | Repair::Walking
                | Repair::Landed { .. }
                | Repair::Riding { .. }
                | Repair::Unmarking { .. } => {}
            }
        }
    }

    /// An open log's mark is durable: write the entry in place, and give
    /// its spans back to their holder.
    fn repair_write<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        pool: File,
        slot: u32,
        op: u64,
    ) {
        let g = self.config.geometry;
        let l = &self.logs[slot as usize];
        let off = g.offset(l.block_of(&g, l.note(op).at));
        let count = l.spans.iter().take_while(|s| s.is_some()).count();
        let Some(first) = l.spans.first().copied().flatten() else {
            return self.poison(WalError::short());
        };
        let mut spans = [first; SPANS_HELD];
        for (to, from) in spans.iter_mut().zip(l.spans.iter().flatten()) {
            *to = *from;
        }
        match self
            .files
            .write_spans(io, x, pool, &spans[..count.min(SPANS_HELD)], off)
        {
            Ok(ticket) => {
                self.tag(ticket, Tag::Repair { slot });
                self.busy += 1;
                self.repairs = self.repairs.saturating_sub(1);
                let log = &mut self.logs[slot as usize];
                log.flying += 1;
                log.repair = Repair::Writing { op };
                Self::release_spans(log.spans.as_mut(), x);
            }
            Err(FileError::Full) => {}
            Err(e) => {
                Self::release_spans(self.logs[slot as usize].spans.as_mut(), x);
                self.poison(WalError::file(e));
            }
        }
    }

    /// Give back the spans held for a repair.
    pub(crate) fn release_spans(spans: &mut [Option<Span>], x: &mut Extents) {
        for span in spans {
            if let Some(Span::Extent { extent, .. }) = span.take() {
                // The hold was taken when the repair was; a stale extent
                // has nothing left to release.
                let released = x.release(extent).is_ok();
                debug_assert!(released, "a span held for a repair");
            }
        }
    }

    /// A held log's entry was written: the walk goes on from it, as
    /// opening's does, in a scan buffer.
    fn repair_walk<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        pool: File,
        slot: u32,
        op: u64,
    ) {
        let Some(n) = self.jobs.iter().position(|j| *j == Job::Free) else {
            return;
        };
        let l = &mut self.logs[slot as usize];
        let end = l.end_of(op);
        l.repair = Repair::Walking;
        self.repairs = self.repairs.saturating_sub(1);
        let walk = Walk {
            slot,
            leg: Leg::ToFlushed,
            op: op + 1,
            at: end.at,
            parent: end.sum,
            blocks: 0,
            again: false,
            width: 0,
            then: Leg::ToFlushed,
            sent: false,
            from: op,
        };
        self.walk_next(io, x, pool, n, walk);
    }

    /// A repair's write finished.
    pub(crate) fn repair_done(&mut self, slot: u32, result: Result<u64, FileError>) {
        let block = u64::from(self.config.geometry.block);
        let l = &mut self.logs[slot as usize];
        l.flying = l.flying.saturating_sub(1);
        let Repair::Writing { op } = l.repair else {
            return;
        };
        let whole = u64::from(l.note(op).blocks) * block;
        match result {
            Ok(n) if n == whole => {}
            Ok(_) => return self.poison(WalError::short()),
            Err(e) => return self.poison(WalError::file(e)),
        }
        if l.slot() == Slot::Held {
            l.repair = Repair::Walk { op };
            self.repairs += 1;
        } else {
            l.repair = Repair::Landed { to: op };
            self.due = true;
        }
    }

    /// A held log's walk after a repair ended at `upto`, with everything
    /// it took above `F` written again: the next barrier covers it.
    pub(crate) fn repair_walked(&mut self, slot: u32, upto: u64) {
        self.logs[slot as usize].repair = Repair::Landed { to: upto };
        self.due = true;
    }

    /// A barrier covered the repair of the log in `slot`: a held log's
    /// prefix moves, and a mark that has done its work is cleared by the
    /// next barrier.
    pub(crate) fn repair_covered(&mut self, slot: u32) {
        let l = &mut self.logs[slot as usize];
        let Repair::Riding { to, .. } = l.repair else {
            return;
        };
        let held = l.slot() == Slot::Held;
        if held {
            l.last = l.end_of(to);
        }
        let whole = held && to == l.landed.op && l.hold == HOLD_SHORT;
        if whole || !held {
            l.hold = 0;
            l.hold_prefix = 0;
            l.change = Change::Unmark;
            l.stage = Stage::Staged;
            l.repair = Repair::Unmarking { to };
            self.due = true;
        } else {
            l.repair = Repair::None;
            l.notes.repaired = Some(to);
        }
    }
}
