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
use longshore_file::check::{must, Kind};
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
        self.close_for_flip();
        let bytes = self.rig.config.pool_bytes();
        let at = self.draw.below(bytes);
        let bit = u8::try_from(self.draw.below(8)).unwrap_or(0);
        self.flip_closed(at, bit);
    }

    fn run(&mut self, steps: u32) {
        for _ in 0..steps {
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
                        return;
                    }
                }
                (Campaign::Errors, 0) => {
                    if !self.erring() {
                        return;
                    }
                }
                (Campaign::Errors, 1) => self.crash(),
                (Campaign::Exits, 0) => self.exit(),
                (Campaign::Opening, 0) => self.crash_opening(),
                (Campaign::Silent, 1) => {
                    if !self.found_out() {
                        return;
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
        }
        self.settle();
        self.settled();
        if self.campaign == Campaign::Silent {
            let _: bool = self.found_out();
        } else {
            self.restart();
        }
    }
}

/// The campaign `campaign` over its seeds, or the one seed `WAL_MODEL`
/// names for it.
pub fn campaign(campaign: Campaign) {
    let name = format!("{campaign:?}");
    let replay = std::env::var("WAL_MODEL").ok();
    if let Some((which, seed)) = replay.as_deref().and_then(|r| r.split_once(':')) {
        if which == name {
            let seed = must(seed.parse::<u64>(), "a seed");
            Run::new(campaign, seed).run(400);
        }
        return;
    }
    let seeds = std::env::var("WAL_MODEL_SEEDS").ok();
    let seeds = seeds.and_then(|n| n.parse::<u64>().ok()).unwrap_or(40);
    for seed in 1..=seeds {
        Run::new(campaign, seed).run(400);
    }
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
