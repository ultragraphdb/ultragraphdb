// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

/// A place in a log: a position in its chain and a block in that chunk.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default, Hash)]
pub(crate) struct Place {
    /// The position in the chain.
    pub(crate) pos: u32,
    /// The block in the chunk.
    pub(crate) off: u32,
}
