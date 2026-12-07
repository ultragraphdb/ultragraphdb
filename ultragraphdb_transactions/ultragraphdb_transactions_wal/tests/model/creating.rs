// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A pool's creation explored (contract C4): its writes complete in any
//! order the bounds allow, and the power is lost before any of them, with
//! what the power loss keeps of the writes no sync covered chosen too.
//! What a crash leaves is refused as no pool, or opens as a whole pool:
//! every block of its table and every record verifying in both copies. A
//! pool reported ready is one after any power loss.

use super::explore::{Bounds, Scenario, Seen, Stepped};
use super::rig::Rig;
use super::world::{explored_rig, BLOCK};
use longshore_common::io::{Completions, Io};
use longshore_common::sim::choose::{Chooser, Fault};
use longshore_common::sim::digest::{Digest, Digester};
use longshore_file::check::{fail, must, Kind};
use longshore_wal::raw::{part_at, Part};
use longshore_wal::{Event, Policy, WalError};
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};

pub const WHOLE: &str = "a crash while a pool is created leaves no pool, or a whole one (C4)";
const INVARIANTS: [&str; 1] = [WHOLE];
pub const LOST: &str = "the power was lost while the pool was created";
pub const MADE: &str = "the pool was created, and the power lost after";
const CASES: [&str; 2] = [LOST, MADE];

/// The seed of the chooser an opening draws from.
const QUIET: u64 = 0x51e7;

/// An exploration of a pool's creation within `bounds`.
#[derive(Clone)]
pub struct Creating {
    bounds: Bounds,
}

impl Creating {
    pub fn new(bounds: Bounds) -> Creating {
        Creating {
            bounds: bounds.steps(200),
        }
    }
}

/// One creation, and how it went.
pub struct World {
    rig: Rig,
    one: Completions,
    over: bool,
    broken: bool,
    /// The cases the last step reached, one bit each.
    just: u16,
}

/// Open the pool, as one outcome of what is on the disk: with a seeded
/// chooser of its own.
fn open(rig: &mut Rig) -> Vec<Event> {
    let sim = rig.io.inner_mut();
    let asked = core::mem::replace(sim.chooser_mut(), Chooser::seeded(QUIET));
    let done = catch_unwind(AssertUnwindSafe(|| rig.open(Policy::Report)));
    *rig.io.inner_mut().chooser_mut() = asked;
    match done {
        Ok(events) => events,
        Err(why) => resume_unwind(why),
    }
}

/// Lose the power and open what is left: a pool `made` and reported
/// ready is one; one not yet reported is refused as none, or is whole.
fn crash(rig: &mut Rig, made: bool) {
    rig.power_loss();
    let from = rig.io.submitted();
    let events = open(rig);
    let whole = events == [Event::Ready];
    if whole {
        both_copies_read(rig, from);
    }
    let none = matches!(
        events.as_slice(),
        [Event::Failed(WalError::NotAPool | WalError::File(_))]
    );
    if !whole && (made || !none) {
        fail(format_args!(
            "a pool {} opened as {events:?} (C4)",
            if made { "created" } else { "half made" }
        ));
    }
}

/// The opening from the `from`-th operation on found a whole pool: it
/// wrote again, in place, copy 0 of every table block and of every
/// record, and no other copy of them. (A crash between the header's two
/// writes leaves one copy of it, which the opening heals.) Opening writes
/// again the copy it took and heals one that did not verify from it
/// (C7); of two copies with one number, as creating leaves them, copy 0
/// is taken (C8). So a copy that did not verify, or a record neither of
/// whose copies did, shows as a write missing or one too many.
fn both_copies_read(rig: &Rig, from: u64) {
    let block = u64::from(BLOCK);
    let mut wrote = Vec::new();
    for s in rig.io.since(from) {
        if let (Kind::Write, _, Some(off)) = s.describe() {
            let part = part_at(&rig.config, off / block);
            wrote.extend(part.filter(|p| matches!(p, Part::Table(..) | Part::Record(..))));
        }
    }
    let expected: Vec<Part> = (0..rig.config.pool_bytes() / block)
        .filter_map(|b| part_at(&rig.config, b))
        .filter(|p| matches!(p, Part::Table(0, _) | Part::Record(0, _)))
        .collect();
    if wrote.len() != expected.len() || !expected.iter().all(|p| wrote.contains(p)) {
        fail(format_args!(
            "a pool opened whole wrote {wrote:?}, not copy 0 of each of {expected:?} (C4)"
        ));
    }
}

