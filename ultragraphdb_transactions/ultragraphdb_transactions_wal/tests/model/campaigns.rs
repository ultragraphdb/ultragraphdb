// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The campaigns: operations drawn from a seed, the set and the model
//! taken through them together, and every reopening checked.

use super::model::Version;
use super::rig::BLOCK;
use super::run::Run;
use super::world::Campaign;
use longshore_common::sim::{DiskFaults, PlacedFault};
use longshore_file::check::{fail, must, some, Kind};
use longshore_wal::Log;

impl Run {
    /// One operation, drawn; a refusal changes nothing in the model.
    fn step(&mut self) {
        let s = self.draw.below(2) as usize;
        let Some(log) = self.slots[s].handle else {
            return self.add_drawn(s);
        };
        let now = self.slots[s].now().clone();
        match self.draw.below(20) {
            0..=11 => self.append_drawn(s, log, &now),
            12..=13 => {
                let after = now.first - 1 + self.draw.below(now.entries.len() as u64 + 1);
                self.truncate(s, log, &now, after);
            }
            14..=15 => {
                let flushed = now.flushed.max(now.first);
                let through = now.first + self.draw.below(flushed + 1 - now.first);
                self.trim(s, log, &now, through);
            }
            16 => {
                let after = now.last() + self.draw.below(5);
                self.reset(s, log, &now, after);
            }
            17 => self.remove(s, log),
            // Four bytes of a fill of the record's own (`ops.rs`), which
            // every opening is held to (`model.rs` has the rules).
            18 => self.record(s, log),
            _ => {}
        }
    }

    /// Add a log to slot `s`'s class, if the model has none there.
    fn add_drawn(&mut self, s: usize) {
        let slot = &self.slots[s];
        if slot.changing || slot.now().exists {
            return;
        }
        let identity = 100 + self.draw.below(1000);
        let _: bool = self.add(0, identity);
    }

    /// Append an entry of a drawn size and fill.
    fn append_drawn(&mut self, s: usize, log: Log, now: &Version) {
        let _: bool = self.append_with(s, log, now, None);
    }

    /// Append an entry of a drawn size and fill, its write, the next
    /// operation the set submits, with `fault` if one is given. Whether
    /// the entry was taken.
    pub fn append_with(
        &mut self,
        s: usize,
        log: Log,
        now: &Version,
        fault: Option<PlacedFault>,
    ) -> bool {
        // The writes in flight hold the extents: let them land first.
        let free = self
            .rig
            .x
            .take()
            .is_some_and(|e| self.rig.x.release(e).is_ok());
        if !free {
            self.settle();
            return false;
        }
        let size = 64 + u32::try_from(self.draw.below(u64::from(2 * BLOCK - 64))).unwrap_or(0);
        let fill = u8::try_from(self.draw.below(250)).unwrap_or(0) + 1;
        let (extent, spans) = self.rig.entry(size, fill);
        let next = self.rig.submitted();
        if let Some(fault) = fault {
            self.rig.io.inner_mut().place_disk_fault(next + 1, fault);
        }
        let taken = self.append_spans(s, log, now, (size, fill), (extent, &spans));
        if taken && fault.is_some() {
            let first = self.rig.io.since(next).next().map(|op| op.describe().0);
            assert_eq!(
                first,
                Some(Kind::WriteSpans),
                "{}: an entry's write",
                self.what
            );
        }
        let _: bool = must(self.rig.x.release(extent), "release");
        taken
    }

    /// Lose power and open again.
    fn crash(&mut self) {
        self.power_loss();
        self.rig.io.inner_mut().set_disk_faults(DiskFaults::NONE);
        self.reopen_checked(false);
        // What opening reported is durable: a second loss changes nothing.
        if self.draw.below(3) == 0 {
            self.power_loss();
            self.reopen_checked(true);
        }
    }

    /// Close the pool, flip one bit of it on the medium, anywhere, and
    /// open it.
    fn flip(&mut self) {
        let bytes = self.rig.config.pool_bytes();
        let at = self.draw.below(bytes);
        let bit = u8::try_from(self.draw.below(8)).unwrap_or(0);
        // Where the bit falls, asked of the open set.
        self.settle();
        let holdable = self.holdable_at(at);
        self.close_for_flip();
        self.flip_closed(at, bit, holdable);
    }

    fn run(&mut self, steps: u32) -> Ended {
        for step in 0..steps {
            if self.poisoned {
                // A poisoned set is closed and opened again to go on.
                self.restart();
                if self.campaign != Campaign::Clean && self.draw.below(2) == 0 {
                    self.crash();
                }
                continue;
            }
            match (self.campaign, self.draw.below(40)) {
                (Campaign::Silent, 0) => {
                    if !self.silently() {
                        return Ended::Unjudged { step };
                    }
                }
                (Campaign::Errors, 0) => {
                    if !self.erring() {
                        return Ended::Unjudged { step };
                    }
                }
                (Campaign::Errors, 1) => self.crash(),
                (Campaign::Exits, 0) => self.exit(),
                (Campaign::Opening, 0) => self.crash_opening(),
                (Campaign::Silent, 1) => {
                    // A pool refused for want of a header ends the run,
                    // judged.
                    if !self.found_out() {
                        return Ended::Judged;
                    }
                }
                (Campaign::Clean, 0) => {
                    self.settle();
                    self.restart();
                }
                (Campaign::Bits, 0) => self.flip(),
                (Campaign::Power | Campaign::Syncs | Campaign::Sectors, 0) => self.crash(),
                (Campaign::Syncs, 1) => {
                    let faults = DiskFaults::NONE.with_sync_fail(300_000);
                    self.rig.io.inner_mut().set_disk_faults(faults);
                }
                (_, 2..=9) => self.settle(),
                (_, 10..=19) => self.turn(),
                _ => self.step(),
            }
            self.landings();
            // What the set shows between two steps (W2).
            self.check_step();
        }
        self.settle();
        self.settled();
        if self.campaign == Campaign::Silent {
            let _: bool = self.found_out();
        } else {
            self.restart();
        }
        Ended::Judged
    }
}

