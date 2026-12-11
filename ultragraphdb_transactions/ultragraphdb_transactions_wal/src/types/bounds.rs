// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

/// What an entry's numbers must stay within.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Bounds {
    /// The class's chunk quota.
    pub(crate) quota: u32,
    /// Chunks of the pool.
    pub(crate) chunks: u32,
    /// Blocks of a chunk.
    pub(crate) chunk_blocks: u32,
    /// Entries the class's index holds (`u64::MAX` when unchecked by `raw`).
    pub(crate) entries: u64,
}
