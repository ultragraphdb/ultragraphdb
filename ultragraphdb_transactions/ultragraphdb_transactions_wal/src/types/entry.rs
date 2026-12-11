// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

use crate::types::end::End;

/// A log's entry, but for its chain.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub(crate) struct Entry {
    /// Whether the slot holds a log; nothing else counts if it does not.
    pub(crate) live: bool,
    /// The log's identity.
    pub(crate) identity: u64,
    /// The number of the barrier that added the log.
    pub(crate) born: u64,
    /// The first op of the log.
    pub(crate) begin_op: u64,
    /// The parent of the log's first entry.
    pub(crate) begin_parent: u128,
    /// The block of the chain's first chunk where the first entry lies.
    pub(crate) begin_off: u32,
    /// `F`: the `flushed` the entry was written with.
    pub(crate) flushed: End,
    /// `t`: the target of the barrier that wrote the entry.
    pub(crate) target: End,
    /// Chunks in the chain.
    pub(crate) links: u32,
    /// The mark: why the log is held, as [`HOLD_SHORT`], [`HOLD_TABLE`]
    /// and [`HOLD_CHUNK`] together, and [`REPAIRING`]; 0 for none.
    pub(crate) hold: u32,
    /// The prefix found when the hold was marked: what a later opening
    /// takes above it was repaired, and is written again.
    pub(crate) hold_prefix: u64,
}
