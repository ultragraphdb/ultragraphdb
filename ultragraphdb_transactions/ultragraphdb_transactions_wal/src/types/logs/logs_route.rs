// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Driving the set (contract C1): every completion of the file set under
//! it is routed to what it was for, and then whatever the set's state now
//! allows is submitted, so no work waits for a call that does not come.

use crate::errors::refused_error::RefusedError;
use crate::errors::wal_error::WalError;
use crate::traits::format::Format;
use crate::types::barrier::Barrier;
use crate::types::change::Change;
use crate::types::event::Event;
use crate::types::job::Job;
use crate::types::log_state::LogState;
use crate::types::logs::Logs;
use crate::types::opening::Opening;
use crate::types::phase::Phase;
use crate::types::repair::Repair;
use crate::types::set_state::SetState;
use crate::types::slot::Slot;
use crate::types::stage::Stage;
use crate::types::table_block::TableBlock;
use crate::types::tag::Tag;
use crate::types::work::Work;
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

    /// Submit what waited for room, and start a barrier if one is due.
    /// The driver calls it after it has given the set a turn's
    /// completions, so one barrier takes everything that turn landed:
    /// started at the first completion, it would give each its own sync.
    pub fn poll<IO: Io>(&mut self, io: &mut IO, x: &mut Extents) {
        self.files.poll(io, x);
        self.polling = true;
        self.turn(io, x);
        self.polling = false;
    }

    /// Whether a poll would do something now: start a barrier, or submit
    /// what waited for room. For a driver under test, which explores
    /// when the set is polled between its completions and skips the
    /// polls that change nothing.
    #[cfg(feature = "sim")]
    #[doc(hidden)]
    pub fn poll_due(&self) -> bool {
        let taking = matches!(
            self.state,
            SetState::Ready | SetState::Closing | SetState::Opening
        );
        let barrier = taking && !self.poisoned && self.due && self.barrier.phase == Phase::Idle;
        barrier || self.files.usage().waiting() > 0
    }

    /// Close the pool; `Closed` reports it. Taken of a set that is ready
    /// or poisoned, and refused with `NotOpen` of any other: one with no
    /// pool, one creating or opening its pool, one already closing. Every
    /// call after this one is refused. The writes and reads in flight are
    /// waited for; then, unless the set is poisoned, a barrier covers
    /// everything written and completes every operation in flight, and a
    /// last one confirms every log's entry. The pool is closed only when
    /// every event before `Closed` has been taken, the `Ready` of the
    /// creation or the opening among them.
    pub fn close<IO: Io>(&mut self, io: &mut IO, x: &mut Extents) -> Result<(), RefusedError> {
        if !matches!(self.state, SetState::Ready | SetState::Poisoned) {
            return Err(RefusedError::not_open());
        }
        if self.pool.is_none() {
            return Err(RefusedError::not_open());
        }
        self.state = SetState::Closing;
        self.turn(io, x);
        Ok(())
    }

    /// The backend lost power, or the process is starting again: forget
    /// everything in flight, release every hold, report nothing; allocates
    /// nothing. The set is empty, ready to open its pool again.
    pub fn lost(&mut self, x: &mut Extents) {
        self.files.power_lost(x);
        for l in &mut *self.logs {
            Self::release_spans(l.spans.as_mut(), x);
        }
        self.forget();
    }

    /// Back to an empty set, keeping every table.
    pub(crate) fn forget(&mut self) {
        self.state = SetState::Empty;
        self.pool = None;
        self.dir = None;
        self.tags.fill(Tag::None);
        self.set_events.clear();
        self.read_events.clear();
        self.eventful.clear();
        self.writes_flying = 0;
        self.busy = 0;
        self.work = Work::IDLE;
        self.barrier = Barrier::IDLE;
        self.barriers_done = 0;
        self.due = false;
        self.poisoned = false;
        self.closing_sent = false;
        self.fail_error = None;
        self.fail_closing = 0;
        self.polling = false;
        self.ready_pending = false;
        self.opening = Opening::IDLE;
        self.jobs.fill(Job::Free);
        self.repairs = 0;
        self.chunks.clear();
        self.blocks.fill(TableBlock::default());
        self.reads.fill(None);
        for l in &mut *self.logs {
            let generation = l.generation.wrapping_add(1);
            let tables = l.tables();
            *l = LogState::recycled(l.class, generation, tables);
        }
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
            self.route(io, x, tag, file, result);
        }
        if self.poisoned {
            for l in &mut *self.logs {
                Self::release_spans(l.spans.as_mut(), x);
            }
        }
        match self.state {
            SetState::Making => self.make_step(io, x),
            SetState::Opening => self.open_step(io, x),
            SetState::Ready => {
                self.records_step(io, x);
                self.repair_step(io, x);
                self.barrier_step(io, x);
            }
            SetState::Closing => self.close_step(io, x),
            SetState::Failing => self.fail_step(io),
            SetState::Empty | SetState::Poisoned => {}
        }
    }

    /// What finished, to what it was for.
    fn route<IO: Io>(
        &mut self,
        io: &mut IO,
        x: &mut Extents,
        tag: Tag,
        file: Option<File>,
        result: Result<u64, FileError>,
    ) {
        if !matches!(tag, Tag::None | Tag::Pool) {
            self.busy = self.busy.saturating_sub(1);
        }
        if self.state == SetState::Failing {
            if matches!(tag, Tag::Pool) {
                if self.work.make == crate::types::make::Make::Zero && self.work.flying > 0 {
                    self.work.flying = self.work.flying.saturating_sub(1);
                    self.writes_flying = self.writes_flying.saturating_sub(1);
                } else {
                    self.fail_closing = self.fail_closing.saturating_sub(1);
                }
            } else if matches!(tag, Tag::Entry { .. }) {
                self.writes_flying = self.writes_flying.saturating_sub(1);
            }
            return;
        }
        // What a poisoned set had in flight ends without effect, but for
        // its reads.
        let dead = self.poisoned && !matches!(tag, Tag::Pool | Tag::Read { .. });
        if dead {
            if matches!(tag, Tag::Entry { .. }) {
                self.writes_flying = self.writes_flying.saturating_sub(1);
            }
            return;
        }
        match tag {
            Tag::None => {}
            Tag::Pool => self.pool_done(io, file, result),
            Tag::Entry { slot, op } => self.entry_done(slot, op, result),
            Tag::Table { index } => self.table_done(index, result),
            Tag::Sync => self.sync_done(io, result),
            Tag::Record { slot } => self.record_done(io, x, slot, result),
            Tag::Read { n } => self.read_done(io, n, result),
            Tag::Open { n } => self.open_done(io, x, n, result),
            Tag::Settle => self.settle_done(io, result),
            Tag::Repair { slot } => self.repair_done(slot, result),
        }
    }

    /// Closing: when nothing is in flight and no barrier is due, close the
    /// pool.
    fn close_step<IO: Io>(&mut self, io: &mut IO, x: &mut Extents) {
        // A repair under way, and a record's copy that waits for room,
        // are finished and reported first.
        self.records_step(io, x);
        self.repair_step(io, x);
        self.barrier_step(io, x);
        let waiting = self
            .logs
            .iter()
            .any(|l| l.repair != Repair::None || l.area.second);
        let walking = self.jobs.iter().any(|j| *j != Job::Free);
        let quiet = !self.due && self.barrier.phase == Phase::Idle && !waiting && !walking;
        let settled = self.poisoned || quiet;
        // What is to report is reported before the set forgets it: an
        // opening's `Ready` too, which waits for every log's report.
        let reported = self.eventful.is_empty()
            && self.read_events.is_empty()
            && self.set_events.is_empty()
            && !self.ready_pending;
        if self.busy > 0 || !settled || !reported || self.closing_sent {
            return;
        }
        let Some(pool) = self.pool else {
            return;
        };
        match self.files.close(io, pool) {
            Ok(ticket) => {
                self.tag(ticket, Tag::Pool);
                self.closing_sent = true;
            }
            Err(FileError::Full) => {}
            Err(_) => {
                self.forget();
                self.report(Event::Closed);
            }
        }
    }

    /// A failure no barrier can pass (contract C11): nothing more is
    /// reported flushed, every operation in flight is dropped, and only
    /// `close` and reads are taken.
    pub(crate) fn poison(&mut self, error: WalError) {
        if self.poisoned {
            return;
        }
        self.poisoned = true;
        if self.state == SetState::Opening {
            // Opening's own barrier failed: opening fails, with why.
            self.opening.error = Some(error);
            return;
        }
        if self.state == SetState::Ready {
            self.state = SetState::Poisoned;
        }
        self.barrier.phase = Phase::Idle;
        self.due = false;
        self.jobs.fill(Job::Free);
        self.repairs = 0;
        self.report(Event::Poisoned(error));
        for slot in 0..u32::try_from(self.logs.len()).unwrap_or(0) {
            let l = &mut self.logs[slot as usize];
            l.area.second = false;
            let waiting = l.stage != Stage::Idle
                || l.area.writing
                || l.repair != Repair::None
                || (l.slot() == Slot::Open && l.last.op > l.flushed.op);
            if l.slot() == Slot::Free || !waiting {
                continue;
            }
            l.change = Change::None;
            l.stage = Stage::Idle;
            l.ride = None;
            l.area.writing = false;
            l.area.landed = false;
            l.area.riding = None;
            l.repair = Repair::None;
            l.notes.dropped = true;
            self.eventful(slot);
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
            SetState::Opening => self.opened(io, file, result),
            SetState::Closing => {
                self.forget();
                self.report(Event::Closed);
            }
            SetState::Empty | SetState::Ready | SetState::Poisoned | SetState::Failing => {}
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
