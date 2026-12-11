// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Focused cases of the set's parts.

mod area;
mod change;
mod chunks;
mod copies;
#[expect(
    clippy::panic,
    clippy::expect_used,
    reason = "a test's helper: what it cannot go on from fails the test (UltraGraphDB's lint set has no test exemption)"
)]
mod create;
mod earned;
mod empty;
mod events;
mod flight;
mod format;
mod formats;
mod golden;
mod holds;
mod limits;
mod log;
mod marks;
mod misread;
mod mutants;
mod numbers;
mod order;
#[expect(
    clippy::expect_used,
    reason = "a test's helper: what it cannot go on from fails the test (UltraGraphDB's lint set has no test exemption)"
)]
mod plan;
mod poisoned;
mod pr83_report;
mod probe;
mod ranges;
mod records;
mod refuse;
mod reopen;
mod repair;
#[expect(
    clippy::let_underscore_untyped,
    clippy::let_underscore_must_use,
    clippy::shadow_unrelated,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a review's reproductions of what it found, kept as the reviewer wrote them"
)]
mod review;
mod rig;
mod room;
mod sealed;
mod surface;
mod usage;
mod walk;
