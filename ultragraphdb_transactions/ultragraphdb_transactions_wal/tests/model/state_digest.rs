// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! An explored run digested for the explorer: the simulator with its
//! disk and its buffers, the set, the caller's extents, and the model.

use super::run::{Explored, Run};
use longshore_common::sim::digest::{Digest, Digester};
use ultragraphdb_transactions_wal::Event;

/// Every field is named, so that a new one cannot be left out without a
/// decision.
impl Digest for Run {
    fn digest(&self, d: &mut Digester) {
        let Run {
            rig,
            slots,
            // The seed of a campaign's run; an explored run draws nothing
            // from it.
            draw: _,
            campaign: _,
            poisoned,
            // A name for messages.
            what: _,
            // Fixed when the run is built.
            classes: _,
            layout: _,
            clean,
            flipped,
            // Only a campaign's, of a disk of small sectors: false in an
            // explored run.
            torn: _,
            explored,
            // Only a campaign's: an explored run places no such fault.
            landed: _,
            noted: _,
        } = self;
        // The spy's counts only grow; what decides is how many
        // operations are out. The rig's `synced`, a number of the spy's,
        // decides only `torn`.
        rig.io().inner().digest_except(&[], d);
        d.add(&rig.io().outstanding());
        rig.logs().digest(d);
        d.add(rig.x());
        // The rig's events, as the explored run keeps them for this: a
        // slice digests as the vector it is taken from.
        let events: &[Event] = explored.as_ref().map_or(&[], |e| e.events.as_slice());
        d.add(events);
        d.add(&(slots, poisoned, clean, flipped));
        if let Some(explored) = explored {
            let Explored {
                // Fixed when the run is built.
                how: _,
                ops_left,
                unpolled,
                buffers: _,
                // Empty between two steps.
                one: _,
                // What the last step reached: seen, not kept.
                just: _,
                reading,
                flipped: flip_done,
                damaged,
                trace: _,
                // Digested above, in the rig's place.
                events: _,
            } = explored;
            d.add(&(ops_left, unpolled, reading, flip_done, damaged));
        }
    }
}
