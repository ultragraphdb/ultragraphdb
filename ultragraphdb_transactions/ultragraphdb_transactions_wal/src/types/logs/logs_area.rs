// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A log's record (contract C8): the area its user owns, written to the
//! copy that does not hold the higher number, or to both when neither
//! was read, and complete only once a barrier has covered it. It takes no part in where the log begins or
//! ends.

use crate::errors::refused_error::RefusedError;
use crate::errors::wal_error::WalError;
use crate::traits::format::Format;
use crate::types::change::Change;
use crate::types::log::Log;
use crate::types::logs::Logs;
use crate::types::record::Record;
use crate::types::slot::Slot;
use crate::types::tag::Tag;
use crate::utils::geometry::RECORD_HEAD;
use crate::utils::geometry::record_area;
use crate::utils::record::put_record;
use longshore_common::io::Io;
use longshore_common::io::extents::Extents;
use longshore_file::{File, FileError};

impl<F: Format> Logs<F> {
    /// Bytes of a log's record area.
    pub fn record_max(&self) -> u32 {
        record_area(self.config.geometry.block)
    }

    /// Write `area` as the log's record; `RecordSet` reports it durable.
    /// One is in flight for a log at a time.
    pub fn set_record<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        log: Log,
        area: &[u8],
    ) -> Result<(), RefusedError> {
        let pool = self.ready()?;
        let slot = self.live(log)?;
        let g = self.config.geometry;
        let l = &self.logs[slot as usize];
        let taking = matches!(l.slot(), Slot::Open | Slot::Held) && l.change != Change::Remove;
        if !taking || l.area.writing || l.notes.record_set {
            return Err(RefusedError::busy());
        }
        let area_len = u32::try_from(area.len()).map_err(|_| RefusedError::too_large())?;
        if area_len > record_area(g.block) {
            return Err(RefusedError::too_large());
        }
        let next_seq = l.area.seq.saturating_add(1);
        if next_seq >= crate::types::logs::logs_copies::NUMBER_LIMIT {
            return Err(RefusedError::full());
        }
        // Neither copy was read: either may yet verify, with any number,
        // so both are written, copy 0 first.
        let both = l.area.valid == [false, false];
        let record = Record {
            seq: next_seq,
            slot,
            copy: if both { 0 } else { 1 - l.area.copy },
            born: l.born,
            area_len,
        };
        let (extent, at) = self.staged(self.record_stage(slot));
        let out = &mut io.buf(extent.buf())[at as usize..(at + g.block) as usize];
        put_record(out, &record, area);
        let off = g.offset(g.record_at(slot, record.copy));
        let ticket = self
            .files
            .write_at(io, x, pool, (extent, at, g.block), off)
            .map_err(RefusedError::of)?;
        self.tag(ticket, Tag::Record { slot });
        self.busy += 1;
        self.logs[slot as usize].area.writing = true;
        Ok(())
    }

    /// A record's write finished: the next barrier's sync covers it. The
    /// first of two writes the second.
    pub(crate) fn record_done<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        slot: u32,
        result: Result<u64, FileError>,
    ) {
        let g = self.config.geometry;
        match result {
            Ok(n) if n == u64::from(g.block) => {}
            Ok(_) => return self.poison(WalError::short()),
            Err(e) => return self.poison(WalError::file(e)),
        }
        if let (Some(pool), [false, false]) = (self.pool, self.logs[slot as usize].area.valid) {
            self.logs[slot as usize].area.valid = [true, false];
            let (extent, at) = self.staged(self.record_stage(slot));
            crate::utils::disk::recopy(
                &mut io.buf(extent.buf())[at as usize..(at + g.block) as usize],
                1,
            );
            return self.record_second(io, x, pool, slot);
        }
        let l = &mut self.logs[slot as usize];
        l.area.valid = [true, true];
        l.area.landed = true;
        l.area.seq = l.area.seq.saturating_add(1);
        l.area.copy = 1 - l.area.copy;
        self.due = true;
        // A removal waits for the record's write too.
        self.change_ready(slot);
    }

    /// Write copy 1 of the record staged for the log in `slot`, after
    /// copy 0. With no room now, it waits, and `records_step` writes it
    /// from a later turn.
    fn record_second<IO: Io>(&mut self, io: &mut IO, x: &mut Extents, pool: File, slot: u32) {
        let g = self.config.geometry;
        let (extent, at) = self.staged(self.record_stage(slot));
        let off = g.offset(g.record_at(slot, 1));
        let waits = match self.files.write_at(io, x, pool, (extent, at, g.block), off) {
            Ok(ticket) => {
                self.tag(ticket, Tag::Record { slot });
                self.busy += 1;
                false
            }
            Err(FileError::Full) => true,
            Err(e) => {
                self.poison(WalError::file(e));
                false
            }
        };
        self.logs[slot as usize].area.second = waits;
    }

    /// Write the records' second copies that waited for room.
    pub(crate) fn records_step<IO: Io>(&mut self, io: &mut IO, x: &mut Extents) {
        let Some(pool) = self.pool else {
            return;
        };
        for slot in 0..u32::try_from(self.logs.len()).unwrap_or(0) {
            if self.logs[slot as usize].area.second && !self.poisoned {
                self.record_second(io, x, pool, slot);
            }
        }
    }

    /// The record of the log in `slot` is durable: keep what was written
    /// as the log's area.
    pub(crate) fn record_kept<IO: Io>(&mut self, io: &mut IO, slot: u32) {
        let g = self.config.geometry;
        let room = record_area(g.block) as usize;
        let (extent, at) = self.staged(self.record_stage(slot));
        let block = &io.buf(extent.buf())[at as usize..(at + g.block) as usize];
        let len = (crate::utils::disk::u32_at(block, 32) as usize).min(room);
        let from = RECORD_HEAD as usize;
        let to = slot as usize * room;
        self.areas[to..to + len].copy_from_slice(&block[from..from + len]);
        self.logs[slot as usize].area.len = u32::try_from(len).unwrap_or(0);
    }
}
