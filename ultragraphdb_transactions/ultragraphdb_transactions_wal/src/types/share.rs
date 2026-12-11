// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

/// One class's share of the table.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Share {
    /// The class's first log slot.
    pub(crate) first_slot: u32,
    /// Its log slots.
    pub(crate) logs: u32,
    /// Its chunk quota.
    pub(crate) quota: u32,
    /// Bytes of one of its entries.
    pub(crate) entry: u32,
    /// Entries in one table block.
    pub(crate) per_block: u32,
    /// Its first table block.
    pub(crate) first_block: u32,
    /// Its table blocks.
    pub(crate) blocks: u32,
}

impl Share {
    pub(crate) const NONE: Share = Share {
        first_slot: 0,
        logs: 0,
        quota: 0,
        entry: 0,
        per_block: 0,
        first_block: 0,
        blocks: 0,
    };
}
