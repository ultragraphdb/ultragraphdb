// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Why a call was refused, and how an accepted operation failed (contract
//! C11, C12). Both are flat and the same on every backend.

use longshore_file::FileError;

mod refused_error_display;
mod refused_error_error;

/// Why a call was refused. Nothing was submitted and no hold is kept.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum RefusedErrorEnum {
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

/// Why a call was refused. Nothing was submitted and no hold is kept.
///
/// The classification is the public field `.0`; branch on it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct RefusedError(pub RefusedErrorEnum);

impl RefusedError {
    /// [`RefusedErrorEnum::Full`].
    #[must_use]
    pub const fn full() -> Self {
        Self(RefusedErrorEnum::Full)
    }

    /// [`RefusedErrorEnum::Window`].
    #[must_use]
    pub const fn window() -> Self {
        Self(RefusedErrorEnum::Window)
    }

    /// [`RefusedErrorEnum::Chain`].
    #[must_use]
    pub const fn chain() -> Self {
        Self(RefusedErrorEnum::Chain)
    }

    /// [`RefusedErrorEnum::TooLarge`].
    #[must_use]
    pub const fn too_large() -> Self {
        Self(RefusedErrorEnum::TooLarge)
    }

    /// [`RefusedErrorEnum::Unaligned`].
    #[must_use]
    pub const fn unaligned() -> Self {
        Self(RefusedErrorEnum::Unaligned)
    }

    /// [`RefusedErrorEnum::Stale`].
    #[must_use]
    pub const fn stale() -> Self {
        Self(RefusedErrorEnum::Stale)
    }

    /// [`RefusedErrorEnum::Busy`].
    #[must_use]
    pub const fn busy() -> Self {
        Self(RefusedErrorEnum::Busy)
    }

    /// [`RefusedErrorEnum::Held`].
    #[must_use]
    pub const fn held() -> Self {
        Self(RefusedErrorEnum::Held)
    }

    /// [`RefusedErrorEnum::NotOpen`].
    #[must_use]
    pub const fn not_open() -> Self {
        Self(RefusedErrorEnum::NotOpen)
    }

    /// [`RefusedErrorEnum::Poisoned`].
    #[must_use]
    pub const fn poisoned() -> Self {
        Self(RefusedErrorEnum::Poisoned)
    }

    /// [`RefusedErrorEnum::BadPath`].
    #[must_use]
    pub const fn bad_path() -> Self {
        Self(RefusedErrorEnum::BadPath)
    }

    /// [`RefusedErrorEnum::Extent`].
    #[must_use]
    pub const fn extent() -> Self {
        Self(RefusedErrorEnum::Extent)
    }

    /// [`RefusedErrorEnum::Range`].
    #[must_use]
    pub const fn range() -> Self {
        Self(RefusedErrorEnum::Range)
    }
}

impl RefusedError {
    /// The refusal for a call the file set refused.
    pub(crate) const fn of(e: FileError) -> Self {
        match e {
            FileError::Unaligned => Self::unaligned(),
            FileError::TooLarge => Self::too_large(),
            FileError::BadPath => Self::bad_path(),
            FileError::StaleExtent | FileError::TooManyHolds => Self::extent(),
            FileError::Poisoned => Self::poisoned(),
            FileError::Stale | FileError::Closing | FileError::NotOpen => Self::not_open(),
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
            | FileError::Os { .. } => Self::busy(),
        }
    }
}
