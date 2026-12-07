// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Focused cases of the set's parts.

mod area;
mod change;
mod chunks;
mod copies;
mod create;
mod events;
mod flight;
mod format;
mod formats;
mod golden;
mod holds;
mod life;
mod log;
mod marks;
mod misread;
mod numbers;
mod order;
mod plan;
mod probe;
mod records;
mod refuse;
mod reopen;
mod repair;
#[expect(
    clippy::let_underscore_untyped,
    clippy::let_underscore_must_use,
    clippy::shadow_unrelated,
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "a review's reproductions of what it found, kept as the reviewer wrote them"
)]
mod review;
mod rig;
mod room;
mod surface;
mod usage;
mod walk;
