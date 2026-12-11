// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Properties of the set's parts, and of the whole set on the simulated
//! disk (`set`), over generated inputs.

#[cfg(test)]
mod blocks;

#[cfg(test)]
mod edges;

#[cfg(test)]
mod plain;

#[cfg(test)]
mod plan;

#[cfg(test)]
#[path = "../units/rig.rs"]
#[expect(
    dead_code,
    reason = "the units' rig, of which the walk's property uses a part"
)]
mod rig;

#[cfg(test)]
mod set;

#[cfg(test)]
#[expect(
    clippy::panic,
    reason = "a test's helper: what it cannot go on from fails the test (UltraGraphDB's lint set has no test exemption)"
)]
mod walk;

#[cfg(test)]
mod common {
    use hegel::TestCase;
    use hegel::generators as gs;

    /// A number from `low` to `high`.
    pub fn between(tc: &TestCase, low: u32, high: u32) -> u32 {
        tc.draw(gs::integers::<u32>().min_value(low).max_value(high))
    }

    /// Any `u64`, with the edges drawn often.
    pub fn any64(tc: &TestCase) -> u64 {
        let edge = tc.draw(gs::sampled_from(vec![
            None,
            Some(0u64),
            Some(1),
            Some(u64::MAX),
        ]));
        edge.unwrap_or_else(|| tc.draw(gs::integers::<u64>()))
    }

    /// Any `u32`, with the edges drawn often.
    pub fn any32(tc: &TestCase) -> u32 {
        let edge = tc.draw(gs::sampled_from(vec![
            None,
            Some(0u32),
            Some(1),
            Some(u32::MAX),
        ]));
        edge.unwrap_or_else(|| tc.draw(gs::integers::<u32>()))
    }

    /// Flip one bit of `bytes`, somewhere in its first `within` bytes.
    pub fn flip(tc: &TestCase, bytes: &mut [u8], within: usize) -> usize {
        let last = u32::try_from(within.min(bytes.len()) - 1).unwrap_or(0);
        let at = between(tc, 0, last) as usize;
        bytes[at] ^= 1 << between(tc, 0, 7);
        at
    }
}
