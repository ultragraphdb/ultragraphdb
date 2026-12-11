// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

/// A log's record in memory: which copy is written next and with what
/// number, and how far a `set_record` is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub(crate) struct Area {
    /// The highest number of a copy on disk.
    pub(crate) seq: u64,
    /// The copy that holds it.
    pub(crate) copy: u32,
    /// Bytes of the area.
    pub(crate) len: u32,
    /// A write of the record is in flight.
    pub(crate) writing: bool,
    /// The write completed, and no barrier's sync was asked for since.
    pub(crate) landed: bool,
    /// The barrier whose sync covers the write.
    pub(crate) riding: Option<u64>,
    /// Which copies verify: as opening read them, both once the set wrote
    /// them.
    pub(crate) valid: [bool; 2],
    /// The write of copy 1, after copy 0, waits for room.
    pub(crate) second: bool,
}
