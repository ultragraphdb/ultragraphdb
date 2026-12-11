// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Reading an entry (contract C9): into the caller's memory, verified
//! against the checksum the index holds, and never returned as good if it
//! fails. A failed read poisons nothing.

use longshore_common::io::Io;

use crate::errors::refused_error::RefusedError;
use crate::errors::refused_error::RefusedErrorEnum;
use crate::errors::wal_error::WalError;
use crate::traits::format::Format;
use crate::types::event::Event;
use crate::types::log::Log;
use crate::types::logs::Logs;
use crate::types::reading::Reading;
use crate::types::slot::Slot;
use crate::types::tag::Tag;
use longshore_common::io::extents::{Extent, Extents};
use longshore_file::FileError;

impl<F: Format> Logs<F> {
    /// Read the entry with op `op` into `into`, an extent of the caller's
    /// with room for its blocks from byte `at`; `Read` reports it. `Range`
    /// for an op the log does not hold, `Busy` for one whose write has not
    /// completed or when every read planned is in flight.
    pub fn read<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        log: Log,
        op: u64,
        into: (Extent, u32, u32),
    ) -> Result<(), RefusedError> {
        let pool = match self.ready() {
            Ok(pool) => pool,
            // Reads are taken of a poisoned set too, until it is closed.
            Err(RefusedError(RefusedErrorEnum::Poisoned)) => {
                self.pool.ok_or(RefusedError::not_open())?
            }
            Err(e) => return Err(e),
        };
        let slot = self.live(log)?;
        let g = self.config.geometry;
        let l = &self.logs[slot as usize];
        if l.slot() == Slot::Adding || !l.holds(op) {
            return Err(RefusedError::range());
        }
        let note = *l.note(op);
        if !note.landed {
            return Err(RefusedError::busy());
        }
        let len = note.blocks * g.block;
        if into.2 < len {
            return Err(RefusedError::too_large());
        }
        // A read's event has its room planned: with as many waiting to be
        // taken as reads are planned, another is refused.
        let flying = self.reads.iter().filter(|r| r.is_some()).count();
        if flying + self.read_events.len() >= self.reads.len() {
            return Err(RefusedError::busy());
        }
        let n = self
            .reads
            .iter()
            .position(Option::is_none)
            .ok_or(RefusedError::busy())?;
        let off = g.offset(l.block_of(&g, note.at));
        let ticket = self
            .files
            .read_at(io, x, pool, (into.0, into.1, len), off)
            .map_err(RefusedError::of)?;
        self.tag(
            ticket,
            Tag::Read {
                n: u32::try_from(n).unwrap_or(0),
            },
        );
        self.busy += 1;
        self.reads[n] = Some(Reading {
            log,
            op,
            extent: into.0,
            at: into.1,
            size: note.size,
            sum: note.sum,
        });
        Ok(())
    }

    /// A read finished: report the entry if it verifies.
    pub(crate) fn read_done<IO: Io>(
        &mut self,
        io: &mut IO,
        n: u32,
        result: Result<u64, FileError>,
    ) {
        let Some(r) = self.reads.get_mut(n as usize).and_then(Option::take) else {
            return;
        };
        let block = self.config.geometry.block;
        let whole = u64::from(r.size.div_ceil(block)) * u64::from(block);
        let result = match result {
            Err(e) => Err(WalError::file(e)),
            Ok(got) if got < whole => Err(WalError::short()),
            Ok(_) => self.verify(io, &r),
        };
        self.read_events.push_back(Event::Read {
            log: r.log,
            op: r.op,
            result,
        });
    }

    /// The entry a read brought in, checked: against its log, which may
    /// have dropped it meanwhile, and against the checksum the index held.
    fn verify<IO: Io>(&self, io: &mut IO, r: &Reading) -> Result<u32, WalError> {
        let identity = self.live(r.log).ok().and_then(|slot| {
            let l = &self.logs[slot as usize];
            (l.holds(r.op) && l.note(r.op).sum == r.sum).then_some(l.identity)
        });
        let Some(identity) = identity else {
            return Err(WalError::gone());
        };
        let (at, size) = (r.at as usize, r.size as usize);
        let bytes = io.buf(r.extent.buf()).get(at..at + size);
        let good = bytes.is_some_and(|bytes| {
            let (header, rest) = bytes.split_at(F::HEADER.min(bytes.len()));
            let mut body = F::Body::default();
            F::body_add(&mut body, rest);
            header.len() == F::HEADER
                && F::header_holds(header)
                && F::op(header) == r.op
                && F::log(header) == identity
                && F::sum(header) == r.sum
                && F::size(header) == r.size
                && F::body_holds(header, &body)
        });
        if good {
            Ok(r.size)
        } else {
            Err(WalError::corrupt(r.op))
        }
    }
}
