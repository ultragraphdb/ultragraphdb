// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Driving the set (contract C1): every completion of the file set under
//! it is routed to what it was for, and then whatever the set's state now
//! allows is submitted, so no work waits for a call that does not come.

use crate::logs::{SetState, Tag};
use crate::phase::Work;
use crate::{Event, Format, Logs, Refused};
use longshore_common::io::extents::{Extent, Extents};
use longshore_common::io::{Completion, Io};
use longshore_file::{Event as FileEvent, File, FileError, Ticket};

impl<F: Format> Logs<F> {
    /// Take `c` if it is the set's; whether it was.
    pub fn on_completion<IO: Io>(&mut self, io: &mut IO, x: &mut Extents, c: Completion) -> bool {
        if !self.files.on_completion(io, x, c) {
            return false;
        }
        self.turn(io, x);
        true
    }

    /// Submit what waited for room.
    pub fn poll<IO: Io>(&mut self, io: &mut IO, x: &mut Extents) {
        self.files.poll(io, x);
        self.turn(io, x);
    }

    /// Close the pool; `Closed` reports it.
    pub fn close<IO: Io>(&mut self, io: &mut IO, x: &mut Extents) -> Result<(), Refused> {
        if !matches!(self.state, SetState::Ready | SetState::Poisoned) {
            return Err(Refused::NotOpen);
        }
        let pool = self.pool.ok_or(Refused::NotOpen)?;
        let ticket = self.files.close(io, pool).map_err(Refused::of)?;
        self.tag(ticket, Tag::Pool);
        self.state = SetState::Closing;
        self.turn(io, x);
        Ok(())
    }

    /// The backend lost power, or the process is starting again: forget
    /// everything in flight, release every hold, report nothing; allocates
    /// nothing. The set is empty, ready to open its pool again.
    pub fn lost(&mut self, x: &mut Extents) {
        self.files.power_lost(x);
        self.forget();
    }

    /// Back to an empty set, keeping every table.
    pub(crate) fn forget(&mut self) {
        self.state = SetState::Empty;
        self.pool = None;
        self.dir = None;
        self.tags.fill(Tag::None);
        self.set_events.clear();
        self.writes_flying = 0;
        self.work = Work::IDLE;
    }

    /// Route what the file set finished, then do what can now be done.
    pub(crate) fn turn<IO: Io>(&mut self, io: &mut IO, x: &mut Extents) {
        while let Some(event) = self.files.next_event() {
            let FileEvent::Done {
                ticket,
                file,
                result,
            } = event;
            let i = ticket.index() as usize;
            let tag = core::mem::replace(&mut self.tags[i], Tag::None);
            match tag {
                Tag::None => {}
                Tag::Pool => self.pool_done(io, file, result),
            }
        }
        if self.state == SetState::Making {
            self.make_step(io, x);
        }
    }

    /// A step of creating or closing the pool finished.
    fn pool_done<IO: Io>(
        &mut self,
        io: &mut IO,
        file: Option<File>,
        result: Result<u64, FileError>,
    ) {
        match self.state {
            SetState::Making => self.make_done(io, file, result),
            SetState::Closing => {
                self.forget();
                self.report(Event::Closed);
            }
            SetState::Empty | SetState::Ready | SetState::Poisoned => {}
        }
    }

    /// Remember what the file set's record of `ticket` is doing.
    pub(crate) fn tag(&mut self, ticket: Ticket, tag: Tag) {
        if let Some(t) = self.tags.get_mut(ticket.index() as usize) {
            *t = tag;
        }
    }

    /// Where staging block `k` lies: its buffer and its offset in it.
    pub(crate) fn staged(&self, k: u32) -> (Extent, u32) {
        let block = self.config.geometry.block;
        let per = self.config.aligned_size / block;
        (self.staging[(k / per) as usize], (k % per) * block)
    }

    /// The staging block of log `slot`'s record.
    pub(crate) fn record_stage(&self, slot: u32) -> u32 {
        self.config.geometry.table_blocks + slot
    }
}