/// How a campaign's run ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ended {
    /// It took every step and was judged at its end, or ended at a
    /// judgment: a pool refused, as it must be, for want of a header.
    Judged,
    /// It stopped before step `step` was taken: a fault it placed waits
    /// for an operation the run cannot name (`silently`, `erring`), so
    /// what the fault does is judged by nothing.
    Unjudged { step: u32 },
}

/// The campaign `campaign` over its seeds, or the one seed `WAL_MODEL`
/// names for it. A campaign of any number of seeds fails if more than
/// [`SPARE`] of its runs beyond those that ended judged did not;
/// `WAL_MODEL_TRACE` prints the counts.
pub fn campaign(campaign: Campaign) {
    let name = format!("{campaign:?}");
    let replay = std::env::var("WAL_MODEL").ok();
    if let Some(replay) = replay.as_deref() {
        let (which, seed) = some(replay.split_once(':'), "WAL_MODEL=<Campaign>:<seed>");
        let names = Campaign::ALL.map(|c| format!("{c:?}"));
        if !names.iter().any(|n| n == which) {
            fail(format_args!(
                "WAL_MODEL names no campaign: {which:?}; there are {}",
                names.join(", ")
            ));
        }
        if which == name {
            let seed = must(seed.parse::<u64>(), "a seed");
            let ended = Run::new(campaign, seed).run(400);
            println!("{replay}: {ended:?}");
        }
        return;
    }
    let seeds = std::env::var("WAL_MODEL_SEEDS").ok();
    let seeds = seeds.and_then(|n| n.parse::<u64>().ok()).unwrap_or(40);
    let mut judged = 0u64;
    let mut steps = Vec::new();
    for seed in 1..=seeds {
        match Run::new(campaign, seed).run(400) {
            Ended::Judged => judged += 1,
            Ended::Unjudged { step } => steps.push(step),
        }
    }
    if std::env::var("WAL_MODEL_TRACE").is_ok() {
        steps.sort_unstable();
        let median = steps.get(steps.len() / 2);
        println!(
            "{name}: {seeds} runs, {judged} ended judged, {} unjudged (the median at step {median:?})",
            steps.len()
        );
    }
    let unjudged = steps.len() as u64;
    assert!(
        enough_judged(judged, unjudged),
        "{name}: {judged} of {seeds} runs ended judged, {unjudged} unjudged; more than {SPARE} beyond the judged"
    );
}

/// Unjudged runs a campaign may have beyond its judged ones: a few, for
/// the first seeds, where `Silent` and `Errors` may end unjudged one
/// after another (seeds 1 and 2 of `Errors` do).
const SPARE: u64 = 4;

/// Whether enough of a campaign's runs ended judged: no more unjudged
/// than judged, but for [`SPARE`]. At the default 40 seeds that is at
/// least 18 judged; `Silent` has 25, `Errors` 30, every other campaign
/// all 40; at 400, 264 and 300.
fn enough_judged(judged: u64, unjudged: u64) -> bool {
    unjudged <= judged + SPARE
}

#[test]
fn the_judged_runs_are_counted_at_every_number_of_seeds() {
    // The default 40: none judged, or too few, fails.
    assert!(!enough_judged(0, 40));
    assert!(!enough_judged(17, 23));
    assert!(enough_judged(18, 22));
    // A few seeds, every one unjudged: a start, no failure.
    assert!(enough_judged(0, 1));
    assert!(enough_judged(0, SPARE));
    assert!(!enough_judged(0, SPARE + 1));
    // Many seeds: as good as half.
    assert!(!enough_judged(195, 205));
    assert!(enough_judged(200, 200));
}

#[test]
fn clean() {
    campaign(Campaign::Clean);
}

#[test]
fn power_losses() {
    campaign(Campaign::Power);
}

#[test]
fn failed_syncs() {
    campaign(Campaign::Syncs);
}

#[test]
fn flipped_bits() {
    campaign(Campaign::Bits);
}

#[test]
fn silent_faults() {
    campaign(Campaign::Silent);
}

#[test]
fn reported_errors() {
    campaign(Campaign::Errors);
}

#[test]
fn process_exits() {
    campaign(Campaign::Exits);
}

#[test]
fn crashes_while_opening() {
    campaign(Campaign::Opening);
}

#[test]
fn blocks_torn_within_themselves() {
    campaign(Campaign::Sectors);
}
