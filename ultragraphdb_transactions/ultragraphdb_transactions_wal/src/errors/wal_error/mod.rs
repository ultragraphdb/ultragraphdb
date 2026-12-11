// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

use longshore_file::FileError;

mod wal_error_display;
mod wal_error_error;

/// How an accepted operation failed: in `Event::Failed`, of a creation or
/// an opening; in `Event::Poisoned`, why the set is poisoned; in
/// `Event::Read`, of a read.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum WalErrorEnum {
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

/// How an accepted operation failed: in `Event::Failed`, of a creation or
/// an opening; in `Event::Poisoned`, why the set is poisoned; in
/// `Event::Read`, of a read.
///
/// The classification is the public field `.0`; branch on it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct WalError(pub WalErrorEnum);

impl WalError {
    /// [`WalErrorEnum::Corrupt`].
    #[must_use]
    pub const fn corrupt(op: u64) -> Self {
        Self(WalErrorEnum::Corrupt { op })
    }

    /// [`WalErrorEnum::NotAPool`].
    #[must_use]
    pub const fn not_a_pool() -> Self {
        Self(WalErrorEnum::NotAPool)
    }

    /// [`WalErrorEnum::Mismatch`].
    #[must_use]
    pub const fn mismatch() -> Self {
        Self(WalErrorEnum::Mismatch)
    }

    /// [`WalErrorEnum::Short`].
    #[must_use]
    pub const fn short() -> Self {
        Self(WalErrorEnum::Short)
    }

    /// [`WalErrorEnum::Gone`].
    #[must_use]
    pub const fn gone() -> Self {
        Self(WalErrorEnum::Gone)
    }

    /// [`WalErrorEnum::File`].
    #[must_use]
    pub const fn file(e: FileError) -> Self {
        Self(WalErrorEnum::File(e))
    }
}
