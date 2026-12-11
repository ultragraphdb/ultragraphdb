// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

use crate::types::leg::Leg;

/// A log's walk.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) struct Walk {
    pub(crate) slot: u32,
    pub(crate) leg: Leg,
    /// The op looked for, or written again, and where.
    pub(crate) op: u64,
    pub(crate) at: crate::types::place::Place,
    /// The `sum` of the op before it.
    pub(crate) parent: u128,
    /// Blocks read at the place.
    pub(crate) blocks: u32,
    /// Whether the place was read a second time.
    pub(crate) again: bool,
    /// The blocks a second read takes: 0 for as many as an entry may
    /// fill, 1 for the first block alone, then what its header names.
    pub(crate) width: u32,
    /// The leg the walk is on, or goes back to after a write.
    pub(crate) then: Leg,
    /// Whether its read or write is in flight; if not, it waits for room.
    pub(crate) sent: bool,
    /// The op a repair wrote, from which this walk goes on; 0 for a walk
    /// of opening.
    pub(crate) from: u64,
}
