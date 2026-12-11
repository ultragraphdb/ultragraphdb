// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

/// A read in flight.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) struct Reading {
    pub(crate) log: crate::Log,
    pub(crate) op: u64,
    /// Where the entry is read into.
    pub(crate) extent: longshore_common::io::extents::Extent,
    pub(crate) at: u32,
    /// What the index held of the entry when the read was asked for.
    pub(crate) size: u32,
    pub(crate) sum: u128,
}
