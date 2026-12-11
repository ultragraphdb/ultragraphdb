// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

/// Where a log slot's entry lies in the table.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Seat {
    /// The slot's class.
    pub(crate) class: u32,
    /// The table block.
    pub(crate) block: u32,
    /// The entry's first byte in the block.
    pub(crate) at: u32,
    /// The entry's bytes.
    pub(crate) len: u32,
}
