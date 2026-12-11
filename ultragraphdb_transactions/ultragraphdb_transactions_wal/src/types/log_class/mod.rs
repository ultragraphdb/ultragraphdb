// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

/// Logs of one size: how many, their largest entry, their window, and how
/// many chunks and entries each may hold.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LogClass {
    pub(crate) logs: u32,
    pub(crate) entry_max: u32,
    pub(crate) window_bytes: u64,
    pub(crate) chunks: u32,
    pub(crate) entries: u32,
}

impl LogClass {
    /// `logs` log slots whose entries are at most `entry_max` bytes, header
    /// and body, and whose appended and not yet flushed entries span at
    /// most `window_bytes` of the log. `entry_max` is at least the header
    /// of the format the set is built with. Defaults: two chunks and
    /// 1,024 entries a log.
    pub const fn new(logs: u32, entry_max: u32, window_bytes: u64) -> LogClass {
        LogClass {
            logs,
            entry_max,
            window_bytes,
            chunks: 2,
            entries: 1024,
        }
    }

    /// The chunks one log of the class may own; at least 2.
    #[must_use]
    pub const fn with_chunks(mut self, chunks: u32) -> LogClass {
        self.chunks = chunks;
        self
    }

    /// The entries one log of the class may hold from its beginning to its
    /// end, which sizes its index.
    #[must_use]
    pub const fn with_entries(mut self, entries: u32) -> LogClass {
        self.entries = entries;
        self
    }

    /// Log slots of the class.
    pub const fn logs(&self) -> u32 {
        self.logs
    }

    /// The largest entry, in bytes.
    pub const fn entry_max(&self) -> u32 {
        self.entry_max
    }

    /// The window, in bytes.
    pub const fn window_bytes(&self) -> u64 {
        self.window_bytes
    }

    /// The chunks one log may own.
    pub const fn chunks(&self) -> u32 {
        self.chunks
    }

    /// The entries one log may hold.
    pub const fn entries(&self) -> u32 {
        self.entries
    }

    pub(crate) const NONE: LogClass = LogClass {
        logs: 0,
        entry_max: 0,
        window_bytes: 0,
        chunks: 0,
        entries: 0,
    };
}
