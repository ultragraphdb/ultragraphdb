// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

use crate::types::phase::Phase;

/// The barrier in flight, and the number of the next.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) struct Barrier {
    pub(crate) phase: Phase,
    /// The number of the barrier in flight.
    pub(crate) number: u64,
    /// The number the next barrier takes.
    pub(crate) next: u64,
    /// Its table writes in flight.
    pub(crate) flying: u32,
}

impl Barrier {
    pub(crate) const IDLE: Barrier = Barrier {
        phase: Phase::Idle,
        number: 0,
        next: 1,
        flying: 0,
    };
}
