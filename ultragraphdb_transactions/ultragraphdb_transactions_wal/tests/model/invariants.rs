// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What holds after every step, by what the set says of itself: each log
//! is one of the histories the model has of it, its `flushed` is what it
//! reported and never beyond its end, and its record is the one last
//! reported durable (W1, W2, W7).

use super::model::Doing;
use super::run::Run;
use longshore_file::check::fail;

impl Run {
    /// Hold the set to the model, between two steps.
    pub fn check_step(&self) {
        if self.poisoned {
            return;
        }
        for (s, slot) in self.slots.iter().enumerate() {
            let Some(log) = slot.handle else {
                continue;
            };
            let logs = self.rig.logs();
            let (Ok(first), Ok(last), Ok(flushed)) =
                (logs.beginning(log), logs.last(log), logs.flushed(log))
            else {
                fail(format_args!("{}: slot {s}'s handle is stale", self.what));
            };
            // A held log shows what its table entry holds, and a log
            // being removed nothing its user may still ask for.
            if slot.held.is_some() || slot.doing == Doing::Remove {
                continue;
            }
            let fits = (0..slot.versions.len()).any(|i| {
                let v = &slot.versions[i];
                v.exists && v.first == first && v.last() == last && slot.flushed_of(i) == flushed
            });
            assert!(
                fits && flushed <= last,
                "{}: slot {s} begins at {first}, ends at {last} and is flushed through {flushed}: \
                 none of {:?}, cut {:?} (W2)",
                self.what,
                slot.versions,
                slot.cut
            );
            let record = self.record_of(log);
            assert!(
                record == slot.now().record,
                "{}: slot {s}'s record is {record}, and {} was reported durable",
                self.what,
                slot.now().record
            );
        }
    }

    /// With nothing in flight and no failure, every operation has
    /// reported (W7), and every entry appended to a log that is not held
    /// is flushed.
    pub fn settled(&self) {
        // A read reports whether the set is poisoned or not.
        let reading = self.explored.as_ref().and_then(|e| e.reading);
        assert!(
            reading.is_none(),
            "{}: a read not reported: {reading:?}",
            self.what
        );
        if self.poisoned {
            return;
        }
        for (s, slot) in self.slots.iter().enumerate() {
            assert!(
                !slot.changing && slot.recording.is_none() && !slot.repairing,
                "{}: slot {s} still {:?}, record {:?}, repairing {}",
                self.what,
                slot.doing,
                slot.recording,
                slot.repairing
            );
            let now = slot.now();
            if now.exists && slot.held.is_none() {
                assert_eq!(now.flushed, now.last(), "{}: slot {s} {now:?}", self.what);
            }
        }
    }
}
