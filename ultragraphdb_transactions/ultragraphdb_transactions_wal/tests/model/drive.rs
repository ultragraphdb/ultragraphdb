// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The driver of an explored run. A step is one decision of the driver
//! and what follows from it: the power lost or the process ended, and the
//! pool opened and checked; or one completion handed to the set; or the
//! set polled, where a poll does something; or one operation asked of
//! it. So a barrier starts before or after any completion, and takes one
//! completion or several. The simulator asks the same
//! chooser which completion comes first, whether a sync fails and what a
//! power loss leaves of the writes no sync covered.
//!
//! What is not explored is taken quietly: the pool created and the logs
//! brought to where a scenario starts, and every reopening with its
//! checks, are run with a seeded chooser of their own, so that they are
//! one outcome of the state they start from.

use super::model::Slot;
use super::run::{Draw, Explored, Run};
use super::world::{BUFFERS, CLASSES, Campaign, EXPLORED, SLOTS, explored_rig};
use longshore_common::io::{Completions, Io};
use longshore_common::sim::DiskFaults;
use longshore_common::sim::choose::{Chooser, Fault};
use longshore_file::check::{fail, must, some};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use ultragraphdb_transactions_wal::Event;

/// An operation of an explored run.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Act {
    Append,
    Truncate,
    Trim,
    Reset,
    Remove,
    Add,
    Record,
    Read,
    Repair,
    /// Close the pool and open it again.
    Restart,
    /// Close the pool, flip a bit of it on the medium, and open it.
    Flip,
}

/// What a scenario does before its exploration starts, each run to its
/// end before the next.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pre {
    /// Add a log to the slot.
    Add(usize),
    /// Append this many entries to the slot's log.
    Append(usize, u32),
    /// Trim the slot's log through the op.
    Trim(usize, u64),
    /// Set the slot's log's record.
    Record(usize),
    /// Flip a bit of the entry with this op of the slot's log on the
    /// medium, the pool open.
    Damage(usize, u64),
    /// Close the pool, flip a bit of this byte of it on the medium, and
    /// open it: a log it holds is held as a flipped bit holds it.
    Flip(u64),
    /// Close the pool and open it again.
    Restart,
}

/// What a flipped bit falls on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    /// A copy of the pool's header.
    Header,
    /// A copy of a block of the table.
    Table,
    /// A copy of a log's record.
    Record,
    /// An entry of a log.
    Entry,
}

/// What an explored run may do.
#[derive(Clone, Copy, Debug)]
pub struct How {
    /// The operations, and the slots they are asked of.
    pub palette: &'static [Act],
    pub slots: &'static [usize],
    /// How many operations a run asks.
    pub ops: u32,
    /// The power may be lost before any step, within the bound on faults.
    pub power: bool,
    /// And the process may end instead.
    pub exits: bool,
    /// The faults of the disk, each within the bound on faults.
    pub faults: DiskFaults,
    /// A hold a reopening finds is left for the run's operations.
    pub keep_holds: bool,
    /// What is done before the exploration starts.
    pub before: &'static [Pre],
    /// What a flipped bit may fall on.
    pub flips: &'static [Target],
    /// Entries of two blocks, so that a write of one can be torn.
    pub wide: bool,
}

impl How {
    /// `ops` operations of `palette` on `slots`, on a disk that does
    /// nothing wrong.
    pub const fn new(palette: &'static [Act], slots: &'static [usize], ops: u32) -> How {
        How {
            palette,
            slots,
            ops,
            power: false,
            exits: false,
            faults: DiskFaults::NONE,
            keep_holds: false,
            before: &[],
            flips: &[],
            wide: false,
        }
    }
}

/// The cases a step may reach, by their bit.
pub const POWER: usize = 0;
pub const EXIT: usize = 1;
pub const POISONED: usize = 2;
pub const HELD: usize = 3;
pub const WAITED: usize = 4;
pub const REFUSED: usize = 5;
pub const FULL: usize = 6;
pub const REPAIRED: usize = 7;
pub const FLIPPED: usize = 8;
pub const NAMES: [&str; 9] = [
    "the power was lost",
    "the process ended",
    "a failure poisoned the set",
    "a log was found held",
    "a change waited for writes in flight",
    "an append was refused during a change",
    "a log was full",
    "a repair was reported",
    "a bit was flipped",
];

