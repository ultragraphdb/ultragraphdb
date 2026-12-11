// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

/// What a log slot is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Slot {
    /// No log.
    Free,
    /// A log whose entry no barrier has written yet.
    Adding,
    /// A log.
    Open,
    /// A log held at opening, until its user resolves it.
    Held,
}
