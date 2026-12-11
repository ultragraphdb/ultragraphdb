// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

/// One chunk of a chain: its number in the pool, and the blocks used of it
/// when the log moved on (0 for the chain's last).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub(crate) struct Link {
    pub(crate) chunk: u32,
    pub(crate) used: u32,
}
