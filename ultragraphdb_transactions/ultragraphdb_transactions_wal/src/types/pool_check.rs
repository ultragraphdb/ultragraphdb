// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

/// What reading the pool's header found.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PoolCheck {
    /// The header is this plan's and this format's.
    Ours,
    /// Not a header: the magic or the checksum is wrong.
    NotAPool,
    /// A header of another plan or another format.
    Mismatch,
}
