// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A log's record (contract C8): the area its user owns, written to the
//! copy that does not hold the higher number, and complete only once a
//! barrier has covered it. It takes no part in where the log begins or
//! ends.

use crate::geometry::{record_area, RECORD_HEAD};
use crate::logs::Tag;
use crate::record::{put_record, Record};
use crate::state::{Change, Slot};
use crate::{Format, Log, Logs, Refused, WalError};
use longshore_common::io::extents::Extents;
use longshore_common::io::Io;
use longshore_file::FileError;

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
    ) -> Result<(), Refused> {
        let pool = self.ready()?;
        let slot = self.live(log)?;
        let g = self.config.geometry;
        let l = &self.logs[slot as usize];
        let taking = matches!(l.slot(), Slot::Open | Slot::Held) && l.change != Change::Remove;
        if !taking || l.area.writing || l.notes.record_set {
            return Err(Refused::Busy);
        }
        let area_len = u32::try_from(area.len()).map_err(|_| Refused::TooLarge)?;
        if area_len > record_area(g.block) {
            return Err(Refused::TooLarge);
        }
        let record = Record {
            // Not reached by counting; a number found on the disk may be
            // near the end, and then it stays there.
            seq: l.area.seq.saturating_add(1),
            slot,
            copy: 1 - l.area.copy,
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
            .map_err(Refused::of)?;
        self.tag(ticket, Tag::Record { slot });
        self.busy += 1;
        self.logs[slot as usize].area.writing = true;
        Ok(())
    }

    /// A record's write finished: the next barrier's sync covers it.
    pub(crate) fn record_done(&mut self, slot: u32, result: Result<u64, FileError>) {
        let whole = u64::from(self.config.geometry.block);
        match result {
            Ok(n) if n == whole => {}
            Ok(_) => return self.poison(WalError::Short),
            Err(e) => return self.poison(WalError::File(e)),
        }
        let l = &mut self.logs[slot as usize];
        l.area.landed = true;
        l.area.seq = l.area.seq.saturating_add(1);
        l.area.copy = 1 - l.area.copy;
        self.due = true;
        // A removal waits for the record's write too.
        self.change_ready(slot);
    }

    /// The record of the log in `slot` is durable: keep what was written
    /// as the log's area.
    pub(crate) fn record_kept<IO: Io>(&mut self, io: &mut IO, slot: u32) {
        let g = self.config.geometry;
        let room = record_area(g.block) as usize;
        let (extent, at) = self.staged(self.record_stage(slot));
        let block = &io.buf(extent.buf())[at as usize..(at + g.block) as usize];
        let len = (crate::disk::u32_at(block, 32) as usize).min(room);
        let from = RECORD_HEAD as usize;
        let to = slot as usize * room;
        self.areas[to..to + len].copy_from_slice(&block[from..from + len]);
        self.logs[slot as usize].area.len = u32::try_from(len).unwrap_or(0);
    }
}
