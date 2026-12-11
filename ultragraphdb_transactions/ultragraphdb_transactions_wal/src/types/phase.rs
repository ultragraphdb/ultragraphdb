// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

/// Where a barrier is (contract C6).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Phase {
    /// None in flight.
    Idle,
    /// Its table blocks are being written.
    Tables,
    /// Its sync is in flight.
    Sync,
}
