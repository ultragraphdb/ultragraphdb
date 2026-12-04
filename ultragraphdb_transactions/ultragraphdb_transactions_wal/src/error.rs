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
    /// The log is at its quota of chunks or of entries, the pool has no
    /// free chunk, or op numbers are used up.
    Full,
    /// The append would put more of the log beyond what is flushed than
    /// its window; accepted again after a `Flushed`.
    Window,
    /// A sealed entry whose op, parent, identity or checksums are not the
    /// ones the log expects.
    Chain,
    /// An entry larger than its class takes, in more spans than planned,
    /// a record area larger than a block leaves, or a size the header
    /// does not bear out.
    TooLarge,
    /// An entry that is not whole blocks of block-aligned memory, with its
    /// header in its first span.
    Unaligned,
    /// The handle is of a log that is no longer there.
    Stale,
    /// No room now: an operation slot, a write in flight too many, a
    /// staging block, or an operation of the same log still in flight or
    /// its event not yet taken.
    Busy,
    /// The log is held: its table entry promises more than was found, or
    /// could not be trusted. Repair, truncate, reset or remove it.
    Held,
    /// The set, or the log, is not in a state that takes the call.
    NotOpen,
    /// The set is poisoned: close it and open it again.
    Poisoned,
    /// A path the file set does not take.
    BadPath,
    /// A buffer that cannot be held: freed since it was taken, or held too
    /// many times.
    Extent,
    /// An op, a class or a range the log does not have.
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

/// How an accepted operation failed.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum WalError {
    /// The set is poisoned: a sync failed, a durable write was lost or an
    /// entry's write failed. Nothing more is reported flushed.
    Poisoned,
    /// The entry with this op does not verify, or is missing though it was
    /// durable.
    Corrupt {
        /// The op.
        op: u64,
    },
    /// The file holds no pool: its header is not there.
    NotAPool,
    /// The file holds a pool of another plan or another format.
    Mismatch,
    /// The format's header is larger than a block, or empty.
    Format,
    /// A read ended before the entry did.
    Short,
    /// The entry's log dropped it while its read was in flight: a trim, a
    /// truncation, a reset or a removal.
    Gone,
    /// A file operation failed.
    File(FileError),
}
