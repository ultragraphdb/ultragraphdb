// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

/// How far a change is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Stage {
    /// No change.
    Idle,
    /// The log's writes in flight are waited for.
    Waiting,
    /// In effect in memory; the next barrier writes it.
    Staged,
    /// Written by the barrier of this number, and in effect when it
    /// completes.
    Riding(u64),
}
