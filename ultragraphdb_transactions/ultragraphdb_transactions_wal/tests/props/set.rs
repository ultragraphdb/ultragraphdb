// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Properties of a whole set on the simulated disk, each held to a fix it
//! guards: the pool's header read canonically, plans that make pools,
//! formats of the user's own, spans refused before anything is touched,
//! a chain that wraps a ring of any length, failed makings and openings
//! that leave nothing in flight, a repair that stays durable, a disk that
//! faults at random, pools edited behind the set's back, and a log's life
//! drawn as a sequence of steps against a model.
//!
//! Each property runs a few dozen to a few hundred cases by default, so
//! that a plain `cargo test` stays short. `HEGEL_TEST_CASES=<n>` runs `n`
//! cases of each instead, and `HEGEL_SEED=<s>` draws them from seed `s`
//! in place of a random one, or of the one derived from the test's name
//! under `HEGEL_DERANDOMIZE=true`.

mod api;
mod chaos;
mod codecs;
mod corrupt;
mod edits;
mod entries;
mod faults;
mod formats;
mod lifecycle;
mod model;
mod rig;
mod told;

use hegel::generators as gs;
use hegel::{Settings, TestCase};

/// The settings of a property that runs `n` cases, unless
/// `HEGEL_TEST_CASES` says how many.
pub fn cases(n: u64) -> Settings {
    let settings = Settings::new();
    match std::env::var_os("HEGEL_TEST_CASES") {
        Some(set) if !set.is_empty() => settings,
        Some(_) | None => settings.test_cases(n),
    }
}

/// A number from `low` to `high`.
pub fn int(tc: &TestCase, low: u64, high: u64) -> u64 {
    tc.draw(gs::integers::<u64>().min_value(low).max_value(high))
}

/// A number from `low` to `high`.
pub fn int32(tc: &TestCase, low: u32, high: u32) -> u32 {
    tc.draw(gs::integers::<u32>().min_value(low).max_value(high))
}

/// True or false, as often.
pub fn flag(tc: &TestCase) -> bool {
    tc.draw(gs::booleans())
}

/// What a call gave, when either outcome will do.
pub fn ignore<T>(outcome: T) {
    drop(outcome);
}

/// One of `items`.
pub fn pick<T: Clone + Send + Sync + core::fmt::Debug>(tc: &TestCase, items: &[T]) -> T {
    tc.draw(gs::sampled_from(items.to_vec()))
}
