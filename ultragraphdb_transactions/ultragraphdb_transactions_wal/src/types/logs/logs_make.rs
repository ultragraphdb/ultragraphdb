// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Creating a pool (contract C4): the file opened new, reserved and
//! written through with zeros; then both copies of every table block and
//! of every record written, and the file synced; only then its header's
//! two copies written, and the file synced again; then its directory
//! synced. So a header that verifies is never on disk before the zeros,
//! the table and the records under it are durable, a crash before the end
//! leaves no valid header, and every copy of a table block or a record
//! verifies from then on.

use crate::errors::refused_error::RefusedError;
use crate::errors::wal_error::WalError;
use crate::traits::format::Format;
use crate::types::event::Event;
use crate::types::head::Head;
use crate::types::logs::Logs;
use crate::types::make::Make;
use crate::types::record::Record;
use crate::types::set_state::SetState;
use crate::types::tag::Tag;
use crate::utils::disk::put_pool;
use crate::utils::record::put_record;
use crate::utils::table::seal_block;
use crate::utils::table::start_block;
use longshore_common::io::extents::Extents;
use longshore_common::io::{Io, OpenFlags};
use longshore_file::{File, FileError, Ticket};

impl<F: Format> Logs<F> {
    /// Create the pool at `path`, which must not exist; `Ready` or
    /// `Failed` reports it. A creation that fails leaves its file for its
    /// user to remove. RefusedError as [`Logs::open`] is: `NotOpen`, `Busy`,
    /// `BadPath`.
    pub fn create<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        path: &str,
    ) -> Result<(), RefusedError> {
        if self.state != SetState::Empty {
            return Err(RefusedError::not_open());
        }
        // One event of the set itself waits at a time.
        if !self.set_events.is_empty() {
            return Err(RefusedError::busy());
        }
        self.keep_path(path)?;
        io.buf(self.zero.buf()).fill(0);
        let flags = self.pool_flags().with_create(true).with_exclusive(true);
        let ticket = self.files.open(io, path, flags).map_err(RefusedError::of)?;
        self.tag(ticket, Tag::Pool);
        self.state = SetState::Making;
        self.work.make = Make::Open;
        self.work.sent = true;
        self.turn(io, x);
        Ok(())
    }

    /// The flags the pool file is opened with.
    pub(crate) fn pool_flags(&self) -> OpenFlags {
        OpenFlags::NONE
            .with_read(true)
            .with_write(true)
            .with_direct(true)
            .with_dsync(self.config.sizes.durable_writes)
    }

    /// Keep `path` for the steps that need it again.
    pub(crate) fn keep_path(&mut self, path: &str) -> Result<(), RefusedError> {
        let bytes = path.as_bytes();
        if bytes.is_empty() || bytes.len() > self.path.len() {
            return Err(RefusedError::bad_path());
        }
        self.path[..bytes.len()].copy_from_slice(bytes);
        self.path_len = bytes.len();
        Ok(())
    }

    /// A step of creating finished.
    pub(crate) fn make_done<IO: Io>(
        &mut self,
        io: &mut IO,
        file: Option<File>,
        result: Result<u64, FileError>,
    ) {
        let was_zero = self.work.make == Make::Zero;
        let got = match result {
            Ok(got) => got,
            Err(e) => {
                if was_zero {
                    self.work.flying = self.work.flying.saturating_sub(1);
                    self.writes_flying = self.writes_flying.saturating_sub(1);
                }
                return self.fail(io, WalError::file(e));
            }
        };
        if !self.made_whole(got) {
            if was_zero {
                self.work.flying = self.work.flying.saturating_sub(1);
                self.writes_flying = self.writes_flying.saturating_sub(1);
            }
            return self.fail(io, WalError::short());
        }
        self.work.sent = false;
        self.work.make = match self.work.make {
            Make::Idle => Make::Idle,
            Make::Open => {
                self.pool = file;
                Make::Reserve
            }
            Make::Reserve => {
                self.work.cursor = 0;
                self.work.zeroed = 0;
                Make::Zero
            }
            Make::Zero => {
                self.work.flying -= 1;
                self.writes_flying -= 1;
                let done = self.work.cursor == self.config.geometry.blocks();
                if done && self.work.flying == 0 {
                    Make::Tables(0)
                } else {
                    Make::Zero
                }
            }
            Make::Tables(n) if n + 1 < 2 * self.config.geometry.table_blocks => Make::Tables(n + 1),
            Make::Tables(_) => Make::Records(0),
            Make::Records(n) if n + 1 < 2 * self.config.geometry.logs => Make::Records(n + 1),
            // A deliberate bug the explorations must find: the header
            // written before the table under it is durable.
            Make::Records(_) if cfg!(longshore_mutant = "wal_header_before_table") => {
                Make::Heads(0)
            }
            Make::Records(_) => Make::BodySync,
            Make::BodySync => Make::Heads(0),
            Make::Heads(0) => Make::Heads(1),
            Make::Heads(_) => Make::Sync,
            Make::Sync => Make::DirOpen,
            Make::DirOpen => {
                self.dir = file;
                Make::DirSync
            }
            Make::DirSync => Make::DirClose,
            Make::DirClose => {
                for b in &mut *self.blocks {
                    b.valid = [true, true];
                }
                for l in &mut *self.logs {
                    l.area.valid = [true, true];
                }
                self.state = SetState::Ready;
                self.report(Event::Ready);
                Make::Idle
            }
        };
    }

    /// Whether the write of the step creating is at, of `n` bytes, wrote
    /// what was submitted: a whole block of a header, a table block or a
    /// record; the zeros, every byte of the pool once their last write
    /// has completed.
    fn made_whole(&mut self, n: u64) -> bool {
        let g = self.config.geometry;
        match self.work.make {
            Make::Heads(_) | Make::Tables(_) | Make::Records(_) => n == u64::from(g.block),
            Make::Zero => {
                self.work.zeroed += n;
                let last = self.work.cursor == g.blocks() && self.work.flying == 1;
                !last || self.work.zeroed == g.bytes()
            }
            Make::Idle
            | Make::Open
            | Make::Reserve
            | Make::BodySync
            | Make::Sync
            | Make::DirOpen
            | Make::DirSync
            | Make::DirClose => true,
        }
    }

    /// Submit the step creating is at, if it is not in flight.
    pub(crate) fn make_step<IO: Io>(&mut self, io: &mut IO, x: &mut Extents) {
        let Some(pool) = self.pool else {
            return;
        };
        if self.work.make == Make::Zero {
            self.zero_step(io, x, pool);
            return;
        }
        if self.work.sent {
            return;
        }
        let bytes = self.config.geometry.bytes();
        let sent = match self.work.make {
            Make::Idle | Make::Open | Make::Zero => return,
            Make::Reserve => self.files.reserve(io, pool, (0, bytes), false),
            Make::BodySync | Make::Sync => self.files.sync(io, pool, false),
            Make::Heads(n) => self.head_write(io, x, pool, n),
            Make::Tables(n) => self.table_write(io, x, pool, n),
            Make::Records(n) => self.record_write(io, x, pool, n),
            Make::DirOpen => self.dir_open(io),
            Make::DirSync => match self.dir {
                Some(dir) => self.files.sync(io, dir, false),
                None => Err(FileError::NotOpen),
            },
            Make::DirClose => match self.dir {
                Some(dir) => self.files.close(io, dir),
                None => Err(FileError::NotOpen),
            },
        };
        match sent {
            Ok(ticket) => {
                if self.work.make == Make::DirClose {
                    self.dir = None;
                }
                self.tag(ticket, Tag::Pool);
                self.work.sent = true;
            }
            // No room now: again on the next turn.
            Err(FileError::Full) => {}
            Err(e) => self.fail(io, WalError::file(e)),
        }
    }

    /// Write the pool through with zeros, as many writes in flight as the
    /// plan gives.
    fn zero_step<IO: Io>(&mut self, io: &mut IO, x: &mut Extents, pool: File) {
        let g = self.config.geometry;
        let per = u64::from(self.config.aligned_size / g.block);
        while self.work.cursor < g.blocks() && self.writes_flying < self.config.sizes.writes {
            let blocks = per.min(g.blocks() - self.work.cursor);
            let len = u32::try_from(blocks * u64::from(g.block)).unwrap_or(0);
            let off = g.offset(self.work.cursor);
            match self.files.write_at(io, x, pool, (self.zero, 0, len), off) {
                Ok(ticket) => {
                    self.tag(ticket, Tag::Pool);
                    self.work.cursor += blocks;
                    self.work.flying += 1;
                    self.writes_flying += 1;
                }
                Err(FileError::Full) => return,
                Err(e) => {
                    self.fail(io, WalError::file(e));
                    return;
                }
            }
        }
    }

    /// Write copy `n` of the pool's header (0 or 1).
    fn head_write<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        pool: File,
        n: u32,
    ) -> Result<Ticket, FileError> {
        let g = self.config.geometry;
        // Staging block 0 is free while the pool is made.
        let (extent, at) = self.staged(0);
        let out = &mut io.buf(extent.buf())[at as usize..(at + g.block) as usize];
        put_pool(out, &self.config, F::TAG);
        let off = g.offset(g.header_at(n));
        self.files.write_at(io, x, pool, (extent, at, g.block), off)
    }

    /// Write table block `n % table_blocks` of copy `n / table_blocks`,
    /// every entry empty, as barrier 0 left it.
    fn table_write<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        pool: File,
        n: u32,
    ) -> Result<Ticket, FileError> {
        let g = self.config.geometry;
        let (copy, index) = (n / g.table_blocks, n % g.table_blocks);
        let Some((class, _, count)) = g.seats(index) else {
            return Err(FileError::NotOpen);
        };
        let head = Head {
            index,
            copy,
            class,
            count,
        };
        let (extent, at) = self.staged(0);
        let out = &mut io.buf(extent.buf())[at as usize..(at + g.block) as usize];
        start_block(out, 0, &head);
        seal_block(out);
        let off = g.offset(g.table_at(copy, index));
        self.files.write_at(io, x, pool, (extent, at, g.block), off)
    }

    /// Write copy `n % 2` of log slot `n / 2`'s record, empty and of no
    /// log.
    fn record_write<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        pool: File,
        n: u32,
    ) -> Result<Ticket, FileError> {
        let g = self.config.geometry;
        let record = Record {
            seq: 0,
            slot: n / 2,
            copy: n % 2,
            born: 0,
            area_len: 0,
        };
        let (extent, at) = self.staged(0);
        let out = &mut io.buf(extent.buf())[at as usize..(at + g.block) as usize];
        put_record(out, &record, &[]);
        let off = g.offset(g.record_at(record.slot, record.copy));
        self.files.write_at(io, x, pool, (extent, at, g.block), off)
    }

    /// Open the directory the pool lies in.
    fn dir_open<IO: Io>(&mut self, io: &mut IO) -> Result<Ticket, FileError> {
        let path = &self.path[..self.path_len];
        let dir = match path.iter().rposition(|&b| b == b'/') {
            Some(0) => "/",
            Some(i) => core::str::from_utf8(&path[..i]).unwrap_or("."),
            None => ".",
        };
        let flags = OpenFlags::NONE.with_read(true).with_directory(true);
        self.files.open(io, dir, flags)
    }

    /// Creating or opening failed: stop submitting new work, wait for
    /// in-flight ops to finish, close what was opened, and report.
    pub(crate) fn fail<IO: Io>(&mut self, io: &mut IO, error: WalError) {
        if self.state == SetState::Failing {
            return;
        }
        self.state = SetState::Failing;
        self.fail_error = Some(error);
        self.opening.error = None;
        self.poisoned = false;
        self.fail_step(io);
    }

    /// Drain in-flight operations and close open files after a failure.
    pub(crate) fn fail_step<IO: Io>(&mut self, io: &mut IO) {
        if self.busy > 0 || self.work.flying > 0 {
            return;
        }
        if let Some(file) = self.pool {
            match self.files.close(io, file) {
                Ok(ticket) => {
                    self.pool = None;
                    self.tag(ticket, Tag::Pool);
                    self.fail_closing += 1;
                }
                Err(FileError::Full) => return,
                Err(_) => self.pool = None,
            }
        }
        if let Some(file) = self.dir {
            match self.files.close(io, file) {
                Ok(ticket) => {
                    self.dir = None;
                    self.tag(ticket, Tag::Pool);
                    self.fail_closing += 1;
                }
                Err(FileError::Full) => return,
                Err(_) => self.dir = None,
            }
        }
        if self.pool.is_some() || self.dir.is_some() || self.fail_closing > 0 {
            return;
        }
        let error = self.fail_error.take().unwrap_or(WalError::short());
        // What the set had reported and its user not yet taken stays.
        let mut kept = core::mem::take(&mut self.set_events);
        self.forget();
        core::mem::swap(&mut self.set_events, &mut kept);
        self.report(Event::Failed(error));
    }
}