/// One step: the power lost, or one completion handed to the set.
fn step(w: &mut World) -> bool {
    w.just = 0;
    let rig = &mut w.rig;
    if rig.io.inner_mut().chooser_mut().chance(Fault::PowerLoss, 1) {
        w.just |= 1;
        crash(rig, false);
        return true;
    }
    if rig.io.outstanding() > 0 {
        must(rig.io.tick(true, &mut w.one), "tick");
        while let Some(c) = w.one.pop() {
            let _: bool = rig.logs.on_completion(&mut rig.io, &mut rig.x, c);
        }
    }
    rig.logs.poll(&mut rig.io, &mut rig.x);
    match rig.logs.next_event() {
        None => false,
        Some(Event::Ready) => {
            w.just |= 2;
            crash(rig, true);
            true
        }
        Some(event) => fail(format_args!("creating a pool reported {event:?}")),
    }
}

impl Scenario for Creating {
    type Run = World;

    fn build(&self, chooser: Chooser) -> World {
        let mut rig = explored_rig(chooser, false);
        must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
        World {
            rig,
            one: Completions::new(1),
            over: false,
            broken: false,
            just: 0,
        }
    }

    fn chooser<'r>(&self, w: &'r World) -> &'r Chooser {
        w.rig.io.inner().chooser()
    }

    fn step(&self, w: &mut World) -> Stepped {
        match catch_unwind(AssertUnwindSafe(|| step(w))) {
            Ok(false) => Stepped::Going,
            Ok(true) => {
                w.over = true;
                Stepped::Ended
            }
            Err(_) => {
                w.broken = true;
                Stepped::Ended
            }
        }
    }

    fn digest(&self, w: &World, d: &mut Digester) {
        w.rig.io.inner().digest_except(&[], d);
        d.add(&w.rig.io.outstanding());
        w.rig.logs.digest(d);
        d.add(&w.rig.x);
        d.add(&(w.over, w.broken));
    }

    fn seen(&self, w: &World) -> Seen {
        let mut seen = Seen::new().settled(w.over);
        if w.broken {
            seen = seen.broken(0);
        }
        for case in 0..CASES.len() {
            if w.just & (1 << case) != 0 {
                seen = seen.reached(case);
            }
        }
        seen
    }

    fn invariants(&self) -> &'static [&'static str] {
        &INVARIANTS
    }

    fn cases(&self) -> &'static [&'static str] {
        &CASES
    }

    fn bounds(&self) -> Bounds {
        self.bounds
    }
}

#[cfg(test)]
mod tests {
    use super::super::explore::{check, explore, replay_broken, Bounds, Failure};
    use super::{Creating, WHOLE};
    use std::time::Duration;

    /// One power loss, and `orders` departures from the first order of
    /// completions: of the writes in flight, and of the writes no sync
    /// covered that the power loss keeps.
    fn creation(orders: u32) -> Creating {
        let bounds = Bounds::new()
            .faults(1)
            .orders(orders)
            .timeout(Duration::from_secs(900))
            .states(2_000_000_000);
        Creating::new(bounds)
    }

    #[test]
    #[cfg_attr(
        debug_assertions,
        ignore = "an exploration: run in release by scripts/test-explore.sh"
    )]
    fn a_crash_while_a_pool_is_created_leaves_no_pool_or_a_whole_one() {
        let report = explore(&creation(2));
        assert!(report.states > 10_000, "{report}");
    }

    #[test]
    #[cfg_attr(
        not(longshore_mutant = "wal_header_before_table"),
        ignore = "needs its --cfg longshore_mutant"
    )]
    fn the_header_written_before_the_table_is_durable_is_found() {
        let scenario = creation(2);
        let failure = check(&scenario).unwrap_err();
        let Failure::Broken { property, answers } = &failure else {
            panic!("{failure}");
        };
        assert_eq!(*property, WHOLE, "{failure}");
        assert_eq!(replay_broken(&scenario, answers), [WHOLE]);
        println!("found with the answers {answers:?}");
    }
}
