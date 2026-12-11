// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

/// What a chunk is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Chunk {
    /// No log's.
    Free,
    /// In the chain of the log in this slot.
    Owned(u32),
    /// Dropped by the log in this slot. The barrier that writes the log's
    /// entry without it is of this number, or 0 while none has started.
    Dropped { slot: u32, barrier: u64 },
    /// Cut from a held log's chain at opening, and no other log's: not
    /// free while the set is open.
    Kept,
}
