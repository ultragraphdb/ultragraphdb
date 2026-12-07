// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! How a run's set ends before it is opened again: closed, when every
//! operation it accepted has reported (C12, W7); or by a power loss,
//! which on a disk of small sectors may tear a block of the table that
//! was being written within itself (C8, *A block is replaced whole*).

use super::run::Run;
use super::world::Campaign;
use longshore_common::sim::DiskFaults;
use longshore_file::check::{must, Kind};
use longshore_wal::raw::{part_at, Part};

impl Run {
    /// Whether a write of a block of the table was given to the disk
    /// after the last sync the set was told of: not yet durable, so that
    /// a power loss now may tear it.
    fn table_unsynced(&self) -> bool {
        let io = &self.rig.io;
        let block = u64::from(self.rig.block);
        let to = io.submitted();
        let table = |at: Option<u64>| {
            at.is_some_and(|at| {
                matches!(part_at(&self.rig.config, at / block), Some(Part::Table(..)))
            })
        };
        let last = (to.saturating_sub(4096)..to)
            .rev()
            .filter_map(|n| io.at(n))
            .find(|s| {
                let (kind, _, at) = s.describe();
                kind == Kind::Write && table(at)
            });
        last.is_some_and(|w| self.rig.synced.is_none_or(|n| n < w.number()))
    }

    /// Lose power.
    pub fn power_loss(&mut self) {
        self.torn = self.campaign == Campaign::Sectors && self.table_unsynced();
        self.rig.power_loss();
        self.poisoned = false;
        self.clean = false;
    }

    /// The set was closed: every operation it accepted has reported, but
    /// a record's write a poisoning dropped, which the next opening finds
    /// or not (C12, W7).
    pub fn closed_reported(&self) {
        for (s, slot) in self.slots.iter().enumerate() {
            let recorded = self.poisoned || slot.recording.is_none();
            assert!(
                !slot.changing && !slot.repairing && recorded,
                "{}: slot {s} closed with {:?} in flight, record {:?}, repairing {} (C12, W7)",
                self.what,
                slot.doing,
                slot.recording,
                slot.repairing
            );
        }
    }

    /// Close, and open again.
    pub fn restart(&mut self) {
        must(
            self.rig.logs.close(&mut self.rig.io, &mut self.rig.x),
            "close",
        );
        self.settle();
        self.closed_reported();
        self.poisoned = false;
        self.rig.io.inner_mut().set_disk_faults(DiskFaults::NONE);
        self.reopen_checked(false);
    }
}
