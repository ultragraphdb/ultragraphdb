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

/// Where a barrier is (contract C6).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Phase {
    /// None in flight.
    Idle,
    /// Its table blocks are being written.
    Tables,
    /// Its sync is in flight.
    Sync,
}

/// The barrier in flight, and the number of the next.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Barrier {
    pub(crate) phase: Phase,
    /// The number of the barrier in flight.
    pub(crate) number: u64,
    /// The number the next barrier takes.
    pub(crate) next: u64,
    /// Its table writes in flight.
    pub(crate) flying: u32,
}

impl Barrier {
    pub(crate) const IDLE: Barrier = Barrier {
        phase: Phase::Idle,
        number: 0,
        next: 1,
        flying: 0,
    };
}

/// A block of the table.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) struct TableBlock {
    /// The copy that holds its newest version.
    pub(crate) newest: u32,
    /// The barrier in flight writes it: staged, and not yet submitted.
    pub(crate) staged: bool,
    /// Its write was submitted by the barrier in flight.
    pub(crate) sent: bool,
}

/// A read in flight.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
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
