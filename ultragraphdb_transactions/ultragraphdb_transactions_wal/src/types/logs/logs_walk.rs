// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A log's walk at opening (contract C7): from its beginning through the
//! places its table entry names and no others, taking an entry only at
//! the place, with the op, the parent, the identity and the checksums the
//! walk expects. Entry by entry up to `F`; from `F` to `t` together, or
//! not at all; beyond `t` nothing is read. What is taken and no table
//! shows flushed is then written again in place.

use crate::errors::wal_error::WalError;
use crate::traits::format::Format;
use crate::types::job::Job;
use crate::types::leg::Leg;
use crate::types::logs::Logs;
use crate::types::note::Note;
use crate::types::open::Open;
use crate::types::place::Place;
use crate::types::slot::Slot;
use crate::types::tag::Tag;
use crate::types::walk::Walk;
use longshore_common::io::Io;
use longshore_common::io::extents::Extents;
use longshore_file::{File, FileError};

/// Whether the walk goes on beyond its log's target: never, but for a
/// deliberate bug the explorations must find (`wal_walk_past_target`).
fn beyond(links: u32, walk: &Walk, g: &crate::types::geometry::Geometry) -> bool {
    cfg!(longshore_mutant = "wal_walk_past_target")
        && links > 0
        && !walk.again
        && walk.at.off < g.chunk_blocks
}

impl<F: Format> Logs<F> {
    /// Start the walks of logs not yet walked, as many at once as there
    /// are scan buffers, and go on with those that waited for room.
    pub(crate) fn walks_step<IO: Io>(&mut self, io: &mut IO, x: &mut Extents, pool: File) {
        for n in 0..self.jobs.len() {
            if let Job::Walk(walk) = self.jobs[n]
                && !walk.sent
            {
                self.walk_next(io, x, pool, n, walk);
            }
        }
        let logs = u32::try_from(self.logs.len()).unwrap_or(0);
        while self.opening.cursor < logs && self.opening.step == Open::Walks {
            let slot = self.opening.cursor;
            let l = &self.logs[slot as usize];
            if l.slot() != Slot::Free {
                let Some(n) = self.jobs.iter().position(|j| *j == Job::Free) else {
                    return;
                };
                let walk = Walk {
                    slot,
                    leg: Leg::ToFlushed,
                    op: l.begin_op,
                    at: l.begin,
                    parent: l.begin_parent,
                    blocks: 0,
                    again: false,
                    width: 0,
                    then: Leg::ToFlushed,
                    sent: false,
                    from: 0,
                };
                self.walk_next(io, x, pool, n, walk);
            }
            self.opening.cursor += 1;
        }
        let walking = self.jobs.iter().any(|j| matches!(j, Job::Walk(_)));
        if !walking && self.opening.step == Open::Walks {
            // A deliberate bug the explorations must find: an opening
            // that reports before it has written again and synced.
            if cfg!(longshore_mutant = "wal_open_reports_unsynced") {
                return self.judged();
            }
            self.opening.step = Open::Settle;
            self.opening.cursor = 0;
        }
    }

    /// Where the entry at or after `at` lies in the log in `slot`, and how
    /// many blocks its chunk has for it: `used` bounds every chunk but the
    /// one `t` ends in, which `t`'s place bounds. `None` when the table
    /// names no place there.
    pub(crate) fn walk_room(&self, slot: u32, at: Place) -> Option<(Place, u32)> {
        let l = &self.logs[slot as usize];
        let end = l.landed.at;
        let mut at = at;
        loop {
            // A held log's chain is cut before a chunk that is not its own.
            if at.pos >= l.next_pos() || at.pos > end.pos {
                return None;
            }
            let bound = if at.pos == end.pos {
                end.off
            } else {
                l.link(at.pos).used
            };
            if at.off < bound {
                return Some((at, bound - at.off));
            }
            if at.pos == end.pos {
                return None;
            }
            at = Place {
                pos: at.pos + 1,
                off: 0,
            };
        }
    }

