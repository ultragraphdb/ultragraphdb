// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

/// How far a repair is (contract C7).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Repair {
    None,
    /// An open log's entry is marked for it; the entry is written when the
    /// mark is durable.
    Marking {
        op: u64,
    },
    /// The mark is durable: the entry's write waits for room.
    Marked {
        op: u64,
    },
    /// The entry's write is in flight.
    Writing {
        op: u64,
    },
    /// A held log's entry was written: the walk goes on from it, when a
    /// scan buffer is free.
    Walk {
        op: u64,
    },
    /// The walk is under way.
    Walking,
    /// Everything written has completed: the next barrier's sync covers
    /// it, and the prefix is then `to`.
    Landed {
        to: u64,
    },
    /// The barrier of this number covers it.
    Riding {
        to: u64,
        barrier: u64,
    },
    /// Covered: the mark is being cleared.
    Unmarking {
        to: u64,
    },
}
