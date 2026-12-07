// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Ephyra property-based test suite for `longshore_wal`.
//!
//! Exercises codecs, planning, API span validation, custom `Format`s, stateful
//! lifecycles, fault injection, repair durability, and corrupt/resealed pool
//! recovery. Default test counts keep `cargo test` fast; override with
//! `EPHYRA_TESTS` or `EPHYRA_BUDGET_MS` for extended runs.

mod api;
mod codecs;
mod corrupt;
mod faults;
mod lifecycle;
mod rig;