/// The seed of the chooser the quiet parts of a run draw from.
const QUIET: u64 = 0x51e7;

impl Run {
    /// A run whose every decision `chooser` answers: the pool created,
    /// and `how.before` done, quietly.
    pub fn explored(chooser: Chooser, how: How, trace: bool) -> Run {
        let mut rig = explored_rig(chooser, how.wide);
        let buffers = (0..BUFFERS)
            .map(|_| some(rig.x_mut().take(), "a buffer of the run's"))
            .collect();
        let explored = Explored {
            how,
            ops_left: how.ops,
            unpolled: false,
            buffers,
            one: Completions::new(1),
            just: 0,
            reading: None,
            flipped: false,
            damaged: None,
            trace,
            events: Vec::new(),
        };
        let mut run = Run {
            rig,
            slots: (0..SLOTS).map(|_| Slot::new()).collect(),
            draw: Draw(0),
            campaign: Campaign::Clean,
            poisoned: false,
            what: String::from("explored"),
            classes: CLASSES.to_vec(),
            layout: EXPLORED,
            clean: true,
            flipped: false,
            torn: false,
            explored: Some(explored),
            landed: Vec::new(),
            noted: 0,
        };
        run.quiet(|r| {
            must(
                r.rig.call(|logs, io, x| logs.create(io, x, "/pool")),
                "create",
            );
            assert_eq!(must(r.rig.settle(), "settle"), vec![Event::Ready]);
            for pre in how.before {
                r.before(*pre);
            }
            r.settle();
            r.settled();
        });
        run.keep_events_seen();
        run
    }

    /// Keep the rig's events as they are now, for the digest: an explored
    /// run's are copied after it is built and after every step, which is
    /// when the explorer digests it.
    pub fn keep_events_seen(&mut self) {
        if let Some(explored) = self.explored.as_mut() {
            explored.events.clear();
            explored.events.extend_from_slice(self.rig.events_mut());
        }
    }

