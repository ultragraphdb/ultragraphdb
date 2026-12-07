// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! How large a set of logs is: what [`crate::WalConfig::plan`] plans from
//! (contract C2).

/// The most classes of logs a set has.
pub const CLASSES_MOST: usize = 4;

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

/// The sizes a set of logs is planned with.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct WalSizes {
    pub(crate) chunk_bytes: u64,
    pub(crate) chunks: u32,
    pub(crate) classes: [LogClass; CLASSES_MOST],
    pub(crate) class_count: u32,
    pub(crate) writes: u32,
    pub(crate) reads: u32,
    pub(crate) spans: u32,
    pub(crate) durable_writes: bool,
    pub(crate) token_base: u64,
}

impl WalSizes {
    /// A pool of `chunks` chunks of `chunk_bytes` each, with no class yet.
    /// Defaults: 64 entry writes and 4 reads in flight, entries of up to 4
    /// spans, group syncs, tokens from 0.
    pub const fn new(chunk_bytes: u64, chunks: u32) -> WalSizes {
        WalSizes {
            chunk_bytes,
            chunks,
            classes: [LogClass::NONE; CLASSES_MOST],
            class_count: 0,
            writes: 64,
            reads: 4,
            spans: 4,
            durable_writes: false,
            token_base: 0,
        }
    }

    /// One more class of logs; a fifth is counted and refused by the plan.
    #[must_use]
    pub const fn with_class(mut self, class: LogClass) -> WalSizes {
        if (self.class_count as usize) < CLASSES_MOST {
            self.classes[self.class_count as usize] = class;
        }
        self.class_count = self.class_count.saturating_add(1);
        self
    }

    /// Writes of entries in flight at once, over every log.
    #[must_use]
    pub const fn with_writes(mut self, writes: u32) -> WalSizes {
        self.writes = writes;
        self
    }

    /// Reads of entries in flight at once, and logs walked at once on
    /// opening; the set keeps a block-aligned buffer for each.
    #[must_use]
    pub const fn with_reads(mut self, reads: u32) -> WalSizes {
        self.reads = reads;
        self
    }

    /// Spans one entry may lie in: at most 1,023, and no more than the
    /// backend's small buffers hold a list of, at 12 bytes a span and one
    /// span more.
    #[must_use]
    pub const fn with_spans(mut self, spans: u32) -> WalSizes {
        self.spans = spans;
        self
    }

    /// Durable writes (`O_DSYNC`) in place of group syncs. Refused on
    /// macOS, where they do not flush the drive's cache, unless the crate's
    /// `sim` feature is on.
    #[must_use]
    pub const fn with_durable_writes(mut self, on: bool) -> WalSizes {
        self.durable_writes = on;
        self
    }

    /// The first backend token the set uses; it takes
    /// [`crate::WalConfig::tokens`] from there. The plan adds no tokens to
    /// `Limits`: the ranges of the sets on one backend, and of whatever
    /// else shares it, are their user's to keep apart.
    #[must_use]
    pub const fn with_token_base(mut self, base: u64) -> WalSizes {
        self.token_base = base;
        self
    }

    /// The classes given, in order.
    pub fn classes(&self) -> &[LogClass] {
        let n = (self.class_count as usize).min(CLASSES_MOST);
        &self.classes[..n]
    }

    /// Log slots of every class together.
    pub fn logs(&self) -> u64 {
        self.classes().iter().map(|c| u64::from(c.logs)).sum()
    }
}
