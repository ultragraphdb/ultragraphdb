// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What the set reports (contract C12): every accepted operation exactly
//! once.

use crate::WalError;

/// An outcome.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Event {
    /// The pool was created or opened: the set takes every call.
    Ready,
    /// Creating or opening failed; the set is empty again.
    Failed(WalError),
    /// The set was closed.
    Closed,
    /// The set is poisoned; reported once.
    Poisoned(WalError),
}
