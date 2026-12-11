// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A log's handle, its chain of chunks and the index of its entries, and
//! its entry in the table as it now stands.

use crate::types::change::Change;
use crate::types::end::End;
use crate::types::entry::Entry;
use crate::types::geometry::Geometry;
use crate::types::link::Link;
use crate::types::log::Log;
use crate::types::log_state::LogState;
use crate::types::note::Note;
use crate::types::place::Place;
use crate::types::slot::Slot;
use crate::types::stage::Stage;

impl LogState {
    /// The handle of the log in slot `slot`.
    pub(crate) fn handle(&self, slot: u32) -> Log {
        Log {
            slot,
            generation: self.generation,
        }
    }

    fn ring(&self, pos: u32) -> usize {
        let len = self.chain.len().max(1);
        (self.ring_head + pos.wrapping_sub(self.first_pos) as usize) % len
    }

    /// The chunk at position `pos` of the chain.
    pub(crate) fn link(&self, pos: u32) -> Link {
        self.chain[self.ring(pos)]
    }

    /// Set the chunk at position `pos` of the chain.
    pub(crate) fn set_link(&mut self, pos: u32, link: Link) {
        let i = self.ring(pos);
        self.chain[i] = link;
    }

    /// The position after the chain's last chunk.
    pub(crate) fn next_pos(&self) -> u32 {
        self.first_pos.wrapping_add(self.links)
    }

    /// The index's note of op `op`, which the log holds.
    pub(crate) fn note(&self, op: u64) -> &Note {
        &self.index[(op % self.index.len().max(1) as u64) as usize]
    }

    /// The index's note of op `op`, to change.
    pub(crate) fn note_mut(&mut self, op: u64) -> &mut Note {
        let i = (op % self.index.len().max(1) as u64) as usize;
        &mut self.index[i]
    }

    /// Entries from the beginning to the last appended.
    pub(crate) fn entries(&self) -> u64 {
        self.last.op + 1 - self.begin_op
    }

    /// Whether the log holds op `op`.
    pub(crate) fn holds(&self, op: u64) -> bool {
        op >= self.begin_op && op <= self.last.op
    }

    /// Op `op` as an end: its `sum` and the place where it ends. The op
    /// before the beginning ends where the beginning lies.
    pub(crate) fn end_of(&self, op: u64) -> End {
        if op < self.begin_op {
            return End {
                op,
                sum: self.begin_parent,
                at: self.begin,
            };
        }
        let note = self.note(op);
        End {
            op,
            sum: note.sum,
            at: Place {
                pos: note.at.pos,
                off: note.at.off + note.blocks,
            },
        }
    }

    /// The first block in the pool of the place `at` of this log.
    pub(crate) fn block_of(&self, g: &Geometry, at: Place) -> u64 {
        g.chunk_at(self.link(at.pos).chunk) + u64::from(at.off)
    }

    /// Blocks along the log from `from` to `to`, dead space counted.
    pub(crate) fn distance(&self, g: &Geometry, from: Place, to: Place) -> u64 {
        let chunks = u64::from(to.pos.wrapping_sub(from.pos));
        (chunks * u64::from(g.chunk_blocks) + u64::from(to.off)).saturating_sub(u64::from(from.off))
    }

    /// The log's entry in the table as it now stands, and its chain's
    /// first position: an entry counts positions from there, and names the
    /// chain up to the chunk its target ends in.
    pub(crate) fn shown_entry(&self) -> Entry {
        let live = matches!(self.slot(), Slot::Adding | Slot::Open | Slot::Held);
        if !live || (self.change == Change::Remove && self.stage != Stage::Waiting) {
            return Entry::default();
        }
        let rel = |end: End| End {
            at: Place {
                pos: end.at.pos.wrapping_sub(self.first_pos),
                off: end.at.off,
            },
            ..end
        };
        let none = self.landed.op < self.begin_op;
        let nil = |end: End| End {
            at: Place::default(),
            ..end
        };
        Entry {
            live: true,
            identity: self.identity,
            born: self.born,
            begin_op: self.begin_op,
            begin_parent: self.begin_parent,
            begin_off: if none { 0 } else { self.begin.off },
            flushed: if none {
                nil(self.flushed)
            } else {
                rel(self.flushed)
            },
            target: if none {
                nil(self.landed)
            } else {
                rel(self.landed)
            },
            links: if none {
                0
            } else {
                self.landed.at.pos.wrapping_sub(self.first_pos) + 1
            },
            hold: 0,
            hold_prefix: 0,
        }
    }
}
