// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

/// What a block of the pool is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[non_exhaustive]
pub enum Part {
    /// Copy 0 or 1 of the pool's header.
    Header(u32),
    /// A copy of a block of the table: the copy, and the block's index.
    Table(u32, u32),
    /// A copy of a log slot's record: the copy, and the slot.
    Record(u32, u32),
    /// A block of a chunk: the chunk.
    Chunk(u32),
}
