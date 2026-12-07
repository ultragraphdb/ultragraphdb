// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Opening a pool (contract C7): the header, then both copies of every
//! table block and of every record. Of each the copy that verifies with
//! the higher number is taken; a read that fails counts as bytes that do
//! not verify. What is taken is kept as it was read, to be written again
//! before anything is reported.

use crate::disk::{check_pool, PoolCheck};
use crate::entry::{entry_of, link_of, Bounds, Entry};
use crate::logs::{SetState, Tag};
use crate::phase::{Job, Open, Opening};
use crate::record::record_of;
use crate::table::{block_barrier, Head};
use crate::{Format, Logs, Policy, Refused, WalError};
use longshore_common::io::extents::Extents;
use longshore_common::io::Io;
use longshore_file::{File, FileError};

impl<F: Format> Logs<F> {
    /// Open the pool at `path`; `Opened` reports each log, `Unreadable`
    /// each slot whose table block is lost, then `Ready`; or `Failed`.
    pub fn open<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        path: &str,
        policy: Policy,
    ) -> Result<(), Refused> {
        if self.state != SetState::Empty {
            return Err(Refused::NotOpen);
        }
        // One event of the set itself waits at a time.
        if !self.set_events.is_empty() {
            return Err(Refused::Busy);
        }
        self.keep_path(path)?;
        let ticket = self
            .files
            .open(io, path, self.pool_flags())
            .map_err(Refused::of)?;
        self.tag(ticket, Tag::Pool);
        self.state = SetState::Opening;
        self.opening = Opening {
            step: Open::File,
            alone: policy == Policy::Alone,
            sent: true,
            ..Opening::IDLE
        };
        self.turn(io, x);
        Ok(())
    }

    /// The pool's file was opened, or was not.
    pub(crate) fn opened<IO: Io>(
        &mut self,
        io: &mut IO,
        file: Option<File>,
        result: Result<u64, FileError>,
    ) {
        match result {
            Ok(_) => {
                self.pool = file;
                self.opening.step = Open::Header(0);
                self.opening.sent = false;
            }
            Err(e) => self.fail(io, WalError::File(e)),
        }
    }

    /// A read or a write of a walk failed: opening fails; a repair of a
    /// ready set poisons it.
    pub(crate) fn broke<IO: Io>(&mut self, io: &mut IO, error: WalError) {
        if self.state == SetState::Opening {
            self.fail(io, error);
        } else {
            self.poison(error);
        }
    }

    /// Submit what the step opening is at can now submit.
    pub(crate) fn open_step<IO: Io>(&mut self, io: &mut IO, x: &mut Extents) {
        if self.poisoned {
            // Its barrier failed: opening fails, with why.
            let error = self.opening.error.take().unwrap_or(WalError::Poisoned);
            return self.fail(io, error);
        }
        let Some(pool) = self.pool else {
            return;
        };
        match self.opening.step {
            Open::Idle | Open::File => {}
            Open::Header(copy) => self.header_read(io, x, pool, copy),
            Open::Tables | Open::Records => self.copies_read(io, x, pool),
            Open::Walks => self.walks_step(io, x, pool),
            Open::Settle | Open::Heal | Open::Sync => self.settle_step(io, x, pool),
            Open::Marks => self.marks_step(io, x),
        }
    }

    /// Read `blocks` blocks from block `block` of the pool into scan
    /// buffer `n`, for `job`; whether it was submitted.
    pub(crate) fn scan_read<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        pool: File,
        n: usize,
        (block, blocks): (u64, u32),
        job: Job,
    ) -> bool {
        let g = self.config.geometry;
        let range = (self.scan[n], 0, blocks * g.block);
        match self.files.read_at(io, x, pool, range, g.offset(block)) {
            Ok(ticket) => {
                self.tag(
                    ticket,
                    Tag::Open {
                        n: u32::try_from(n).unwrap_or(0),
                    },
                );
                self.jobs[n] = job;
                self.opening.flying += 1;
                self.busy += 1;
                true
            }
            // No room now: again on the next turn.
            Err(FileError::Full) => false,
            Err(e) => {
                self.broke(io, WalError::File(e));
                false
            }
        }
    }

    fn header_read<IO: Io>(&mut self, io: &mut IO, x: &mut Extents, pool: File, copy: u32) {
        if self.opening.sent {
            return;
        }
        let at = self.config.geometry.header_at(copy);
        let job = Job::Table {
            index: 0,
            copy,
            again: self.opening.cursor == 1,
        };
        self.opening.sent = self.scan_read(io, x, pool, 0, (at, 1), job);
    }

    /// A copy of the header was read: this plan's pool, another's, or
    /// none. Both copies are read, so that one that does not verify is
    /// written again from the other; one that does not verify is read
    /// once more before it is judged.
    fn header_done<IO: Io>(&mut self, io: &mut IO, copy: u32, whole: bool) {
        let block = self.config.geometry.block as usize;
        let bytes = &io.buf(self.scan[0].buf())[..block];
        let check = if whole {
            check_pool(bytes, &self.config, F::TAG)
        } else {
            PoolCheck::NotAPool
        };
        self.opening.sent = false;
        match check {
            PoolCheck::Ours => self.opening.header[copy as usize] = true,
            PoolCheck::Mismatch => return self.fail(io, WalError::Mismatch),
            PoolCheck::NotAPool if self.opening.cursor == 0 => {
                // The same copy, once more.
                self.opening.cursor = 1;
                return;
            }
            PoolCheck::NotAPool => {}
        }
        self.opening.cursor = 0;
        if copy == 0 {
            self.opening.step = Open::Header(1);
        } else if self.opening.header == [false, false] {
            self.fail(io, WalError::NotAPool);
        } else {
            self.opening.step = Open::Tables;
        }
    }

    /// Read the copies of the table's blocks, or of the records, as many
    /// at once as there are scan buffers.
    fn copies_read<IO: Io>(&mut self, io: &mut IO, x: &mut Extents, pool: File) {
        let g = self.config.geometry;
        let tables = self.opening.step == Open::Tables;
        let count = 2 * if tables { g.table_blocks } else { g.logs };
        while self.opening.cursor < count {
            let Some(n) = self.jobs.iter().position(|j| *j == Job::Free) else {
                return;
            };
            let (item, copy) = (self.opening.cursor / 2, self.opening.cursor % 2);
            let again = false;
            let (at, job) = if tables {
                let job = Job::Table {
                    index: item,
                    copy,
                    again,
                };
                (g.table_at(copy, item), job)
            } else {
                let job = Job::Record {
                    slot: item,
                    copy,
                    again,
                };
                (g.record_at(item, copy), job)
            };
            if !self.scan_read(io, x, pool, n, (at, 1), job) {
                return;
            }
            self.opening.cursor += 1;
        }
        if self.opening.flying > 0 {
            return;
        }
        self.opening.cursor = 0;
        if tables {
            self.tables_read();
            self.opening.step = Open::Records;
        } else {
            self.logs_loaded(io);
            self.opening.step = Open::Walks;
        }
    }

    /// A read of opening finished, in scan buffer `n`.
    pub(crate) fn open_done<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        n: u32,
        result: Result<u64, FileError>,
    ) {
        let n = n as usize;
        let job = core::mem::replace(&mut self.jobs[n], Job::Free);
        self.opening.flying = self.opening.flying.saturating_sub(1);
        let block = u64::from(self.config.geometry.block);
        let whole = result.is_ok_and(|got| got == block);
        let Some(pool) = self.pool else {
            return;
        };
        let g = self.config.geometry;
        match (job, self.opening.step) {
            (Job::Table { copy, .. }, Open::Header(_)) => self.header_done(io, copy, whole),
            (Job::Table { index, copy, again }, _) => {
                // A copy that does not verify is read once more before it
                // is given up.
                if !self.table_copy(io, n, index, copy, whole) && !again {
                    let once_more = Job::Table {
                        index,
                        copy,
                        again: true,
                    };
                    let at = (g.table_at(copy, index), 1);
                    let _: bool = self.scan_read(io, x, pool, n, at, once_more);
                }
            }
            (Job::Record { slot, copy, again }, _) => {
                if !self.record_copy(io, n, slot, copy, whole) && !again {
                    let once_more = Job::Record {
                        slot,
                        copy,
                        again: true,
                    };
                    let at = (g.record_at(slot, copy), 1);
                    let _: bool = self.scan_read(io, x, pool, n, at, once_more);
                }
            }
            (Job::Walk(walk), _) => self.walk_done(io, x, n, walk, result),
            (Job::Free, _) => {}
        }
    }

    /// The bounds an entry of class `class` keeps.
    pub(crate) fn bounds(&self, class: u32) -> Bounds {
        let g = &self.config.geometry;
        Bounds {
            quota: g.shares().get(class as usize).map_or(0, |s| s.quota),
            chunks: g.chunks,
            chunk_blocks: g.chunk_blocks,
        }
    }

    /// A copy of a table block was read: if it verifies, with every entry
    /// in it, and is newer than the other copy taken, keep its bytes.
    fn table_copy<IO: Io>(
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
            block_barrier(bytes, &head)
        } else {
            None
        };
        let entries_hold = (first..first + count).all(|slot| {
            g.seat(slot).is_some_and(|seat| {
                let entry = &bytes[seat.at as usize..(seat.at + seat.len) as usize];
                entry_of(entry, &bounds).is_some()
            })
        });
        let Some(number) = number.filter(|_| entries_hold) else {
            return false;
        };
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
    fn record_copy<IO: Io>(
        &mut self,
        io: &mut IO,
        n: usize,
        slot: u32,
        copy: u32,
        whole: bool,
    ) -> bool {
        let g = self.config.geometry;
        let bytes = &io.buf(self.scan[n].buf())[..g.block as usize];
        let Some(record) = whole.then(|| record_of(bytes, slot, copy)).flatten() else {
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
    fn tables_read(&mut self) {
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
