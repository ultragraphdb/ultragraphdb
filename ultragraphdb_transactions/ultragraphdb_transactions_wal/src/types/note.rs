// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

use crate::types::place::Place;

/// An entry of the index: where it lies, how much, and its checksum.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub(crate) struct Note {
    pub(crate) at: Place,
    pub(crate) blocks: u32,
    pub(crate) size: u32,
    pub(crate) sum: u128,
    /// Whether its write has completed.
    pub(crate) landed: bool,
}
