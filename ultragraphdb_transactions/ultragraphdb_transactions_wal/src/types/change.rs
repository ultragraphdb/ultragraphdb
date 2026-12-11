// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

/// The change of its table entry a log waits for, one at a time.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Change {
    None,
    Add,
    Trim,
    Truncate {
        after: u64,
    },
    Reset {
        after: u64,
        parent: u128,
    },
    Remove,
    /// What opening writes of a log before it reports it: a mark put or
    /// cleared, its `flushed` confirmed, the lone policy's truncation.
    /// It reports nothing of its own.
    Opening,
    /// The mark `repairing` put on an open log before one of its entries
    /// is written again in place.
    Mark,
    /// A mark cleared after a repair: of an open log's entry, or the last
    /// of a held log, which is open from then.
    Unmark,
}
