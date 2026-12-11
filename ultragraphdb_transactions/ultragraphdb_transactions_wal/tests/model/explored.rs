// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The log model explored: every decision of a short run (which
//! operation, of which log, with which op; which completion the set is
//! handed next; whether a sync fails; where the power is lost or the
//! process ends, and what of the writes no sync covered the power loss
//! leaves) answered in every way the bounds allow, with the model's
//! checks, W1 to W12 as far as it states them, judged after every step
//! and at every reopening.
//!
//! The model checks by asserting. A step that fails a check is caught,
//! and the run counts as having broken the contract; what the check said
//! is kept, and the list of answers that led to it replays as an
//! ordinary run.

use super::drive::{How, NAMES};
use super::explore::{Bounds, Scenario, Seen, Stepped};
use super::run::Run;
use longshore_common::sim::choose::Chooser;
use longshore_common::sim::digest::{Digest, Digester};
use std::cell::{Cell, RefCell};
use std::panic::{self, AssertUnwindSafe};
use std::sync::Once;

pub const CONTRACT: &str =
    "the log's contract (W1 to W12, as the model states them) holds at every step and reopening";
const INVARIANTS: [&str; 1] = [CONTRACT];

/// An exploration of the log model: a run of `how` within `bounds`.
#[derive(Clone)]
pub struct Wal {
    bounds: Bounds,
    how: How,
    cases: &'static [usize],
    names: &'static [&'static str],
    trace: bool,
}

/// Steps a run may take: its operations, a turn for each completion they
/// lead to, and its checks.
const STEPS: u32 = 400;

impl Wal {
    /// A run of `how` within `bounds`, which must reach `cases`: bits of
    /// `drive`, named by `names` in the same order.
    pub fn new(how: How, bounds: Bounds) -> Wal {
        Wal {
            bounds: bounds.steps(STEPS),
            how,
            cases: &[],
            names: &[],
            trace: false,
        }
    }

    /// Require these cases to be reached: `cases` by their bits, `names`
    /// their names in the same order.
    pub fn cases(mut self, cases: &'static [usize], names: &'static [&'static str]) -> Wal {
        assert!(cases.iter().zip(names).all(|(c, n)| NAMES[*c] == *n));
        assert_eq!(cases.len(), names.len());
        self.cases = cases;
        self.names = names;
        self
    }

    /// Print every step of a run, to replay one.
    pub fn traced(mut self) -> Wal {
        self.trace = true;
        self
    }
}

/// One run, and how it went.
pub struct World {
    run: Run,
    broken: bool,
    ended: bool,
}

impl World {
    /// Whether a step of the run failed a check.
    pub fn broke(&self) -> bool {
        self.broken
    }
}

std::thread_local! {
    static QUIET: Cell<bool> = const { Cell::new(false) };
    static LAST: RefCell<Option<String>> = const { RefCell::new(None) };
}

/// `f` with this thread's allocations outside the explorer's arena. The
/// hook and the failure kept outlive the step that makes them, while the
/// arena is emptied for every new world and put back to an earlier copy
/// by every restore: what they allocated there would be another world's
/// bytes by the time it is read, or by the exit, when the hook is dropped.
fn outside_arena<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(unix)]
    {
        super::explore::arena::off(f)
    }
    #[cfg(not(unix))]
    {
        f()
    }
}

/// Panics during a step are the model's checks failing: kept, not printed.
/// Panics anywhere else print as they always have.
fn quiet_steps() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        outside_arena(|| {
            let printing = panic::take_hook();
            panic::set_hook(Box::new(move |info| {
                if QUIET.with(Cell::get) {
                    let said = outside_arena(|| info.to_string());
                    LAST.with(|l| *l.borrow_mut() = Some(said));
                } else {
                    printing(info);
                }
            }));
        });
    });
}

/// One step of an exploration, `None` if a check failed in it: its panic
/// is not printed, and what it said is kept for [`last_failure`]. Any
/// panic counts; which check it was is for a test to judge by what it
/// said, which names where it failed.
pub fn caught<R>(step: impl FnOnce() -> R) -> Option<R> {
    quiet_steps();
    QUIET.with(|q| q.set(true));
    let outcome = panic::catch_unwind(AssertUnwindSafe(step));
    QUIET.with(|q| q.set(false));
    outcome
        .map_err(|why| {
            // A check that fails through `fail` unwinds with what it
            // said, past the hook.
            if let Some(said) = why.downcast_ref::<String>() {
                LAST.with(|l| {
                    let _: &mut String = l
                        .borrow_mut()
                        .get_or_insert_with(|| outside_arena(|| said.clone()));
                });
            }
        })
        .ok()
}

/// What the last step that failed a check said, on this thread.
pub fn last_failure() -> Option<String> {
    LAST.with(|l| l.borrow_mut().take())
}

impl Scenario for Wal {
    type Run = World;

    fn build(&self, chooser: Chooser) -> World {
        quiet_steps();
        World {
            run: Run::explored(chooser, self.how, self.trace),
            broken: false,
            ended: false,
        }
    }

    fn chooser<'r>(&self, w: &'r World) -> &'r Chooser {
        w.run.rig.io().inner().chooser()
    }

    fn step(&self, w: &mut World) -> Stepped {
        let r = &mut w.run;
        let stepped = caught(|| r.explore_step());
        r.keep_events_seen();
        match stepped {
            Some(false) => Stepped::Going,
            Some(true) => {
                w.ended = true;
                Stepped::Ended
            }
            None => {
                w.broken = true;
                Stepped::Ended
            }
        }
    }

    fn digest(&self, w: &World, d: &mut Digester) {
        w.run.digest(d);
        d.add(&(w.broken, w.ended));
    }

    fn seen(&self, w: &World) -> Seen {
        let mut seen = Seen::new().settled(w.ended);
        if w.broken {
            seen = seen.broken(0);
        }
        let just = w.run.explored.as_ref().map_or(0, |e| e.just);
        for (i, case) in self.cases.iter().enumerate() {
            if just & (1 << case) != 0 {
                seen = seen.reached(i);
            }
        }
        seen
    }

    fn invariants(&self) -> &'static [&'static str] {
        &INVARIANTS
    }

    fn cases(&self) -> &'static [&'static str] {
        self.names
    }

    fn bounds(&self) -> Bounds {
        self.bounds
    }
}

#[cfg(test)]
#[path = "explored/bugs.rs"]
mod bugs;
#[cfg(test)]
#[path = "explored/scenarios.rs"]
mod scenarios;
#[cfg(test)]
#[expect(
    clippy::panic,
    clippy::expect_used,
    reason = "a test's helper: what it cannot go on from fails the test (UltraGraphDB's lint set has no test exemption)"
)]
#[path = "explored/tests.rs"]
mod tests;
