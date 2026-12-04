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
    /// A table block is being written, every entry empty: the copy 0 of
    /// each block, then the copy 1.
    Tables(u32),
    /// A record is being written, empty: both copies of each slot's.
    Records(u32),
    /// The zeros, the table and the records are being synced, before any
    /// header is written.
    BodySync,
    /// Header copy 0 or 1 is being written.
    Heads(u32),
    /// The header is being synced.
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
