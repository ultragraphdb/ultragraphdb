// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Who owns each chunk of the pool (contract C4). A chunk a log drops
//! stays the log's, counted in its quota, until the barrier that wrote the
//! log's entry without it has completed: only then can any log take it.

/// What a chunk is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Chunk {
    /// No log's.
    Free,
    /// In the chain of the log in this slot.
    Owned(u32),
    /// Dropped by the log in this slot. The barrier that writes the log's
    /// entry without it is of this number, or 0 while none has started.
    Dropped { slot: u32, barrier: u64 },
    /// Cut from a held log's chain at opening, and no other log's: not
    /// free while the set is open.
    Kept,
}

/// The chunk table.
pub(crate) struct Chunks {
    pub(crate) all: Box<[Chunk]>,
    /// Where the search for a free chunk goes on.
    cursor: usize,
    free: u32,
    /// Chunks dropped and not yet free: nothing to do at a barrier when
    /// there are none.
    dropped: u32,
}

impl Chunks {
    /// A table of `count` chunks, all free.
    pub(crate) fn new(count: u32) -> Chunks {
        Chunks {
            all: vec![Chunk::Free; count as usize].into_boxed_slice(),
            cursor: 0,
            free: count,
            dropped: 0,
        }
    }

    /// Every chunk free again.
    pub(crate) fn clear(&mut self) {
        self.all.fill(Chunk::Free);
        self.cursor = 0;
        self.dropped = 0;
        self.free = u32::try_from(self.all.len()).unwrap_or(u32::MAX);
    }

    /// Chunks that are free.
    pub(crate) fn free(&self) -> u32 {
        self.free
    }

    /// A free chunk, if there is one; it is not taken yet.
    pub(crate) fn find(&self) -> Option<u32> {
        if self.free == 0 {
            return None;
        }
        let n = self.all.len();
        (0..n)
            .map(|i| (self.cursor + i) % n)
            .find(|&i| self.all[i] == Chunk::Free)
            .and_then(|i| u32::try_from(i).ok())
    }

    /// Give the free chunk `chunk` to the log in `slot`.
    pub(crate) fn take(&mut self, chunk: u32, slot: u32) {
        debug_assert!(
            self.all[chunk as usize] == Chunk::Free,
            "a chunk taken twice"
        );
        self.all[chunk as usize] = Chunk::Owned(slot);
        self.free -= 1;
        self.cursor = (chunk as usize + 1) % self.all.len().max(1);
    }

    /// The log in `slot` drops `chunk`.
    pub(crate) fn drop_one(&mut self, chunk: u32, slot: u32) {
        debug_assert!(
            self.all[chunk as usize] == Chunk::Owned(slot),
            "not its chunk"
        );
        // A deliberate bug the explorations must find: a dropped chunk
        // free at once, before the barrier that writes its log's entry
        // without it has completed.
        if cfg!(longshore_mutant = "wal_dropped_chunk_free") {
            self.all[chunk as usize] = Chunk::Free;
            self.free += 1;
            return;
        }
        self.all[chunk as usize] = Chunk::Dropped { slot, barrier: 0 };
        self.dropped += 1;
    }

    /// The chunk `chunk`, which a log had claimed at opening, is no log's.
    pub(crate) fn keep(&mut self, chunk: u32) {
        if self.all[chunk as usize] == Chunk::Free {
            self.free -= 1;
        }
        self.all[chunk as usize] = Chunk::Kept;
    }

    /// Everything of the table, for a model checker's digest.
    #[cfg(feature = "sim")]
    pub(crate) fn digest_parts(&self, d: &mut longshore_common::sim::digest::Digester) {
        let Chunks {
            all,
            cursor,
            free,
            dropped,
        } = self;
        d.add(&(all, cursor, free, dropped));
    }

    /// Barrier `barrier` starts: it writes the entries without every chunk
    /// dropped so far.
    pub(crate) fn ride(&mut self, barrier: u64) {
        if self.dropped == 0 {
            return;
        }
        for chunk in &mut *self.all {
            if let Chunk::Dropped { slot, barrier: 0 } = *chunk {
                *chunk = Chunk::Dropped { slot, barrier };
            }
        }
    }

    /// Barrier `barrier` completed: the chunks it wrote out of their logs'
    /// entries are free. `freed` is told the slot of each.
    pub(crate) fn settle(&mut self, barrier: u64, mut freed: impl FnMut(u32)) {
        if self.dropped == 0 {
            return;
        }
        for chunk in &mut *self.all {
            if let Chunk::Dropped { slot, barrier: b } = *chunk {
                if b == barrier {
                    *chunk = Chunk::Free;
                    self.free += 1;
                    self.dropped -= 1;
                    freed(slot);
                }
            }
        }
    }
}
