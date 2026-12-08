// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Where creating a pool is.

/// The step creating a pool is at.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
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
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) struct Work {
    pub(crate) make: Make,
    /// Whether the step's operation is in flight.
    pub(crate) sent: bool,
    /// Writes of zeros in flight, the next block to write, and the bytes
    /// of zeros written so far.
    pub(crate) flying: u32,
    pub(crate) cursor: u64,
    pub(crate) zeroed: u64,
}

impl Work {
    pub(crate) const IDLE: Work = Work {
        make: Make::Idle,
        sent: false,
        flying: 0,
        cursor: 0,
        zeroed: 0,
    };
}

/// Where a barrier is (contract C6).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Phase {
    /// None in flight.
    Idle,
    /// Its table blocks are being written.
    Tables,
    /// Its sync is in flight.
    Sync,
}

/// The barrier in flight, and the number of the next.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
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
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub(crate) struct TableBlock {
    /// The copy that holds its newest version.
    pub(crate) newest: u32,
    /// The barrier in flight writes it: staged, and not yet submitted.
    pub(crate) staged: bool,
    /// Its write was submitted by the barrier in flight.
    pub(crate) sent: bool,
    /// Which copies verify: as opening read them, both once the set wrote
    /// them; and the barrier number of the one opening took.
    pub(crate) valid: [bool; 2],
    pub(crate) number: u64,
    /// A copy did not verify at opening: the next barrier writes the
    /// block, over that copy.
    pub(crate) heal: bool,
}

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

/// The step opening a pool is at (contract C7).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Open {
    /// Not opening.
    Idle,
    /// The file is being opened.
    File,
    /// A copy of the header is being read.
    Header(u32),
    /// Both copies of every table block are being read.
    Tables,
    /// Both copies of every record are being read.
    Records,
    /// The logs are being walked.
    Walks,
    /// What was read is being written again.
    Settle,
    /// A copy of the header or of a record that did not verify is being
    /// written from the one that did.
    Heal,
    /// And synced.
    Sync,
    /// The barrier that marks the holds and confirms what is reported.
    Marks,
}

/// Opening's progress.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) struct Opening {
    pub(crate) step: Open,
    /// The policy for a log without peers.
    pub(crate) alone: bool,
    /// The next block copy to read, the next log to walk, or the next
    /// block to write again.
    pub(crate) cursor: u32,
    /// Reads or writes of the step in flight.
    pub(crate) flying: u32,
    /// Whether the step's one operation is in flight.
    pub(crate) sent: bool,
    /// The highest barrier number found, in a table block or a record.
    pub(crate) highest: u64,
    /// Why opening fails, when its barrier did.
    pub(crate) error: Option<crate::WalError>,
    /// Which copies of the header verified.
    pub(crate) header: [bool; 2],
}

impl Opening {
    pub(crate) const IDLE: Opening = Opening {
        step: Open::Idle,
        alone: false,
        cursor: 0,
        flying: 0,
        sent: false,
        highest: 0,
        error: None,
        header: [false; 2],
    };
}

/// How far a log's walk is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Leg {
    /// Entry by entry up to `F`.
    ToFlushed,
    /// From `F` to `t`: taken together, or not at all.
    ToTarget,
    /// Writing an entry that was taken again where it was read.
    Writing,
}

/// A log's walk.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) struct Walk {
    pub(crate) slot: u32,
    pub(crate) leg: Leg,
    /// The op looked for, or written again, and where.
    pub(crate) op: u64,
    pub(crate) at: crate::entry::Place,
    /// The `sum` of the op before it.
    pub(crate) parent: u128,
    /// Blocks read at the place.
    pub(crate) blocks: u32,
    /// Whether the place was read a second time.
    pub(crate) again: bool,
    /// The blocks a second read takes: 0 for as many as an entry may
    /// fill, 1 for the first block alone, then what its header names.
    pub(crate) width: u32,
    /// The leg the walk is on, or goes back to after a write.
    pub(crate) then: Leg,
    /// Whether its read or write is in flight; if not, it waits for room.
    pub(crate) sent: bool,
    /// The op a repair wrote, from which this walk goes on; 0 for a walk
    /// of opening.
    pub(crate) from: u64,
}

/// What a scan buffer is doing for opening.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Job {
    Free,
    /// Reading copy `copy` of table block `index`, or of the header;
    /// `again` if it did not verify the first time.
    Table {
        index: u32,
        copy: u32,
        again: bool,
    },
    /// Reading copy `copy` of the record of the log in `slot`.
    Record {
        slot: u32,
        copy: u32,
        again: bool,
    },
    /// Walking a log.
    Walk(Walk),
    /// A copy read once more that waits for room: of table block `index`
    /// (`table`), or of the record of the log in slot `index`.
    Again {
        table: bool,
        index: u32,
        copy: u32,
    },
}
