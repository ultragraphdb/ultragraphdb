// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

use crate::types::place::Place;

/// Where an entry goes.
#[derive(Clone, Copy)]
pub(crate) struct Placing {
    pub(crate) at: Place,
    pub(crate) blocks: u32,
    /// The chunk it opens, or [`NONE`].
    pub(crate) opens: u32,
    /// Its first block in the pool.
    pub(crate) block: u64,
}
