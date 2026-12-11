// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Appending (contract C5): an entry sealed in place or checked against
//! the chain, placed at the log's end or at the start of a new chunk, and
//! written from the memory it lies in. What cannot go now is refused, with
//! nothing submitted and nothing held.

use crate::errors::refused_error::RefusedError;
use crate::errors::wal_error::WalError;
use crate::traits::format::Format;
use crate::types::change::Change;
use crate::types::end::End;
use crate::types::link::Link;
use crate::types::log::Log;
use crate::types::log_state::NONE;
use crate::types::logs::Logs;
use crate::types::note::Note;
use crate::types::place::Place;
use crate::types::placing::Placing;
use crate::types::slot::Slot;
use crate::types::tag::Tag;
use longshore_common::io::extents::Extents;
use longshore_common::io::{BufId, Io};
use longshore_file::{FileError, Span};

/// The buffer, the offset and the length of a span.
pub(crate) fn span_range(span: &Span) -> (BufId, usize, usize) {
    match *span {
        Span::Extent { extent, at, len } => (extent.buf(), at as usize, len as usize),
        Span::Page { page, off, len } => (page, off as usize, len as usize),
    }
}

impl<F: Format> Logs<F> {
    /// Append the entry in `entry`, sealing it in place with the next op,
    /// the last entry's `sum` as its parent and the log's identity. Its
    /// op, or why it was refused.
    pub fn append<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        log: Log,
        entry: &[Span],
    ) -> Result<u64, RefusedError> {
        self.append_any(io, x, log, entry, false)
    }

    /// Append an entry sealed elsewhere: taken only if its op is the next,
    /// its parent the last `sum`, its identity the log's, and both its
    /// checksums hold; `Chain` otherwise.
    pub fn append_sealed<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        log: Log,
        entry: &[Span],
    ) -> Result<u64, RefusedError> {
        self.append_any(io, x, log, entry, true)
    }

    fn append_any<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        log: Log,
        entry: &[Span],
        sealed: bool,
    ) -> Result<u64, RefusedError> {
        let pool = self.ready()?;
        let slot = self.live(log)?;
        let l = &self.logs[slot as usize];
        match l.slot() {
            Slot::Open => {}
            Slot::Held => return Err(RefusedError::held()),
            Slot::Free | Slot::Adding => return Err(RefusedError::busy()),
        }
        let taking = matches!(
            l.change,
            Change::None | Change::Trim | Change::Opening | Change::Mark | Change::Unmark
        );
        // A deliberate bug the explorations must find: appends taken
        // again before a truncation's barrier has completed.
        let early = cfg!(longshore_mutant = "wal_append_before_truncated")
            && matches!(l.change, Change::Truncate { .. })
            && l.stage != crate::types::stage::Stage::Waiting;
        if !taking && !early {
            return Err(RefusedError::busy());
        }
        // The last op is never `u64::MAX`: the op after it is the next.
        if l.last.op >= u64::MAX - 1 {
            return Err(RefusedError::full());
        }
        let op = l.last.op + 1;
        self.validate_spans(x, entry, !sealed)?;
        let size = self.entry_size(io, slot, entry)?;
        let placing = self.place_entry(slot, size)?;
        if self.writes_flying >= self.config.sizes.writes {
            return Err(RefusedError::busy());
        }
        let sum = self.seal_or_check(io, slot, entry, size, op, sealed)?;
        let off = self.config.geometry.offset(placing.block);
        let ticket = self
            .files
            .write_spans(io, x, pool, entry, off)
            .map_err(RefusedError::of)?;
        self.tag(ticket, Tag::Entry { slot, op });
        self.placed(slot, op, sum, size, &placing);
        Ok(op)
    }

    /// Validate every span's buffer identity, liveness, holdability,
    /// alignment, and bounds before reading or sealing into caller memory.
    pub(crate) fn validate_spans(
        &self,
        x: &Extents,
        entry: &[Span],
        check_room: bool,
    ) -> Result<(), RefusedError> {
        let block = self.config.geometry.block as usize;
        if entry.is_empty() {
            return Err(RefusedError::unaligned());
        }
        if entry.len() > self.config.sizes.spans as usize {
            return Err(RefusedError::too_large());
        }
        if check_room {
            let cap = self.config.files.tokens().saturating_sub(2);
            if u64::from(self.files.usage().ops()) >= cap {
                return Err(RefusedError::busy());
            }
        }
        for (i, span) in entry.iter().enumerate() {
            match *span {
                Span::Extent { extent, at, len } => {
                    let Some(holds) = x.holds(extent) else {
                        return Err(RefusedError::extent());
                    };
                    let extra = entry[..=i]
                        .iter()
                        .filter(|s| matches!(**s, Span::Extent { extent: e, .. } if e == extent))
                        .count();
                    if u32::from(holds) + u32::try_from(extra).unwrap_or(u32::MAX)
                        > u32::from(u16::MAX)
                    {
                        return Err(RefusedError::extent());
                    }
                    let buf = extent.buf();
                    if !self.limits.is_aligned_buf(buf) {
                        return Err(RefusedError::unaligned());
                    }
                    let (at, len) = (at as usize, len as usize);
                    if len == 0 || !len.is_multiple_of(block) || !at.is_multiple_of(block) {
                        return Err(RefusedError::unaligned());
                    }
                    let cap = self.limits.span(buf).1;
                    if at.checked_add(len).is_none_or(|end| end > cap) {
                        return Err(RefusedError::too_large());
                    }
                }
                Span::Page { page, off, len } => {
                    if !self.limits.is_page(page) {
                        return Err(RefusedError::too_large());
                    }
                    let (off, len) = (off as usize, len as usize);
                    if len == 0 || !len.is_multiple_of(block) || !off.is_multiple_of(block) {
                        return Err(RefusedError::unaligned());
                    }
                    let cap = longshore_common::io::Limits::PAGE as usize;
                    if off.checked_add(len).is_none_or(|end| end > cap) {
                        return Err(RefusedError::too_large());
                    }
                }
            }
        }
        Ok(())
    }

    /// The size the entry's header gives, if the spans are an entry: whole
    /// blocks each, as many as the size fills, the header whole in the
    /// first.
    pub(crate) fn entry_size<IO: Io>(
        &self,
        io: &mut IO,
        slot: u32,
        entry: &[Span],
    ) -> Result<u32, RefusedError> {
        let g = &self.config.geometry;
        let first = entry.first().ok_or(RefusedError::unaligned())?;
        if entry.len() > self.config.sizes.spans as usize {
            return Err(RefusedError::too_large());
        }
        let block = g.block as usize;
        let mut total = 0u64;
        for span in entry {
            let (_, at, len) = span_range(span);
            if len == 0 || !len.is_multiple_of(block) || !at.is_multiple_of(block) {
                return Err(RefusedError::unaligned());
            }
            total += len as u64;
        }
        let (buf, at, len) = span_range(first);
        let bytes = io
            .buf(buf)
            .get(at..at + len)
            .ok_or(RefusedError::unaligned())?;
        let size = F::size(bytes);
        let max = self.logs[slot as usize].class.entry_max;
        if (size as usize) < F::HEADER || size > max {
            return Err(RefusedError::too_large());
        }
        if u64::from(g.blocks_of(size)) * u64::from(g.block) != total {
            return Err(RefusedError::unaligned());
        }
        Ok(size)
    }

    /// The checksum of the body of the entry of `size` bytes in `entry`.
    pub(crate) fn feed<IO: Io>(io: &mut IO, entry: &[Span], size: u32) -> F::Body {
        let mut body = F::Body::default();
        let mut seen = 0usize;
        let end = size as usize;
        for span in entry {
            let (buf, at, len) = span_range(span);
            let from = F::HEADER.saturating_sub(seen).min(len);
            let to = end.saturating_sub(seen).min(len);
            if from < to
                && let Some(bytes) = io.buf(buf).get(at + from..at + to)
            {
                F::body_add(&mut body, bytes);
            }
            seen += len;
        }
        body
    }

    /// Seal the entry in place, or check one sealed elsewhere against the
    /// log's chain; its `sum`.
    pub(crate) fn seal_or_check<IO: Io>(
        &self,
        io: &mut IO,
        slot: u32,
        entry: &[Span],
        size: u32,
        op: u64,
        sealed: bool,
    ) -> Result<u128, RefusedError> {
        let l = &self.logs[slot as usize];
        let (parent, identity) = (l.last.sum, l.identity);
        let body = Self::feed(io, entry, size);
        let first = entry.first().ok_or(RefusedError::unaligned())?;
        let (buf, at, _) = span_range(first);
        let header = io
            .buf(buf)
            .get_mut(at..at + F::HEADER)
            .ok_or(RefusedError::unaligned())?;
        if !sealed {
            F::seal(header, &body, op, parent, identity);
            return Ok(F::sum(header));
        }
        let chained = F::header_holds(header)
            && F::op(header) == op
            && F::parent(header) == parent
            && F::log(header) == identity
            && F::body_holds(header, &body);
        if !chained {
            return Err(RefusedError::chain());
        }
        Ok(F::sum(header))
    }

    /// Where an entry of `size` bytes goes in the log in `slot`: at its
    /// end, or at the start of a new chunk if it does not fit before its
    /// chunk's end; refused at a quota or beyond the window.
    fn place_entry(&self, slot: u32, size: u32) -> Result<Placing, RefusedError> {
        let g = &self.config.geometry;
        let l = &self.logs[slot as usize];
        if l.entries() >= l.index.len() as u64 {
            return Err(RefusedError::full());
        }
        let blocks = g.blocks_of(size);
        let fits = l.links > 0 && l.last.at.off + blocks <= g.chunk_blocks;
        let (at, opens) = if fits {
            (l.last.at, NONE)
        } else {
            if l.owned >= l.class.chunks {
                return Err(RefusedError::full());
            }
            let chunk = self.chunks.find().ok_or(RefusedError::full())?;
            let at = Place {
                pos: l.next_pos(),
                off: 0,
            };
            (at, chunk)
        };
        // An empty log's flushed end lies where its first entry will.
        let from = if l.links == 0 { at } else { l.flushed.at };
        let to = Place {
            pos: at.pos,
            off: at.off + blocks,
        };
        if l.distance(g, from, to) * u64::from(g.block) > l.class.window_bytes {
            return Err(RefusedError::window());
        }
        let block = if opens == NONE {
            l.block_of(g, at)
        } else {
            g.chunk_at(opens)
        };
        Ok(Placing {
            at,
            blocks,
            opens,
            block,
        })
    }

    /// The entry's write was submitted: it is the log's last.
    fn placed(&mut self, slot: u32, op: u64, sum: u128, size: u32, placing: &Placing) {
        let l = &mut self.logs[slot as usize];
        if placing.opens != NONE {
            self.chunks.take(placing.opens, slot);
            if l.links > 0 {
                // What is left of the chunk the log moves on from is dead.
                let last = l.last.at;
                l.set_link(
                    last.pos,
                    Link {
                        used: last.off,
                        ..l.link(last.pos)
                    },
                );
            } else {
                // The first chunk of an empty log: its places begin here.
                l.first_pos = placing.at.pos;
                l.begin = placing.at;
                l.flushed.at = placing.at;
                l.landed.at = placing.at;
            }
            let link = Link {
                chunk: placing.opens,
                used: 0,
            };
            l.set_link(placing.at.pos, link);
            l.links += 1;
            l.owned += 1;
        }
        *l.note_mut(op) = Note {
            at: placing.at,
            blocks: placing.blocks,
            size,
            sum,
            landed: false,
        };
        l.last = End {
            op,
            sum,
            at: Place {
                pos: placing.at.pos,
                off: placing.at.off + placing.blocks,
            },
        };
        l.flying += 1;
        self.writes_flying += 1;
        self.busy += 1;
    }

    /// An entry's write finished: the log's target moves up over every
    /// entry whose write has completed, in order.
    pub(crate) fn entry_done(&mut self, slot: u32, op: u64, result: Result<u64, FileError>) {
        self.writes_flying = self.writes_flying.saturating_sub(1);
        let block = u64::from(self.config.geometry.block);
        let l = &mut self.logs[slot as usize];
        l.flying = l.flying.saturating_sub(1);
        let whole = u64::from(l.note(op).blocks) * block;
        match result {
            Ok(n) if n == whole => {}
            // A gap no target can pass.
            Ok(_) => return self.poison(WalError::short()),
            Err(e) => return self.poison(WalError::file(e)),
        }
        l.note_mut(op).landed = true;
        let before = l.landed.op;
        // A deliberate bug the explorations must find: the target passes
        // a write still in flight, to the entry whose write just completed.
        if cfg!(longshore_mutant = "wal_target_past_in_flight") && op > l.landed.op {
            l.landed = l.end_of(op);
        }
        while l.landed.op < l.last.op && l.note(l.landed.op + 1).landed {
            l.landed = l.end_of(l.landed.op + 1);
        }
        if l.landed.op > before {
            l.notes.landed = Some(l.landed.op);
            self.due = true;
            self.eventful(slot);
        }
        self.change_ready(slot);
    }
}
