// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

/// From how many copies a block was read.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Copies {
    /// Both copies verified.
    Two,
    /// One did: what was read may be the older.
    One,
    /// Neither did.
    None,
}
