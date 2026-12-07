// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The handle of a log: its slot and the generation the slot had when the
//! log was added or opened, so a handle kept past a power loss or a close
//! is refused and never reaches the log found in the slot next.
//!
//! A slot's generation is 32 bits and goes up by one when the slot's log
//! is removed and whenever the set forgets its pool: at `Closed`, at
//! `lost`, and when a creation or an opening fails. After 2^32 of those
//! it comes round, and a handle kept from that long ago would be taken
//! for the log then in the slot. That is not reached in use: a removal
//! costs a barrier, a close the pool's close and an opening before the
//! next, a failed creation or opening a file operation, so 2^32 of them
//! at a thousand a second take fifty days of nothing else; `lost` answers
//! a power loss or a restart, which no process and so no handle outlives;
//! and the handle would have to be kept, unused, through them all.

/// A log of a set.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct Log {
    pub(crate) slot: u32,
    pub(crate) generation: u32,
}

impl Log {
    /// The log's slot in the set.
    pub const fn slot(self) -> u32 {
        self.slot
    }

    /// The slot's generation when the handle was made.
    pub const fn generation(self) -> u32 {
        self.generation
    }
}
