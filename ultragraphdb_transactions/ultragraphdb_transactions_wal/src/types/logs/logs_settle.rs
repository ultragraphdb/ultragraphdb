// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What opening writes again before it judges (contract C7): the copy
//! that was read of every table block and of every record, in place; the
//! copy of the header or of a record that did not verify, from the other;
//! then one sync.

use crate::errors::wal_error::WalError;
use crate::traits::format::Format;
use crate::types::logs::Logs;
use crate::types::open::Open;
use crate::types::tag::Tag;
use longshore_common::io::Io;
use longshore_common::io::extents::Extents;
use longshore_file::{File, FileError};

impl<F: Format> Logs<F> {
    /// Write again, in place, the copy that was read of every table block
    /// and of every record; then sync.
    pub(crate) fn settle_step<IO: Io>(&mut self, io: &mut IO, x: &mut Extents, pool: File) {
        let g = self.config.geometry;
        let count = g.table_blocks + g.logs;
        while self.opening.step == Open::Settle && self.opening.cursor < count {
            let k = self.opening.cursor;
            let (valid, stage, at) = if k < g.table_blocks {
                let b = self.blocks[k as usize];
                (b.valid, k, g.table_at(b.newest, k))
            } else {
                let slot = k - g.table_blocks;
                let area = self.logs[slot as usize].area;
                (
                    area.valid,
                    self.record_stage(slot),
                    g.record_at(slot, area.copy),
                )
            };
            if valid != [false, false] {
                let (extent, off) = self.staged(stage);
                let range = (extent, off, g.block);
                match self.files.write_at(io, x, pool, range, g.offset(at)) {
                    Ok(ticket) => {
                        self.tag(ticket, Tag::Settle);
                        self.opening.flying += 1;
                        self.busy += 1;
                    }
                    Err(FileError::Full) => return,
                    Err(e) => return self.fail(io, WalError::file(e)),
                }
            }
            self.opening.cursor += 1;
        }
        if self.opening.step == Open::Settle && self.opening.flying == 0 {
            self.opening.step = Open::Heal;
            self.opening.cursor = 0;
        }
        if self.opening.step == Open::Heal {
            self.heal_step(io, x, pool);
        }
        if self.opening.flying > 0
            || self.opening.step != Open::Heal
            || self.opening.cursor <= g.logs
        {
            return;
        }
        match self.files.sync(io, pool, true) {
            Ok(ticket) => {
                self.tag(ticket, Tag::Settle);
                self.opening.flying += 1;
                self.busy += 1;
                self.opening.step = Open::Sync;
            }
            Err(FileError::Full) => {}
            Err(e) => self.fail(io, WalError::file(e)),
        }
    }

    /// Write the copy of the header, or of a record, that did not verify
    /// from the one that did, one at a time: redundancy lost to one fault
    /// is back before a second can take the other copy.
    fn heal_step<IO: Io>(&mut self, io: &mut IO, x: &mut Extents, pool: File) {
        let g = self.config.geometry;
        while self.opening.flying == 0 && self.opening.cursor <= g.logs {
            let k = self.opening.cursor;
            self.opening.cursor += 1;
            let out = self.scan[0];
            let at = if k == 0 {
                let Some(bad) = self.opening.header.iter().position(|v| !v) else {
                    continue;
                };
                let bytes = &mut io.buf(out.buf())[..g.block as usize];
                crate::utils::disk::put_pool(bytes, &self.config, F::TAG);
                g.header_at(u32::try_from(bad).unwrap_or(0))
            } else {
                let slot = k - 1;
                let area = self.logs[slot as usize].area;
                if area.valid[0] == area.valid[1] {
                    continue;
                }
                // The same record, as the other copy.
                let other = 1 - area.copy;
                let (from, off) = self.staged(self.record_stage(slot));
                let len = g.block as usize;
                crate::types::logs::logs_copies::copy_block(
                    io,
                    (from.buf(), off as usize),
                    (out.buf(), 0),
                    len,
                );
                crate::utils::disk::recopy(&mut io.buf(out.buf())[..len], other);
                g.record_at(slot, other)
            };
            match self
                .files
                .write_at(io, x, pool, (out, 0, g.block), g.offset(at))
            {
                Ok(ticket) => {
                    self.tag(ticket, Tag::Settle);
                    self.opening.flying += 1;
                    self.busy += 1;
                }
                Err(FileError::Full) => self.opening.cursor -= 1,
                Err(e) => return self.fail(io, WalError::file(e)),
            }
            return;
        }
    }

    /// A write of what was read, or the sync after them, finished.
    pub(crate) fn settle_done<IO: Io>(&mut self, io: &mut IO, result: Result<u64, FileError>) {
        self.opening.flying = self.opening.flying.saturating_sub(1);
        let got = match result {
            Ok(got) => got,
            Err(e) => return self.fail(io, WalError::file(e)),
        };
        if self.opening.step != Open::Sync && got != u64::from(self.config.geometry.block) {
            return self.fail(io, WalError::short());
        }
        if self.opening.step == Open::Sync {
            // Everything read is durable: judge it.
            self.judged();
        }
    }
}
