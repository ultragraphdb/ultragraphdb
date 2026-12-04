// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The model test: seeded operations on two logs of one pool, on the
//! simulated disk, against a model of what each log may hold. After every
//! reopening each log must be one of the histories the model allows, hold
//! every op it reported flushed, and return every entry as it was
//! appended (invariants W1 to W4, W7, W10). A failure replays with
//! `WAL_MODEL=campaign:seed`; `WAL_MODEL_SEEDS=n` runs more seeds.

#[cfg(test)]
#[path = "../units/rig.rs"]
#[expect(dead_code, reason = "the units' rig, of which the model uses a part")]
mod rig;

#[cfg(test)]
mod model;

#[cfg(test)]
mod run;
