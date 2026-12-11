// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

/// A block of the table.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub(crate) struct TableBlock {
    /// The copy that holds its newest version.
    pub(crate) newest: u32,
    /// The barrier in flight writes it: staged, and not yet submitted.
    pub(crate) staged: bool,
    /// Its write was submitted by the barrier in flight.
    pub(crate) sent: bool,
    /// Which copies verify: as opening read them, both once the set wrote
    /// them; and the barrier number of the one opening took.
    pub(crate) valid: [bool; 2],
    pub(crate) number: u64,
    /// A copy did not verify at opening: the next barrier writes the
    /// block, over that copy.
    pub(crate) heal: bool,
}
