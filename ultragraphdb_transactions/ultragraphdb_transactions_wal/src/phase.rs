// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Where creating a pool is.

/// The step creating a pool is at.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Make {
    /// Not creating.
    Idle,
    /// The file is being opened.
    Open,
    /// The file is being reserved.
    Reserve,
    /// The file is being written through with zeros.
    Zero,
    /// The zeros are being synced, before any header is written.
    FillSync,
    /// Header copy 0 or 1, or the first flush table (2), is being written.
    Heads(u32),
    /// The header and the table are being synced.
    Sync,
    /// The directory is being opened.
    DirOpen,
    /// The directory is being synced.
    DirSync,
    /// The directory is being closed.
    DirClose,
}

/// The pool-level work in progress.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Work {
    pub(crate) make: Make,
    /// Whether the step's operation is in flight.
    pub(crate) sent: bool,
    /// Writes of zeros in flight, and the next block to write.
    pub(crate) flying: u32,
    pub(crate) cursor: u64,
}

impl Work {
    pub(crate) const IDLE: Work = Work {
        make: Make::Idle,
        sent: false,
        flying: 0,
        cursor: 0,
    };
}
