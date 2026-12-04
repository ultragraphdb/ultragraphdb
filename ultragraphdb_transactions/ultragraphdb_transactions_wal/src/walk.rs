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

use crate::entry::Place;
use crate::logs::Tag;
use crate::phase::{Job, Leg, Open, Walk};
use crate::state::{Note, Slot};
use crate::{Format, Logs, WalError};
use longshore_common::io::extents::Extents;
use longshore_common::io::Io;
use longshore_file::{File, FileError};

/// Whether the walk goes on beyond its log's target: never, but for a
/// deliberate bug the explorations must find (`wal_walk_past_target`).
fn beyond(links: u32, walk: &Walk, g: &crate::geometry::Geometry) -> bool {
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
            if let Job::Walk(walk) = self.jobs[n] {
                if !walk.sent {
                    self.walk_next(io, x, pool, n, walk);
                }
            }
        }
        let logs = u32::try_from(self.logs.len()).unwrap_or(0);
        while self.opening.cursor < logs && self.opening.step == Open::Walks {
            let slot = self.opening.cursor;
            let l = &self.logs[slot as usize];
            if l.slot != Slot::Free {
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
                    sent: false,
                    from: 0,
                    upto: 0,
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

    /// Submit what the walk `walk` in scan buffer `n` does next.
    pub(crate) fn walk_next<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        pool: File,
        n: usize,
        mut walk: Walk,
    ) {
        let g = self.config.geometry;
        loop {
            let l = &self.logs[walk.slot as usize];
            let (at, blocks) = match walk.leg {
                Leg::ToFlushed if walk.op > l.flushed.op => {
                    walk.leg = Leg::ToTarget;
                    continue;
                }
                // A deliberate bug the explorations must find: a restart
                // reading beyond the target, while its chunk has room.
                Leg::ToTarget if walk.op > l.landed.op && beyond(l.links, &walk, &g) => (
                    walk.at,
                    (g.chunk_blocks - walk.at.off).min(g.blocks_of(l.class.entry_max)),
                ),
                // Arrived at `t`: everything up to it is taken.
                Leg::ToTarget if walk.op > l.landed.op => {
                    walk = self.walk_taken(walk, l.landed.op);
                    continue;
                }
                Leg::ToFlushed | Leg::ToTarget => match self.walk_room(walk.slot, walk.at) {
                    Some((at, room)) => (at, room.min(g.blocks_of(l.class.entry_max))),
                    None => {
                        walk = self.walk_short(walk);
                        continue;
                    }
                },
                // Everything taken above what a table shows flushed was
                // written again: the walk is done.
                Leg::Again if walk.op > walk.upto => {
                    self.jobs[n] = Job::Free;
                    if walk.from != 0 {
                        self.repair_walked(walk.slot, walk.upto);
                    }
                    return;
                }
                Leg::Again | Leg::Writing => {
                    let note = l.note(walk.op);
                    (note.at, note.blocks)
                }
            };
            walk.at = at;
            walk.blocks = blocks;
            walk.sent = true;
            let block = l.block_of(&g, at);
            if !self.scan_read(io, x, pool, n, (block, blocks), Job::Walk(walk)) {
                // No room now: it waits in its scan buffer, unless the
                // set gave up meanwhile.
                walk.sent = false;
                if self.pool.is_some() && !self.poisoned {
                    self.jobs[n] = Job::Walk(walk);
                }
            }
            return;
        }
    }

    /// The walk found no entry at its place, twice: the prefix ends before
    /// it up to `F`, and at `F` beyond it, whatever lies between.
    fn walk_short(&mut self, walk: Walk) -> Walk {
        let l = &self.logs[walk.slot as usize];
        let prefix = match walk.leg {
            Leg::ToFlushed => walk.op - 1,
            // After a repair above `F`, the repaired entry stays.
            Leg::ToTarget | Leg::Again | Leg::Writing => l.flushed.op.max(walk.from),
        };
        self.walk_taken(walk, prefix)
    }

    /// The log's prefix ends at `prefix`. What was taken above what its
    /// entry shows flushed, or above its mark's prefix, is written again.
    fn walk_taken(&mut self, walk: Walk, prefix: u64) -> Walk {
        let l = &mut self.logs[walk.slot as usize];
        let sure = if walk.from != 0 {
            // A repair's walk: the prefix moves when a barrier has
            // covered what it wrote.
            l.flushed.op.max(walk.from)
        } else {
            l.last = l.end_of(prefix);
            let marked = crate::disk::u32_at(&l.raw, 116) != 0;
            if marked {
                l.flushed.op.min(l.hold_prefix)
            } else {
                l.flushed.op
            }
        };
        Walk {
            leg: Leg::Again,
            op: sure.max(l.begin_op - 1) + 1,
            again: false,
            upto: prefix,
            ..walk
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
        let whole = result.is_ok_and(|got| got == u64::from(walk.blocks) * u64::from(g.block));
        walk.sent = false;
        match walk.leg {
            Leg::ToFlushed | Leg::ToTarget => {
                let taken = if whole {
                    self.walk_check(io, n, &walk)
                } else {
                    None
                };
                match taken {
                    Some(note) => {
                        let l = &mut self.logs[walk.slot as usize];
                        if cfg!(longshore_mutant = "wal_walk_past_target") && walk.op > l.landed.op
                        {
                            // Only the walk of the deliberate bug comes
                            // here: the log ends where it found an entry.
                            l.landed = crate::entry::End {
                                op: walk.op,
                                sum: note.sum,
                                at: Place {
                                    pos: note.at.pos,
                                    off: note.at.off + note.blocks,
                                },
                            };
                        }
                        *self.logs[walk.slot as usize].note_mut(walk.op) = note;
                        walk.op += 1;
                        walk.parent = note.sum;
                        walk.at.off += note.blocks;
                        walk.again = false;
                    }
                    // A place that does not verify is read once more
                    // before it is judged.
                    None if !walk.again => walk.again = true,
                    None => walk = self.walk_short(walk),
                }
                self.walk_next(io, x, pool, n, walk);
            }
            Leg::Again if !whole => self.broke(io, WalError::Short),
            Leg::Again => self.walk_write(io, x, pool, n, walk),
            Leg::Writing if !whole => self.broke(io, WalError::Short),
            Leg::Writing => {
                walk.op += 1;
                walk.leg = Leg::Again;
                self.walk_next(io, x, pool, n, walk);
            }
        }
    }

    /// Write the entry in scan buffer `n` again where it was read.
    fn walk_write<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        pool: File,
        n: usize,
        mut walk: Walk,
    ) {
        let g = self.config.geometry;
        let l = &self.logs[walk.slot as usize];
        let off = g.offset(l.block_of(&g, walk.at));
        let range = (self.scan[n], 0, walk.blocks * g.block);
        walk.leg = Leg::Writing;
        walk.sent = true;
        match self.files.write_at(io, x, pool, range, off) {
            Ok(ticket) => {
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
            Err(e) => self.broke(io, WalError::File(e)),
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
