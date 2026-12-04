// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The handle of a log: its slot and the generation the slot had when the
//! log was added or opened, so a handle kept past a power loss or a close
//! is refused and never reaches the log found in the slot next.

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
