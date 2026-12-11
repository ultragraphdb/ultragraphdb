// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

/// What the set is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum SetState {
    /// No pool.
    Empty,
    /// A pool is being created.
    Making,
    /// A pool is being opened.
    Opening,
    /// A pool: every call is taken.
    Ready,
    /// Poisoned: only `close` and reads.
    Poisoned,
    /// Closing.
    Closing,
    /// Creating or opening failed: draining in-flight ops and closing files.
    Failing,
}
