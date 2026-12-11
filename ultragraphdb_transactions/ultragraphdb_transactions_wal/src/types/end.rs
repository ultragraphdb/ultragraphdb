// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

use crate::types::place::Place;

/// An end of a log: an op, the `sum` of its entry, and the place where
/// that entry ends.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub(crate) struct End {
    pub(crate) op: u64,
    pub(crate) sum: u128,
    pub(crate) at: Place,
}
