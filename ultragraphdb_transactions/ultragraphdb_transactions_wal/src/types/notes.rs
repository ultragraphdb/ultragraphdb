// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

use crate::types::change::Change;

/// What a log has to report, one of each kind (contract C12).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub(crate) struct Notes {
    pub(crate) landed: Option<u64>,
    pub(crate) flushed: Option<u64>,
    /// The highest ops already delivered by `Landed` / `Flushed`, clamped on
    /// truncation so `cap_notes` never emits duplicates or backwards events.
    pub(crate) reported_landed: u64,
    pub(crate) reported_flushed: u64,
    pub(crate) record_set: bool,
    pub(crate) done: Option<Change>,
    /// A repair is durable: the log's prefix, or the op repaired.
    pub(crate) repaired: Option<u64>,
    pub(crate) dropped: bool,
    /// Opening found neither copy of the slot's table block.
    pub(crate) unreadable: bool,
    /// Whether the slot is in the queue of logs with something to report.
    pub(crate) queued: bool,
}
