// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

use crate::errors::wal_error::WalError;
use crate::types::log::Log;
use crate::types::report::Report;

/// An outcome of the set.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Event {
    /// The pool was created or opened: the set takes every call.
    Ready,
    /// Creating or opening failed; the set is empty again.
    Failed(WalError),
    /// The set was closed.
    Closed,
    /// The set is poisoned; reported once.
    Poisoned(WalError),
    /// The log was added: it takes appends.
    Added {
        /// The log.
        log: Log,
    },
    /// The log was removed: its handle is stale and its slot free.
    Removed {
        /// The log, as its handle was.
        log: Log,
    },
    /// The log's writes have completed through `op`.
    Landed {
        /// The log.
        log: Log,
        /// The op.
        op: u64,
    },
    /// The log is durable through `op`; rises not yet taken are reported
    /// as one.
    Flushed {
        /// The log.
        log: Log,
        /// The op.
        op: u64,
    },
    /// The log's truncation is durable, and it takes appends again.
    Truncated {
        /// The log.
        log: Log,
    },
    /// The log's trim is durable.
    Trimmed {
        /// The log.
        log: Log,
    },
    /// The log's reset is durable.
    Reset {
        /// The log.
        log: Log,
    },
    /// The log's record is durable.
    RecordSet {
        /// The log.
        log: Log,
    },
    /// A read ended: the entry's bytes, verified, or why not.
    Read {
        /// The log.
        log: Log,
        /// The op.
        op: u64,
        /// The entry's size, header and body.
        result: Result<u32, WalError>,
    },
    /// The set was poisoned under an operation of the log, or under its
    /// appends not yet flushed.
    Dropped {
        /// The log.
        log: Log,
    },
    /// A repair is durable. Of a held log: its prefix is now `prefix`,
    /// and when that is its target and nothing else held it, the log is
    /// open. Of an open log: `prefix` is the op repaired.
    Repaired {
        /// The log.
        log: Log,
        /// The prefix, or the op.
        prefix: u64,
    },
    /// Opening found the log: what it holds, and whether it is held.
    /// Reported for every log before `Ready`.
    Opened {
        /// The log.
        log: Log,
        /// What was found.
        report: Report,
    },
    /// Opening cannot vouch for the slot: neither copy of its table block
    /// verified, or one did and shows no log there, where the other may
    /// have held one added since. The slot is free; a log it held is
    /// gone.
    Unreadable {
        /// The slot.
        slot: u32,
    },
}
