// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

use crate::types::make::Make;

/// The pool-level work in progress.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) struct Work {
    pub(crate) make: Make,
    /// Whether the step's operation is in flight.
    pub(crate) sent: bool,
    /// Writes of zeros in flight, the next block to write, and the bytes
    /// of zeros written so far.
    pub(crate) flying: u32,
    pub(crate) cursor: u64,
    pub(crate) zeroed: u64,
}

impl Work {
    pub(crate) const IDLE: Work = Work {
        make: Make::Idle,
        sent: false,
        flying: 0,
        cursor: 0,
        zeroed: 0,
    };
}