    /// Submit what the walk `walk` in scan buffer `n` does next: the read
    /// of the entry it looks for, or its end; or the write that waited
    /// for room.
    pub(crate) fn walk_next<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        pool: File,
        n: usize,
        mut walk: Walk,
    ) {
        if walk.leg == Leg::Writing {
            return self.walk_write(io, x, pool, n, walk, walk.blocks);
        }
        let g = self.config.geometry;
        let l = &self.logs[walk.slot as usize];
        if walk.leg == Leg::ToFlushed && walk.op > l.flushed.op {
            walk.leg = Leg::ToTarget;
        }
        // A deliberate bug the explorations must find: a walk reading
        // beyond the target, while its chunk has room.
        let past = walk.leg == Leg::ToTarget && walk.op > l.landed.op;
        if past && !beyond(l.links, &walk, &g) {
            // Arrived at `t`: everything up to it is taken.
            let target = l.landed.op;
            return self.walk_end(n, &walk, target);
        }
        let place = if past {
            Some((walk.at, g.chunk_blocks - walk.at.off))
        } else {
            self.walk_room(walk.slot, walk.at)
        };
        let Some((at, room)) = place else {
            let prefix = self.walk_short(&walk);
            return self.walk_end(n, &walk, prefix);
        };
        // The largest entry its class takes, or what a first read that did
        // not verify narrowed it to.
        let wide = room.min(g.blocks_of(l.class.entry_max));
        walk.at = at;
        walk.blocks = if walk.width == 0 {
            wide
        } else {
            walk.width.min(room)
        };
        walk.sent = true;
        let block = l.block_of(&g, at);
        if !self.scan_read(io, x, pool, n, (block, walk.blocks), Job::Walk(walk)) {
            // No room now: it waits in its scan buffer, unless the set
            // gave up meanwhile.
            walk.sent = false;
            if self.pool.is_some() && !self.poisoned {
                self.jobs[n] = Job::Walk(walk);
            }
        }
    }

    /// Where the prefix ends when the walk finds no entry at its place: at
    /// the op before it up to `F`; at `F` beyond, whatever lies between,
    /// or at the entry a repair wrote.
    fn walk_short(&self, walk: &Walk) -> u64 {
        let l = &self.logs[walk.slot as usize];
        match walk.then {
            Leg::ToFlushed => walk.op - 1,
            Leg::ToTarget | Leg::Writing => l.flushed.op.max(walk.from),
        }
    }

    /// The walk is over: the log's prefix ends at `prefix`. A repair's
    /// prefix moves only when a barrier has covered what was written.
    fn walk_end(&mut self, n: usize, walk: &Walk, prefix: u64) {
        self.jobs[n] = Job::Free;
        if walk.from != 0 {
            self.repair_walked(walk.slot, prefix);
        } else {
            let l = &mut self.logs[walk.slot as usize];
            l.last = l.end_of(prefix);
        }
    }

    /// The op above which what a walk takes is written again: what the
    /// log's entry shows flushed, or less, the prefix of its mark.
    fn walk_sure(&self, walk: &Walk) -> u64 {
        let l = &self.logs[walk.slot as usize];
        let marked = if walk.from == 0 {
            crate::utils::disk::u32_at(&l.raw, 116) != 0
        } else {
            l.hold != 0
        };
        if marked {
            l.flushed.op.min(l.hold_prefix)
        } else {
            l.flushed.op
        }
    }

    /// A read or a write of a walk finished.
    pub(crate) fn walk_done<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        n: usize,
        mut walk: Walk,
        result: Result<u64, FileError>,
    ) {
        let Some(pool) = self.pool else {
            return;
        };
        let g = self.config.geometry;
        let expected = u64::from(walk.blocks) * u64::from(g.block);
        let whole = result.is_ok_and(|got| got == expected);
        walk.sent = false;
        if walk.leg == Leg::Writing {
            // The entry was written again where it was read: go on.
            match result {
                Ok(got) if got == expected => {}
                Ok(_) => return self.broke(io, WalError::short()),
                Err(e) => return self.broke(io, WalError::file(e)),
            }
            walk.leg = walk.then;
            return self.walk_next(io, x, pool, n, walk);
        }
        walk.then = walk.leg;
        let taken = if whole {
            self.walk_check(io, n, &walk)
        } else {
            None
        };
        let Some(note) = taken else {
            return self.walk_narrow(io, x, pool, n, walk, whole);
        };
        self.walk_past(&walk, &note);
        *self.logs[walk.slot as usize].note_mut(walk.op) = note;
        let again = walk.op > self.walk_sure(&walk);
        walk.op += 1;
        walk.parent = note.sum;
        walk.at.off += note.blocks;
        walk.again = false;
        walk.width = 0;
        if again {
            // No table shows it flushed: the bytes that verified are
            // written where they were read, before anything rests on them.
            walk.at.off -= note.blocks;
            self.walk_write(io, x, pool, n, walk, note.blocks);
        } else {
            self.walk_next(io, x, pool, n, walk);
        }
    }

    /// Only the walk of a deliberate bug the explorations must find
    /// (`wal_walk_past_target`) does anything here: the log ends where it
    /// found an entry beyond its target.
    fn walk_past(&mut self, walk: &Walk, note: &Note) {
        let l = &mut self.logs[walk.slot as usize];
        if cfg!(longshore_mutant = "wal_walk_past_target") && walk.op > l.landed.op {
            l.landed = crate::types::end::End {
                op: walk.op,
                sum: note.sum,
                at: Place {
                    pos: note.at.pos,
                    off: note.at.off + note.blocks,
                },
            };
        }
    }

    /// its first block alone, and then exactly the blocks its header
    /// names, so that a block beyond the entry cannot take the entry.
    fn walk_narrow<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        pool: File,
        n: usize,
        mut walk: Walk,
        whole: bool,
    ) {
        if !walk.again {
            walk.again = true;
            walk.width = 1;
            return self.walk_next(io, x, pool, n, walk);
        }
        let exact = if whole && walk.width == 1 {
            self.walk_header(io, n, &walk)
        } else {
            None
        };
        match exact {
            Some(blocks) if blocks > 1 => {
                walk.width = blocks;
                self.walk_next(io, x, pool, n, walk);
            }
            Some(_) | None => {
                let prefix = self.walk_short(&walk);
                self.walk_end(n, &walk, prefix);
            }
        }
    }

    /// The blocks of the entry whose first block scan buffer `n` holds, if
    /// its header is the one the walk expects.
    fn walk_header<IO: Io>(&self, io: &mut IO, n: usize, walk: &Walk) -> Option<u32> {
        let g = self.config.geometry;
        let l = &self.logs[walk.slot as usize];
        let header = io.buf(self.scan[n].buf()).get(..F::HEADER)?;
        let chained = F::header_holds(header)
            && F::op(header) == walk.op
            && F::parent(header) == walk.parent
            && F::log(header) == l.identity;
        let size = F::size(header);
        let fits = size as usize >= F::HEADER && size <= l.class.entry_max;
        (chained && fits).then(|| g.blocks_of(size))
    }

    /// Write the `blocks` blocks of the entry in scan buffer `n` again
    /// where they were read. With no room now, the walk waits in its scan
    /// buffer, the bytes kept, and `walk_next` writes them from a later
    /// turn.
    fn walk_write<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        pool: File,
        n: usize,
        mut walk: Walk,
        blocks: u32,
    ) {
        let g = self.config.geometry;
        let l = &self.logs[walk.slot as usize];
        let off = g.offset(l.block_of(&g, walk.at));
        let range = (self.scan[n], 0, blocks * g.block);
        walk.blocks = blocks;
        walk.leg = Leg::Writing;
        walk.sent = false;
        match self.files.write_at(io, x, pool, range, off) {
            Ok(ticket) => {
                walk.at.off += blocks;
                walk.sent = true;
                self.tag(
                    ticket,
                    Tag::Open {
                        n: u32::try_from(n).unwrap_or(0),
                    },
                );
                self.jobs[n] = Job::Walk(walk);
                self.opening.flying += 1;
                self.busy += 1;
            }
            Err(FileError::Full) => self.jobs[n] = Job::Walk(walk),
            Err(e) => self.broke(io, WalError::file(e)),
        }
    }

    /// The entry the walk expects, if it is what scan buffer `n` holds: at
    /// this place, with this op, this parent, the log's identity, a size
    /// its class takes and its chunk has room for, and both checksums; at
    /// `F` and at `t`, with the `sum` and the end the table holds.
    fn walk_check<IO: Io>(&self, io: &mut IO, n: usize, walk: &Walk) -> Option<Note> {
        let g = self.config.geometry;
        let l = &self.logs[walk.slot as usize];
        let len = (walk.blocks * g.block) as usize;
        let bytes = io.buf(self.scan[n].buf()).get(..len)?;
        let header = bytes.get(..F::HEADER)?;
        let chained = F::header_holds(header)
            && F::op(header) == walk.op
            && F::parent(header) == walk.parent
            && F::log(header) == l.identity;
        let size = F::size(header);
        let blocks = g.blocks_of(size);
        let fits = size as usize >= F::HEADER && size <= l.class.entry_max && blocks <= walk.blocks;
        if !chained || !fits {
            return None;
        }
        let mut body = F::Body::default();
        F::body_add(&mut body, bytes.get(F::HEADER..size as usize)?);
        let sum = F::sum(header);
        let end = Place {
            pos: walk.at.pos,
            off: walk.at.off + blocks,
        };
        // A deliberate bug the explorations must find: the entries
        // between `flushed` and the target taken without arriving at
        // the target's checksum.
        let unanchored =
            cfg!(longshore_mutant = "wal_tail_without_target") && walk.op > l.flushed.op;
        let anchored = [l.flushed, l.landed]
            .iter()
            .all(|e| e.op != walk.op || (e.sum == sum && e.at == end));
        (F::body_holds(header, &body) && (anchored || unanchored)).then_some(Note {
            at: walk.at,
            blocks,
            size,
            sum,
            landed: true,
        })
    }
}
