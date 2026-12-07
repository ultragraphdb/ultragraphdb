// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Focused cases of the set's parts.

mod change;
mod chunks;
mod create;
mod events;
mod format;
mod holds;
mod life;
mod log;
mod marks;
mod misread;
mod plan;
mod probe;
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
mod walk;
