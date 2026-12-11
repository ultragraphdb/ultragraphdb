// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What opening reports of a log (contract C7, C13): its prefix, what its
//! entry in the table shows, why it is held if it is, and from how many
//! copies its table block and its record were read.

use crate::entry::{HOLD_CHUNK, HOLD_SHORT, HOLD_TABLE};

/// What a set does at opening with a log whose tail it cannot judge.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Policy {
    /// Report what was found and hold what the table promises beyond it:
    /// for a log with peers to repair from.
    Report,
    /// For a log without peers: a log held only for an unjudged tail is
    /// truncated at its prefix and opened; any other hold stays, for its
    /// user to truncate knowingly.
    Alone,
}

/// From how many copies a block was read.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Copies {
    /// Both copies verified.
    Two,
    /// One did: what was read may be the older.
    One,
    /// Neither did.
    None,
}

/// What opening found of a log.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct Report {
    pub(crate) first: u64,
    pub(crate) prefix: u64,
    pub(crate) flushed: u64,
    pub(crate) target: u64,
    pub(crate) hold: u32,
    pub(crate) table: Copies,
    pub(crate) record: Copies,
}

impl Report {
    /// The first op the log holds, or will.
    pub const fn first(&self) -> u64 {
        self.first
    }

    /// The last op of the prefix found: every entry through it verifies
    /// and chains from the beginning.
    pub const fn prefix(&self) -> u64 {
        self.prefix
    }

    /// The op the log's entry in the table shows flushed.
    pub const fn flushed(&self) -> u64 {
        self.flushed
    }

    /// The target of the barrier that wrote the log's entry.
    pub const fn target(&self) -> u64 {
        self.target
    }

    /// Whether the log is held: it refuses appends until its user
    /// repairs, truncates, resets or removes it.
    pub const fn held(&self) -> bool {
        self.hold & (HOLD_SHORT | HOLD_TABLE | HOLD_CHUNK) != 0
    }

    /// The ops that were durable and are missing: the disk lost them.
    pub const fn missing(&self) -> Option<(u64, u64)> {
        if self.prefix < self.flushed {
            Some((self.prefix + 1, self.flushed))
        } else {
            None
        }
    }

    /// The ops the set cannot judge: written before the log's entry was,
    /// and either never made durable or lost by the disk since.
    pub const fn unjudged(&self) -> Option<(u64, u64)> {
        let from = if self.prefix > self.flushed {
            self.prefix
        } else {
            self.flushed
        };
        if self.prefix >= self.target || from >= self.target {
            return None;
        }
        Some((from + 1, self.target))
    }

    /// For a held log, the first op the set cannot vouch for: the op after
    /// its prefix. A log without peers is corrupt from there, for its user
    /// to truncate knowingly.
    pub const fn corrupt(&self) -> Option<u64> {
        if self.held() {
            Some(self.prefix + 1)
        } else {
            None
        }
    }

    /// Whether the log names a chunk, or has an identity, that another
    /// log has: the drive lost a block of the table.
    pub const fn conflict(&self) -> bool {
        self.hold & HOLD_CHUNK != 0
    }

    /// From how many copies the log's table block was read. With one, the
    /// log is held: it may have reported more flushed than is shown.
    pub const fn table(&self) -> Copies {
        self.table
    }

    /// Whether the log is held, among its reasons, for its table block:
    /// read from one copy at this opening or an earlier one whose hold
    /// its user has not ended. It stays once the block is written again
    /// and reads from two copies, so [`Report::table`] may say `Two` of
    /// a log this holds. A repair to the target does not end it: a
    /// truncation, a reset or a removal does.
    pub const fn table_held(&self) -> bool {
        self.hold & HOLD_TABLE != 0
    }

    /// From how many copies the log's record was read. With one, the
    /// record may be older than the last its user was told is durable.
    pub const fn record(&self) -> Copies {
        self.record
    }
}
