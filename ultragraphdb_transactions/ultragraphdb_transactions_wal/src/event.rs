// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What the set reports (contract C12): every accepted operation exactly
//! once. Events are kept one a log and kind, and one a read, so their
//! memory is planned and not pulling them loses none.

use crate::state::Change;
use crate::{Format, Log, Logs, Report, WalError};

/// An outcome of the set.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Event {
    /// The pool was created or opened: the set takes every call.
    Ready,
    /// Creating or opening failed; the set is empty again.
    Failed(WalError),
    /// The set was closed.
    Closed,
    /// The set is poisoned; reported once.
    Poisoned(WalError),
    /// The log was added: it takes appends.
    Added {
        /// The log.
        log: Log,
    },
    /// The log was removed: its handle is stale and its slot free.
    Removed {
        /// The log, as its handle was.
        log: Log,
    },
    /// The log's writes have completed through `op`.
    Landed {
        /// The log.
        log: Log,
        /// The op.
        op: u64,
    },
    /// The log is durable through `op`; rises not yet taken are reported
    /// as one.
    Flushed {
        /// The log.
        log: Log,
        /// The op.
        op: u64,
    },
    /// The log's truncation is durable, and it takes appends again.
    Truncated {
        /// The log.
        log: Log,
    },
    /// The log's trim is durable.
    Trimmed {
        /// The log.
        log: Log,
    },
    /// The log's reset is durable.
    Reset {
        /// The log.
        log: Log,
    },
    /// The log's record is durable.
    RecordSet {
        /// The log.
        log: Log,
    },
    /// A read ended: the entry's bytes, verified, or why not.
    Read {
        /// The log.
        log: Log,
        /// The op.
        op: u64,
        /// The entry's size, header and body.
        result: Result<u32, WalError>,
    },
    /// The set was poisoned under an operation of the log, or under its
    /// appends not yet flushed.
    Dropped {
        /// The log.
        log: Log,
    },
    /// A repair is durable. Of a held log: its prefix is now `prefix`,
    /// and when that is its target and nothing else held it, the log is
    /// open. Of an open log: `prefix` is the op repaired.
    Repaired {
        /// The log.
        log: Log,
        /// The prefix, or the op.
        prefix: u64,
    },
    /// Opening found the log: what it holds, and whether it is held.
    /// Reported for every log before `Ready`.
    Opened {
        /// The log.
        log: Log,
        /// What was found.
        report: Report,
    },
    /// Opening cannot vouch for the slot: neither copy of its table block
    /// verified, or one did and shows no log there, where the other may
    /// have held one added since. The slot is free; a log it held is
    /// gone.
    Unreadable {
        /// The slot.
        slot: u32,
    },
}

impl<F: Format> Logs<F> {
    /// The next outcome, if any. Of what waits at once, in this order:
    ///
    /// 1. the events of the set itself: the `Ready` of a creation,
    ///    `Failed`, `Closed`;
    /// 2. the reads', in the order they ended;
    /// 3. the logs', log by log in the order each first had something to
    ///    report, and of one log: `Unreadable`, `Opened`, `Landed`,
    ///    `Flushed`, `RecordSet`, `Repaired`, `Dropped`, and last the
    ///    change that completed (`Added`, `Truncated`, `Trimmed`, `Reset`,
    ///    `Removed`);
    /// 4. the `Ready` of an opening, when every log was reported.
    ///
    /// `Poisoned` is the exception among the set's own: the reads and
    /// every log's events but `Dropped` come before it, a completed change
    /// among them, except that a dropped log's change waits for its
    /// `Dropped`, and both come after it.
    pub fn next_event(&mut self) -> Option<Event> {
        let poisoned = matches!(self.set_events.front(), Some(Event::Poisoned(_)));
        if !poisoned {
            if let Some(event) = self.set_events.pop_front() {
                return Some(event);
            }
        }
        if let Some(event) = self.read_events.pop_front() {
            return Some(event);
        }
        if poisoned {
            for i in 0..self.eventful.len() {
                let slot = self.eventful[i];
                if let Some(event) = self.take_note(slot, false) {
                    return Some(event);
                }
            }
            return self.set_events.pop_front();
        }
        while let Some(&slot) = self.eventful.front() {
            let event = self.take_note(slot, true);
            // A slot with nothing left to report leaves the queue at once:
            // a free one takes `add` again.
            if event.is_none() || !self.logs[slot as usize].has_notes() {
                let popped = self.eventful.pop_front();
                debug_assert!(popped == Some(slot), "the queue of logs with events");
                self.logs[slot as usize].notes.queued = false;
            }
            if event.is_some() {
                return event;
            }
        }
        // Every log was reported: the set is ready.
        core::mem::take(&mut self.ready_pending).then_some(Event::Ready)
    }

    /// The next thing the log in `slot` has to report; what was dropped
    /// under it only if `dropped`.
    fn take_note(&mut self, slot: u32, dropped: bool) -> Option<Event> {
        let l = &mut self.logs[slot as usize];
        // A removed log's events are its own: its handle went stale when
        // the removal took effect.
        let removed = l.notes.done == Some(Change::Remove);
        let log = Log {
            slot,
            generation: l.generation.wrapping_sub(u32::from(removed)),
        };
        if core::mem::take(&mut l.notes.unreadable) {
            return Some(Event::Unreadable { slot });
        }
        if let Some(report) = l.report.take() {
            return Some(Event::Opened { log, report });
        }
        if let Some(op) = l.notes.landed.take() {
            l.notes.reported_landed = l.notes.reported_landed.max(op);
            return Some(Event::Landed { log, op });
        }
        if let Some(op) = l.notes.flushed.take() {
            l.notes.reported_flushed = l.notes.reported_flushed.max(op);
            return Some(Event::Flushed { log, op });
        }
        if core::mem::take(&mut l.notes.record_set) {
            return Some(Event::RecordSet { log });
        }
        if let Some(prefix) = l.notes.repaired.take() {
            return Some(Event::Repaired { log, prefix });
        }
        if dropped && core::mem::take(&mut l.notes.dropped) {
            return Some(Event::Dropped { log });
        }
        if l.notes.dropped {
            return None;
        }
        Some(match l.notes.done.take()? {
            Change::Add => Event::Added { log },
            Change::Trim => Event::Trimmed { log },
            Change::Truncate { .. } => Event::Truncated { log },
            Change::Reset { .. } => Event::Reset { log },
            Change::Remove | Change::None | Change::Opening | Change::Mark | Change::Unmark => {
                Event::Removed { log }
            }
        })
    }

    /// The log in `slot` has something to report.
    pub(crate) fn eventful(&mut self, slot: u32) {
        let l = &mut self.logs[slot as usize];
        if !l.notes.queued {
            l.notes.queued = true;
            self.eventful.push_back(slot);
        }
    }

    /// Report an event of the set itself.
    pub(crate) fn report(&mut self, event: Event) {
        debug_assert!(
            self.set_events.len() < self.set_events.capacity(),
            "a set event too many"
        );
        if self.set_events.len() < self.set_events.capacity() {
            self.set_events.push_back(event);
        }
    }
}
