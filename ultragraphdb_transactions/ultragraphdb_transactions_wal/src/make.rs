// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Creating a pool (contract C4): the file opened new, reserved, written
//! through with zeros and synced; only then its header and first flush
//! table written, and the file synced again; then its directory synced.
//! So a valid header is never durable before the zeros under it are, and
//! a crash before the end leaves no valid header.

use crate::disk::put_pool;
use crate::logs::{SetState, Tag};
use crate::phase::Make;
use crate::table::{seal_table, start_table};
use crate::{Event, Format, Logs, Refused, WalError};
use longshore_common::io::extents::Extents;
use longshore_common::io::{Io, OpenFlags};
use longshore_file::{File, FileError, Ticket};

impl<F: Format> Logs<F> {
    /// Create the pool at `path`, which must not exist; `Ready` or
    /// `Failed` reports it. A creation that fails leaves its file for its
    /// user to remove.
    pub fn create<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        path: &str,
    ) -> Result<(), Refused> {
        if self.state != SetState::Empty {
            return Err(Refused::NotOpen);
        }
        self.keep_path(path)?;
        io.buf(self.zero.buf()).fill(0);
        let flags = self.pool_flags().with_create(true).with_exclusive(true);
        let ticket = self.files.open(io, path, flags).map_err(Refused::of)?;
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
    pub(crate) fn keep_path(&mut self, path: &str) -> Result<(), Refused> {
        let bytes = path.as_bytes();
        if bytes.is_empty() || bytes.len() > self.path.len() {
            return Err(Refused::BadPath);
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
        if let Err(e) = result {
            self.fail(io, WalError::File(e));
            return;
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
                Make::Zero
            }
            Make::Zero => {
                self.work.flying -= 1;
                self.writes_flying -= 1;
                let done = self.work.cursor == self.config.geometry.blocks();
                if done && self.work.flying == 0 {
                    Make::FillSync
                } else {
                    Make::Zero
                }
            }
            Make::FillSync => Make::Heads(0),
            Make::Heads(n) if n < 2 => Make::Heads(n + 1),
            Make::Heads(_) => Make::Sync,
            Make::Sync => Make::DirOpen,
            Make::DirOpen => {
                self.dir = file;
                Make::DirSync
            }
            Make::DirSync => Make::DirClose,
            Make::DirClose => {
                self.dir = None;
                self.state = SetState::Ready;
                self.report(Event::Ready);
                Make::Idle
            }
        };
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
            Make::FillSync | Make::Sync => self.files.sync(io, pool, false),
            Make::Heads(n) => self.head_write(io, x, pool, n),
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
                self.tag(ticket, Tag::Pool);
                self.work.sent = true;
            }
            // No room now: again on the next turn.
            Err(FileError::Full) => {}
            Err(e) => self.fail(io, WalError::File(e)),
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
                    self.fail(io, WalError::File(e));
                    return;
                }
            }
        }
    }

    /// Write copy `n` of the pool's header (0 or 1), or the first flush
    /// table (2).
    fn head_write<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        pool: File,
        n: u32,
    ) -> Result<Ticket, FileError> {
        let g = self.config.geometry;
        if n < 2 {
            // A record's staging block is free while the pool is made.
            let (extent, at) = self.staged(self.record_stage(0));
            let out = &mut io.buf(extent.buf())[at as usize..(at + g.block) as usize];
            put_pool(out, &self.config, F::TAG);
            let off = g.offset(u64::from(n));
            return self.files.write_at(io, x, pool, (extent, at, g.block), off);
        }
        let (extent, at) = self.staged(0);
        let len = g.table_blocks * g.block;
        let out = &mut io.buf(extent.buf())[at as usize..(at + len) as usize];
        start_table(out, 1, g.logs);
        seal_table(out);
        let off = g.offset(g.table_at(0));
        self.files.write_at(io, x, pool, (extent, at, len), off)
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

    /// Creating failed: close what was opened, and report.
    pub(crate) fn fail<IO: Io>(&mut self, io: &mut IO, error: WalError) {
        for file in [self.pool.take(), self.dir.take()].into_iter().flatten() {
            // A close is never refused for want of room, and its outcome
            // changes nothing: the slot is freed either way.
            let closing = self.files.close(io, file).is_ok();
            debug_assert!(closing, "a file of the set's was not open");
        }
        self.forget();
        self.report(Event::Failed(error));
    }
}
