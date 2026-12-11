// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

/// What a record copy says of itself, but for the user's area.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Record {
    /// The copy's sequence number; the higher of two copies that verify is
    /// the record.
    pub(crate) seq: u64,
    /// The log's slot.
    pub(crate) slot: u32,
    /// The copy, 0 or 1.
    pub(crate) copy: u32,
    /// The `born` of the log it belongs to: a record of another `born` is
    /// an earlier log's.
    pub(crate) born: u64,
    /// Bytes of the user's area.
    pub(crate) area_len: u32,
}
