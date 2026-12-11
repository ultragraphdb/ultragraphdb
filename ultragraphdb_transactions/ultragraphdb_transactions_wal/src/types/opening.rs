// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

use crate::types::open::Open;

/// Opening's progress.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) struct Opening {
    pub(crate) step: Open,
    /// The policy for a log without peers.
    pub(crate) alone: bool,
    /// The next block copy to read, the next log to walk, or the next
    /// block to write again.
    pub(crate) cursor: u32,
    /// Reads or writes of the step in flight.
    pub(crate) flying: u32,
    /// Whether the step's one operation is in flight.
    pub(crate) sent: bool,
    /// The highest barrier number found, in a table block or a record.
    pub(crate) highest: u64,
    /// Why opening fails, when its barrier did.
    pub(crate) error: Option<crate::WalError>,
    /// Which copies of the header verified.
    pub(crate) header: [bool; 2],
}

impl Opening {
    pub(crate) const IDLE: Opening = Opening {
        step: Open::Idle,
        alone: false,
        cursor: 0,
        flying: 0,
        sent: false,
        highest: 0,
        error: None,
        header: [false; 2],
    };
}
