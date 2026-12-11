// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Why a call was refused, and how an accepted operation failed (contract
//! C11, C12). Both are flat and the same on every backend.

use longshore_file::FileError;

/// Why a call was refused. Nothing was submitted and no hold is kept.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Refused {
    /// An append: the log is at its quota of chunks or of entries, the
    /// pool has no free chunk, or op numbers are used up. `add`: the
    /// class has no free slot, or the events of the log its free slot
    /// held are not yet taken.
    Full,
    /// The append would put more of the log beyond what is flushed than
    /// its window; accepted again after a `Flushed`.
    Window,
    /// A sealed entry, appended or given to `repair`, whose op, parent,
    /// identity or checksums are not the ones the log expects, or which
    /// cannot be the entry the log lost or holds.
    Chain,
    /// An entry larger than its class takes, or whose header gives a size
    /// below the header's own; an entry in more spans than planned (or,
    /// for the repair of an open log, in more than eight); a record area
    /// larger than a block leaves; or a read into less memory than the
    /// entry's blocks fill.
    TooLarge,
    /// An entry that is not whole blocks of block-aligned memory, with its
    /// header in its first span and as many blocks as its size fills; or
    /// no span at all.
    Unaligned,
    /// The handle is of a log that is no longer there: removed, or of a
    /// set closed, lost or opened again since.
    Stale,
    /// No room now, or not yet: an operation slot of the backend, a write
    /// or a read in flight too many (a read's event not yet taken counts);
    /// an operation of the same log still in flight, or its event not yet
    /// taken; a log still being added; a read of an entry whose write has
    /// not completed; or `create` or `open` while an event of the set
    /// itself (`Failed`, `Closed`) waits to be taken.
    Busy,
    /// The log is held: its table entry promises more than was found, or
    /// could not be trusted. Repair, truncate, reset or remove it.
    Held,
    /// The set is not in a state that takes the call: it has no pool, or
    /// is creating, opening or closing one; `create` and `open` when it
    /// has one.
    NotOpen,
    /// The set is poisoned: close it and open it again.
    Poisoned,
    /// A path that is empty, that holds a NUL byte, or that is longer
    /// than the file set keeps.
    BadPath,
    /// A buffer that cannot be held: an extent freed since it was taken,
    /// or held too many times; or a page of the receive area given to
    /// the repair of an open log, which holds its spans across a barrier.
    Extent,
    /// A number the call does not take: an op the log does not hold, or
    /// beyond a held log's prefix, or outside what a truncation, a trim
    /// or a reset may name; a class there is not; an identity a log of
    /// the set already has; a parent wider than the format's checksum.
    Range,
}

impl Refused {
    /// The refusal for a call the file set refused.
    pub(crate) const fn of(e: FileError) -> Refused {
        match e {
            FileError::Unaligned => Refused::Unaligned,
            FileError::TooLarge => Refused::TooLarge,
            FileError::BadPath => Refused::BadPath,
            FileError::StaleExtent | FileError::TooManyHolds => Refused::Extent,
            FileError::Poisoned => Refused::Poisoned,
            FileError::Stale | FileError::Closing | FileError::NotOpen => Refused::NotOpen,
            FileError::Full
            | FileError::Cancelled
            | FileError::NoProgress
            | FileError::Partial { .. }
            | FileError::NotFound
            | FileError::Exists
            | FileError::Denied
            | FileError::NoSpace
            | FileError::Unsupported
            | FileError::SyncFailed { .. }
            | FileError::Io { .. }
            | FileError::Invalid { .. }
            | FileError::Os { .. } => Refused::Busy,
        }
    }
}

/// How an accepted operation failed: in `Event::Failed`, of a creation or
/// an opening; in `Event::Poisoned`, why the set is poisoned; in
/// `Event::Read`, of a read.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum WalError {
    /// Of a read: the entry with this op does not verify against the
    /// checksum its log's index holds.
    Corrupt {
        /// The op.
        op: u64,
    },
    /// Of an opening: the file holds no pool, neither copy of its header
    /// is there.
    NotAPool,
    /// Of an opening: the file holds a pool of another plan or another
    /// format.
    Mismatch,
    /// Of a read: it ended before the entry did. Of a poisoning: a write
    /// of an entry, a record, a repair or a table block was done short,
    /// or the write of an entry a repair's walk was writing again did not
    /// complete whole. Of an opening: the write of an entry it was
    /// writing again did not complete whole.
    Short,
    /// Of a read: the entry's log dropped it while the read was in
    /// flight, by a trim, a truncation, a reset or a removal.
    Gone,
    /// A file operation failed: a step of a creation or an opening, a
    /// read, or the write or the sync that poisoned the set.
    File(FileError),
}