    /// Say what a step did, when tracing; nothing in an exploration's
    /// build.
    pub fn note(&self, what: core::fmt::Arguments<'_>) {
        #[cfg(not(longshore_explore))]
        if self.explored.as_ref().is_some_and(|e| e.trace) {
            println!("  {what}");
        }
        #[cfg(longshore_explore)]
        let _: (core::fmt::Arguments<'_>, bool) =
            (what, self.explored.as_ref().is_some_and(|e| e.trace));
    }

    /// Run `f` as one outcome of the state it starts from: its draws from
    /// a seeded chooser of its own, on a disk that does nothing wrong.
    pub fn quiet<R>(&mut self, f: impl FnOnce(&mut Run) -> R) -> R {
        let Some(faults) = self.explored.as_ref().map(|e| e.how.faults) else {
            return f(self);
        };
        let io = self.rig.io_mut().inner_mut();
        io.set_disk_faults(DiskFaults::NONE);
        let asked = core::mem::replace(io.chooser_mut(), Chooser::seeded(QUIET));
        // A check that fails unwinds: the exploration's chooser is put
        // back first, for the explorer reads it.
        let done = catch_unwind(AssertUnwindSafe(|| f(self)));
        let back = self.rig.io_mut().inner_mut();
        *back.chooser_mut() = asked;
        back.set_disk_faults(faults);
        match done {
            Ok(r) => r,
            Err(why) => resume_unwind(why),
        }
    }

    /// Hand the set one completion, the one the simulator's chooser
    /// puts first, and take what the set reports. A poll that would then
    /// do something is a step of its own: more completions may come
    /// before it.
    fn complete_one(&mut self) {
        let Some(explored) = self.explored.as_mut() else {
            return;
        };
        let one = &mut explored.one;
        must(self.rig.io_mut().tick(true, one), "tick");
        while let Some(c) = one.pop() {
            let _: bool = self.rig.call(|logs, io, x| logs.on_completion(io, x, c));
        }
        self.events_taken("a completion");
        let unpolled = self.rig.logs().poll_due();
        if let Some(after) = self.explored.as_mut() {
            after.unpolled = unpolled;
        }
    }

    /// Poll the set, and take what it reports.
    fn poll_now(&mut self) {
        self.rig.call(|logs, io, x| logs.poll(io, x));
        self.events_taken("a poll");
        if let Some(explored) = self.explored.as_mut() {
            explored.unpolled = false;
        }
    }

    /// Take the set's events into the model.
    fn events_taken(&mut self, after: &str) {
        while let Some(event) = self.rig.logs_mut().next_event() {
            self.rig.events_mut().push(event);
        }
        // Moved out to be shown, and back: the rig lends its events only
        // mutably, and `note` reads the run.
        let events = std::mem::take(self.rig.events_mut());
        self.note(format_args!("{after}: {events:?}"));
        *self.rig.events_mut() = events;
        self.take_kept();
    }

    /// The power is lost, or the process ends: the pool is opened and
    /// held to the model, and then, since what an opening reports is
    /// durable, the power is lost again and the pool must open the same.
    fn crash_explored(&mut self, exit: bool) {
        self.note(format_args!("{}", if exit { "exit" } else { "power loss" }));
        if exit {
            self.rig.io_mut().inner_mut().process_exit();
            self.rig.io_mut().lost();
            self.rig.call(|logs, _, x| logs.lost(x));
            self.rig.events_mut().clear();
            self.poisoned = false;
            self.clean = false;
            self.mark(EXIT);
        } else {
            self.power_loss();
            self.mark(POWER);
        }
        self.reopen_twice(false);
    }

    /// Open the pool and hold it to the model, lose the power, and open
    /// it again: it must be as it was just reported.
    fn reopen_twice(&mut self, restart: bool) {
        if let Some(explored) = self.explored.as_mut().filter(|_| !restart) {
            // What was in flight ended with the crash.
            explored.reading = None;
        }
        self.quiet(|r| {
            if restart {
                r.settle();
                r.settled();
                r.restart();
            } else {
                r.reopen_checked(false);
            }
        });
        self.power_loss();
        self.quiet(|r| r.reopen_checked(true));
        if let Some(explored) = self.explored.as_mut() {
            explored.unpolled = false;
        }
    }

    /// One step of an explored run; whether the run is over.
    pub fn explore_step(&mut self) -> bool {
        let Some(explored) = self.explored.as_mut() else {
            fail(format_args!("not an explored run"));
        };
        explored.just = 0;
        let how = explored.how;
        if self.poisoned {
            // A poisoned set is closed and opened again to go on.
            self.note(format_args!("poisoned: restart"));
            self.reopen_twice(true);
            return false;
        }
        if how.power && self.fault(Fault::PowerLoss) {
            let exit = how.exits && self.which(2) == 1;
            self.crash_explored(exit);
            return false;
        }
        // What the driver may do now: hand the set a completion, poll
        // it where a poll does something, or ask an operation of it,
        // which a driver does only once it has polled.
        let mut list = [None; super::acts::MOST];
        let unpolled = self.explored.as_ref().is_some_and(|e| e.unpolled);
        let count = if unpolled { 0 } else { self.choices(&mut list) };
        let complete = usize::from(self.rig.io().outstanding() > 0);
        let poll = usize::from(self.rig.logs().poll_due());
        let total = (complete + poll + count) as u64;
        if total == 0 {
            self.note(format_args!("the end"));
            self.reopen_twice(true);
            return true;
        }
        let pick = usize::try_from(self.which(total)).unwrap_or(0);
        if pick < complete {
            self.complete_one();
        } else if pick < complete + poll {
            self.poll_now();
        } else if let Some((act, s)) = list[pick - complete - poll] {
            self.act(act, s);
            if let Some(e) = self.explored.as_mut() {
                e.ops_left = e.ops_left.saturating_sub(1);
            }
        }
        self.check_step();
        false
    }
}
