// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

/// How much of what its plan gave it a set has in use.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Usage {
    logs: u32,
    chunks_free: u32,
    writes: u32,
    reads: u32,
    barriers: u64,
}

impl Usage {
    /// What a set has in use: its logs, its free chunks, the writes and the reads in flight or not yet taken, and the
    /// barriers it completed.
    pub(crate) const fn new(
        logs: u32,
        chunks_free: u32,
        writes: u32,
        reads: u32,
        barriers: u64,
    ) -> Self {
        Self {
            logs,
            chunks_free,
            writes,
            reads,
            barriers,
        }
    }

    /// Barriers completed since the pool was created or opened, those of
    /// the opening itself among them: each is one sync of the pool, or
    /// with durable writes none. 0 for a set with no pool.
    pub const fn barriers(&self) -> u64 {
        self.barriers
    }

    /// Log slots that hold a log: one being added, an open one or a held
    /// one.
    pub const fn logs(&self) -> u32 {
        self.logs
    }

    /// Chunks of the pool a log can take now: no log's, not dropped by
    /// one whose barrier has yet to complete, and not kept from a held
    /// log's chain cut at opening.
    pub const fn chunks_free(&self) -> u32 {
        self.chunks_free
    }

    /// Writes of entries in flight, and, while a pool is created, the
    /// writes of zeros that fill it: both are bounded by `with_writes`.
    pub const fn writes(&self) -> u32 {
        self.writes
    }

    /// Reads of entries in flight, or done and waiting to be reported:
    /// together at most `with_reads`.
    pub const fn reads(&self) -> u32 {
        self.reads
    }
}
