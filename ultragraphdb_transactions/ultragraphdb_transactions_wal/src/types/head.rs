// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

/// What a table block says of itself: where it lies and what it holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Head {
    /// The block's index in the table.
    pub(crate) index: u32,
    /// Its copy, 0 or 1.
    pub(crate) copy: u32,
    /// The class of its entries.
    pub(crate) class: u32,
    /// Its entries.
    pub(crate) count: u32,
}
