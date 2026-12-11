// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Opening a pool (contract C7): the header, then both copies of every
//! table block and of every record. Of each the copy that verifies with
//! the higher number is taken (`copies.rs`); a read that fails counts as
//! bytes that do not verify. What is taken is kept as it was read, to be
//! written again before anything is reported.

use crate::errors::refused_error::RefusedError;
use crate::errors::wal_error::WalError;
use crate::traits::format::Format;
use crate::types::job::Job;
use crate::types::logs::Logs;
use crate::types::open::Open;
use crate::types::opening::Opening;
use crate::types::policy::Policy;
use crate::types::pool_check::PoolCheck;
use crate::types::set_state::SetState;
use crate::types::tag::Tag;
use crate::utils::disk::check_pool;
use longshore_common::io::Io;
use longshore_common::io::extents::Extents;
use longshore_file::{File, FileError};

impl<F: Format> Logs<F> {
    /// Open the pool at `path`; `Opened` reports each log, `Unreadable`
    /// each slot whose table block is lost, then `Ready`; or `Failed`.
    /// `NotOpen` for a set that has a pool or is making, opening or
    /// closing one; `Busy` while an event of the set itself waits to be
    /// taken (the `Failed` or `Closed` of what went before); `BadPath`
    /// for a path that is empty, holds a NUL byte, or is longer than the
    /// file set keeps.
    pub fn open<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        path: &str,
        policy: Policy,
    ) -> Result<(), RefusedError> {
        if self.state != SetState::Empty {
            return Err(RefusedError::not_open());
        }
        // One event of the set itself waits at a time.
        if !self.set_events.is_empty() {
            return Err(RefusedError::busy());
        }
        self.keep_path(path)?;
        let ticket = self
            .files
            .open(io, path, self.pool_flags())
            .map_err(RefusedError::of)?;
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
            Err(e) => self.fail(io, WalError::file(e)),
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
        // Its barrier failed: opening fails, with why.
        if let Some(error) = self.opening.error.take() {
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
                self.broke(io, WalError::file(e));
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
            PoolCheck::Mismatch => return self.fail(io, WalError::mismatch()),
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
            self.fail(io, WalError::not_a_pool());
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
        for n in 0..self.jobs.len() {
            if self.state != SetState::Opening {
                return;
            }
            if let Job::Again { table, index, copy } = self.jobs[n] {
                self.read_again(io, x, pool, n, (table, index, copy));
            }
        }
        while self.state == SetState::Opening && self.opening.cursor < count {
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
        let again = self.jobs.iter().any(|j| matches!(j, Job::Again { .. }));
        if self.opening.flying > 0 || again {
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
        match (job, self.opening.step) {
            (Job::Table { copy, .. }, Open::Header(_)) => self.header_done(io, copy, whole),
            (Job::Table { index, copy, again }, _) => {
                // A copy that does not verify is read once more before it
                // is given up.
                if !self.table_copy(io, n, index, copy, whole) && !again {
                    self.read_again(io, x, pool, n, (true, index, copy));
                }
            }
            (Job::Record { slot, copy, again }, _) => {
                if !self.record_copy(io, n, slot, copy, whole) && !again {
                    self.read_again(io, x, pool, n, (false, slot, copy));
                }
            }
            (Job::Walk(walk), _) => self.walk_done(io, x, n, walk, result),
            (Job::Free | Job::Again { .. }, _) => {}
        }
    }

    /// Read copy `copy` of table block `index` (`table`), or of the
    /// record of the log in slot `index`, once more, in scan buffer `n`.
    /// With no room now, it waits there, and `copies_read` reads it from
    /// a later turn.
    fn read_again<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        pool: File,
        n: usize,
        (table, index, copy): (bool, u32, u32),
    ) {
        let g = self.config.geometry;
        let (at, job) = if table {
            let job = Job::Table {
                index,
                copy,
                again: true,
            };
            (g.table_at(copy, index), job)
        } else {
            let job = Job::Record {
                slot: index,
                copy,
                again: true,
            };
            (g.record_at(index, copy), job)
        };
        let sent = self.scan_read(io, x, pool, n, (at, 1), job);
        // A refusal other than for room failed the opening.
        if !sent && self.state == SetState::Opening {
            self.jobs[n] = Job::Again { table, index, copy };
        }
    }
}
