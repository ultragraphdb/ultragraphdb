// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

use crate::types::end::End;

/// What a barrier in flight took of a log.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) struct Ride {
    /// The barrier's number.
    pub(crate) barrier: u64,
    /// The target the log's entry was written with.
    pub(crate) target: End,
    /// The log's count of changes then: a truncation, a reset or a
    /// removal since changed the log under the barrier.
    pub(crate) changes: u32,
    /// The `flushed` the entry was written with.
    pub(crate) shown: u64,
}
