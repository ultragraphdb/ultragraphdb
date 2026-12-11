// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The model test: operations on the logs of one pool, on the simulated
//! disk, against a model of what each log may hold. After every step each
//! log must be one of the histories the model has of it, and after every
//! reopening it must be one a crash may leave, hold every op it reported
//! flushed, and return every entry as it was appended (invariants W1 to
//! W4, W7, W8, W10 to W12).
//!
//! The campaigns draw their operations from a seed, on two logs: a
//! failure replays with `WAL_MODEL=campaign:seed` and the ignored test
//! `campaigns::replay_one_seed`; `WAL_MODEL_SEEDS=n` runs more seeds. The explorations (`explored`) ask every decision of a
//! short run on three logs of the explorer
//! (`longshore_explore`), which answers it in every way its
//! bounds allow; they run in release, with `--cfg longshore_explore`, by
//! `scripts/explore.sh`.

/// The explorer walks the tree of an exploration's runs on one world,
/// kept in an arena this allocator gives it.
#[cfg(all(test, unix))]
#[global_allocator]
static ALLOC: explore::arena::Arena<std::alloc::System> =
    explore::arena::Arena::new(std::alloc::System);

#[cfg(test)]
#[path = "../units/rig.rs"]
#[expect(dead_code, reason = "the units' rig, of which the model uses a part")]
mod rig;

#[cfg(test)]
use longshore_explore as explore;

#[cfg(test)]
mod acts;
#[cfg(test)]
mod bits;
#[cfg(test)]
mod campaigns;
#[cfg(test)]
mod checks;
#[cfg(test)]
#[expect(
    clippy::unwrap_used,
    reason = "a test's helper: what it cannot go on from fails the test (UltraGraphDB's lint set has no test exemption)"
)]
mod cover;
#[cfg(test)]
mod creating;
#[cfg(test)]
mod drive;
#[cfg(test)]
mod explored;
#[cfg(test)]
mod faults;
#[cfg(test)]
mod invariants;
#[cfg(test)]
mod losses;
#[cfg(test)]
mod model;
#[cfg(test)]
mod ops;
#[cfg(test)]
mod repairs;
#[cfg(test)]
mod run;
#[cfg(test)]
mod state_digest;
#[cfg(test)]
mod world;
