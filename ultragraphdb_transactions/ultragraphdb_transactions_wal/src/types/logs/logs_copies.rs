// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Which copy opening takes (contract C7, C8): of a table block and of a
//! record there are two, and the one that verifies with the higher number
//! is taken, its bytes kept as they were read. A copy whose number is the
//! highest there is does not verify: no set writes it, and the numbers
//! that go on from it would have nowhere to go.

use crate::traits::format::Format;
use crate::types::bounds::Bounds;
use crate::types::entry::Entry;
use crate::types::head::Head;
use crate::types::logs::Logs;
use crate::utils::entry::entry_of;
use crate::utils::entry::link_of;
use crate::utils::record::record_of;
use crate::utils::table::block_barrier;
use longshore_common::io::Io;

/// A ceiling no set reaches by counting barriers or records (one is taken
/// at a time from 1). A block bearing a number at or above it was not
/// written by a set, and rejecting it here ensures the set's next barrier
/// or record number can never cross the ceiling into an unreadable value.
pub(crate) const NUMBER_LIMIT: u64 = 1 << 63;

impl<F: Format> Logs<F> {
    /// The bounds an entry of class `class` keeps.
    pub(crate) fn bounds(&self, class: u32) -> Bounds {
        let g = &self.config.geometry;
        Bounds {
            quota: g.shares().get(class as usize).map_or(0, |s| s.quota),
            chunks: g.chunks,
            chunk_blocks: g.chunk_blocks,
            entries: u64::from(
                self.config
                    .sizes
                    .classes()
                    .get(class as usize)
                    .map_or(0, |c| c.entries),
            ),
        }
    }

    /// A copy of a table block was read: if it verifies, with every entry
    /// in it, and is newer than the other copy taken, keep its bytes.
    pub(crate) fn table_copy<IO: Io>(
        &mut self,
        io: &mut IO,
        n: usize,
        index: u32,
        copy: u32,
        whole: bool,
    ) -> bool {
        let g = self.config.geometry;
        let Some((class, first, count)) = g.seats(index) else {
            return true;
        };
        let head = Head {
            index,
            copy,
            class,
            count,
        };
        let bounds = self.bounds(class);
        let bytes = &io.buf(self.scan[n].buf())[..g.block as usize];
        let number = if whole {
            block_barrier(bytes, &head).filter(|&number| number < NUMBER_LIMIT)
        } else {
            None
        };
        let Some(number) = number else {
            return false;
        };
        let entries_hold = (first..first + count).all(|slot| {
            g.seat(slot).is_some_and(|seat| {
                let entry = &bytes[seat.at as usize..(seat.at + seat.len) as usize];
                entry_of(entry, &bounds).is_some_and(|e| {
                    !e.live
                        || (e.born >= 1
                            && e.born <= number
                            && crate::traits::format::fits::<F>(e.begin_parent)
                            && crate::traits::format::fits::<F>(e.flushed.sum)
                            && crate::traits::format::fits::<F>(e.target.sum))
                })
            })
        });
        if !entries_hold {
            return false;
        }
        let b = &mut self.blocks[index as usize];
        // A deliberate bug the explorations must find: the copy of a table
        // block chosen by the lower number.
        let higher = if cfg!(longshore_mutant = "wal_copy_by_lower_number") {
            number < b.number
        } else {
            number > b.number
        };
        // Of two with one number, as creating leaves them, copy 0.
        let newer = !b.valid[1 - copy as usize] || higher || (number == b.number && copy == 0);
        b.valid[copy as usize] = true;
        if !newer {
            return true;
        }
        b.number = number;
        b.newest = copy;
        self.opening.highest = self.opening.highest.max(number);
        let (from, to) = (self.scan[n], self.staged(index));
        copy_block(
            io,
            (from.buf(), 0),
            (to.0.buf(), to.1 as usize),
            g.block as usize,
        );
        true
    }

    /// A copy of a record was read: if it verifies and has the higher
    /// number, keep its bytes.
    pub(crate) fn record_copy<IO: Io>(
        &mut self,
        io: &mut IO,
        n: usize,
        slot: u32,
        copy: u32,
        whole: bool,
    ) -> bool {
        let g = self.config.geometry;
        let bytes = &io.buf(self.scan[n].buf())[..g.block as usize];
        let read = whole.then(|| record_of(bytes, slot, copy)).flatten();
        // Its own number, and its `born`, which is a barrier's.
        let Some(record) = read.filter(|r| r.seq < NUMBER_LIMIT && r.born < NUMBER_LIMIT) else {
            return false;
        };
        // Barrier numbers go on above every `born` found.
        self.opening.highest = self.opening.highest.max(record.born);
        let area = &mut self.logs[slot as usize].area;
        // The deliberate bug of `table_copy`, for a record's copies.
        let higher = if cfg!(longshore_mutant = "wal_copy_by_lower_number") {
            record.seq < area.seq
        } else {
            record.seq > area.seq
        };
        let newer =
            !area.valid[1 - copy as usize] || higher || (record.seq == area.seq && copy == 0);
        area.valid[copy as usize] = true;
        if !newer {
            return true;
        }
        area.seq = record.seq;
        area.copy = copy;
        let (from, to) = (self.scan[n], self.staged(self.record_stage(slot)));
        copy_block(
            io,
            (from.buf(), 0),
            (to.0.buf(), to.1 as usize),
            g.block as usize,
        );
        true
    }

    /// Every copy of the table was read: each log as its entry gives it,
    /// in the copy taken; the slots of a block with no copy are lost.
    pub(crate) fn tables_read(&mut self) {
        let g = self.config.geometry;
        for index in 0..g.table_blocks {
            let Some((_, first, count)) = g.seats(index) else {
                continue;
            };
            let b = self.blocks[index as usize];
            for slot in first..first + count {
                if b.valid == [false, false] {
                    self.logs[slot as usize].notes.unreadable = true;
                    self.eventful(slot);
                }
            }
        }
    }

    /// The entry of the log in `slot` as it was read, from the staged copy
    /// of its table block.
    pub(crate) fn read_entry<IO: Io>(&mut self, io: &mut IO, slot: u32) -> Option<Entry> {
        let g = self.config.geometry;
        let seat = g.seat(slot)?;
        if self.blocks[seat.block as usize].valid == [false, false] {
            return None;
        }
        let (extent, at) = self.staged(seat.block);
        let from = (at + seat.at) as usize;
        let bytes = &io.buf(extent.buf())[from..from + seat.len as usize];
        let entry = entry_of(bytes, &self.bounds(seat.class))?;
        let l = &mut self.logs[slot as usize];
        l.raw.copy_from_slice(bytes);
        if entry.live {
            for k in 0..entry.links {
                l.set_link(k, link_of(bytes, k));
            }
        }
        Some(entry)
    }
}

/// Copy `len` bytes between two buffers of the backend.
pub(crate) fn copy_block<IO: Io>(
    io: &mut IO,
    from: (longshore_common::io::BufId, usize),
    to: (longshore_common::io::BufId, usize),
    len: usize,
) {
    let mut held = [0u8; 512];
    let mut done = 0;
    while done < len {
        let n = held.len().min(len - done);
        held[..n].copy_from_slice(&io.buf(from.0)[from.1 + done..from.1 + done + n]);
        io.buf(to.0)[to.1 + done..to.1 + done + n].copy_from_slice(&held[..n]);
        done += n;
    }
}
