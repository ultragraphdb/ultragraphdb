// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

/// What a record of the file set is doing for the set of logs.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Tag {
    /// Nothing of the set's.
    None,
    /// A step of creating or closing the pool.
    Pool,
    /// The write of the entry with this op of the log in this slot.
    Entry { slot: u32, op: u64 },
    /// The write of this block of the table, by a barrier.
    Table { index: u32 },
    /// A barrier's sync.
    Sync,
    /// The write of the record of the log in this slot.
    Record { slot: u32 },
    /// The read in this slot of the reads' table.
    Read { n: u32 },
    /// A read or a write of opening, in this scan buffer.
    Open { n: u32 },
    /// Opening's writing again of a table block or a record, or its sync.
    Settle,
    /// The write of a repair of the log in this slot.
    Repair { slot: u32 },
}
