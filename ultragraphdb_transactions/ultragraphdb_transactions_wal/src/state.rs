// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A log in memory (contract C4, C9): its chain of chunks, the index of
//! its entries, and its three ends: what is appended, what has landed and
//! what is flushed. Places here count a chain's chunks from when the log
//! was added, so trimming moves no entry of the index; an entry of the
//! table counts them from the chain's first.

use crate::entry::{End, Entry, Link, Place};
use crate::geometry::Geometry;
use crate::{Log, LogClass};

/// No chunk.
pub(crate) const NONE: u32 = u32::MAX;

/// What a log slot is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Slot {
    /// No log.
    Free,
    /// A log whose entry no barrier has written yet.
    Adding,
    /// A log.
    Open,
    /// A log held at opening, until its user resolves it.
    Held,
}

/// The change of its table entry a log waits for, one at a time.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Change {
    None,
    Add,
    Trim,
    Truncate {
        after: u64,
    },
    Reset {
        after: u64,
        parent: u128,
    },
    Remove,
    /// What opening writes of a log before it reports it: a mark put or
    /// cleared, its `flushed` confirmed, the lone policy's truncation.
    /// It reports nothing of its own.
    Opening,
    /// The mark `repairing` put on an open log before one of its entries
    /// is written again in place.
    Mark,
    /// A mark cleared after a repair: of an open log's entry, or the last
    /// of a held log, which is open from then.
    Unmark,
}

/// How far a repair is (contract C7).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Repair {
    None,
    /// An open log's entry is marked for it; the entry is written when the
    /// mark is durable.
    Marking {
        op: u64,
    },
    /// The mark is durable: the entry's write waits for room.
    Marked {
        op: u64,
    },
    /// The entry's write is in flight.
    Writing {
        op: u64,
    },
    /// A held log's entry was written: the walk goes on from it, when a
    /// scan buffer is free.
    Walk {
        op: u64,
    },
    /// The walk is under way.
    Walking,
    /// Everything written has completed: the next barrier's sync covers
    /// it, and the prefix is then `to`.
    Landed {
        to: u64,
    },
    /// The barrier of this number covers it.
    Riding {
        to: u64,
        barrier: u64,
    },
    /// Covered: the mark is being cleared.
    Unmarking {
        to: u64,
    },
}

/// How far a change is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Stage {
    /// No change.
    Idle,
    /// The log's writes in flight are waited for.
    Waiting,
    /// In effect in memory; the next barrier writes it.
    Staged,
    /// Written by the barrier of this number, and in effect when it
    /// completes.
    Riding(u64),
}

/// An entry of the index: where it lies, how much, and its checksum.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub(crate) struct Note {
    pub(crate) at: Place,
    pub(crate) blocks: u32,
    pub(crate) size: u32,
    pub(crate) sum: u128,
    /// Whether its write has completed.
    pub(crate) landed: bool,
}

/// What a barrier in flight took of a log.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) struct Ride {
    /// The barrier's number.
    pub(crate) barrier: u64,
    /// The target the log's entry was written with.
    pub(crate) target: End,
    /// The log's count of changes then: a truncation, a reset or a
    /// removal since changed the log under the barrier.
    pub(crate) changes: u32,
    /// The `flushed` the entry was written with.
    pub(crate) shown: u64,
}

/// What a log has to report, one of each kind (contract C12).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub(crate) struct Notes {
    pub(crate) landed: Option<u64>,
    pub(crate) flushed: Option<u64>,
    pub(crate) record_set: bool,
    pub(crate) done: Option<Change>,
    /// A repair is durable: the log's prefix, or the op repaired.
    pub(crate) repaired: Option<u64>,
    pub(crate) dropped: bool,
    /// Opening found neither copy of the slot's table block.
    pub(crate) unreadable: bool,
    /// Whether the slot is in the queue of logs with something to report.
    pub(crate) queued: bool,
}

/// A log's record in memory: which copy is written next and with what
/// number, and how far a `set_record` is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub(crate) struct Area {
    /// The highest number of a copy on disk.
    pub(crate) seq: u64,
    /// The copy that holds it.
    pub(crate) copy: u32,
    /// Bytes of the area.
    pub(crate) len: u32,
    /// A write of the record is in flight.
    pub(crate) writing: bool,
    /// The write completed, and no barrier's sync was asked for since.
    pub(crate) landed: bool,
    /// The barrier whose sync covers the write.
    pub(crate) riding: Option<u64>,
    /// At opening: which copies verified.
    pub(crate) valid: [bool; 2],
}

/// The tables of a log slot, made once: its chain, its index, its entry as
/// it was read, and the spans of an entry held for a repair.
#[derive(Default)]
pub(crate) struct Tables {
    pub(crate) chain: Box<[Link]>,
    pub(crate) index: Box<[Note]>,
    pub(crate) raw: Box<[u8]>,
    pub(crate) spans: Box<[Option<longshore_file::Span>]>,
}

/// A log.
pub(crate) struct LogState {
    /// Where the log's life stands (`life.rs`); always there once the
    /// slot is made.
    pub(crate) life: Option<crate::life::Life>,
    pub(crate) generation: u32,
    pub(crate) class: LogClass,
    pub(crate) identity: u64,
    pub(crate) born: u64,
    pub(crate) begin_op: u64,
    pub(crate) begin_parent: u128,
    pub(crate) begin: Place,
    /// The chain, a ring: the chunk at position `p` is at `p % quota`.
    pub(crate) chain: Box<[Link]>,
    /// The position of the chain's first chunk, and its chunks.
    pub(crate) first_pos: u32,
    pub(crate) links: u32,
    /// Chunks counted in the quota: the chain's, and those dropped and not
    /// yet free.
    pub(crate) owned: u32,
    /// The last entry appended, the target, and `flushed`.
    pub(crate) last: End,
    pub(crate) landed: End,
    pub(crate) flushed: End,
    /// The index, a ring: op `k` is at `k % entries`.
    pub(crate) index: Box<[Note]>,
    /// Entry writes in flight.
    pub(crate) flying: u32,
    pub(crate) change: Change,
    pub(crate) stage: Stage,
    pub(crate) changes: u32,
    pub(crate) ride: Option<Ride>,
    /// The `flushed` the log's entry on disk was last written with.
    pub(crate) shown: u64,
    pub(crate) area: Area,
    pub(crate) notes: Notes,
    /// The mark of the log's entry: why it is held, and the prefix found
    /// when it was marked.
    pub(crate) hold: u32,
    pub(crate) hold_prefix: u64,
    /// A held log's entry as it was read, which is how it is written
    /// until its user resolves the hold.
    pub(crate) raw: Box<[u8]>,
    /// What opening found of the log, until it is reported.
    pub(crate) report: Option<crate::Report>,
    pub(crate) repair: Repair,
    /// At opening: whether the log's claim to its chunks is in doubt.
    pub(crate) doubt: bool,
    /// The spans of the entry an open log's repair writes, held until it
    /// is submitted.
    pub(crate) spans: Box<[Option<longshore_file::Span>]>,
}

impl LogState {
    /// A free slot of `class`, whose entries lie in at most `spans` spans.
    pub(crate) fn new(class: LogClass, spans: u32) -> LogState {
        let raw = crate::geometry::entry_bytes(class.chunks).unwrap_or(0) as usize;
        let tables = Tables {
            chain: vec![Link::default(); class.chunks as usize].into_boxed_slice(),
            index: vec![Note::default(); class.entries as usize].into_boxed_slice(),
            raw: vec![0; raw].into_boxed_slice(),
            spans: vec![None; spans as usize].into_boxed_slice(),
        };
        LogState::recycled(class, 0, tables)
    }

    /// The slot's tables, to keep when the slot is made anew.
    pub(crate) fn tables(&mut self) -> Tables {
        Tables {
            chain: core::mem::take(&mut self.chain),
            index: core::mem::take(&mut self.index),
            raw: core::mem::take(&mut self.raw),
            spans: core::mem::take(&mut self.spans),
        }
    }

    /// A free slot of `class` that keeps the tables of the slot it was, so
    /// that forgetting a set allocates nothing.
    pub(crate) fn recycled(class: LogClass, generation: u32, tables: Tables) -> LogState {
        let Tables {
            chain,
            index,
            raw,
            spans,
        } = tables;
        let mut log = LogState {
            life: None,
            generation,
            class,
            identity: 0,
            born: 0,
            begin_op: 1,
            begin_parent: 0,
            begin: Place::default(),
            chain,
            first_pos: 0,
            links: 0,
            owned: 0,
            last: End::default(),
            landed: End::default(),
            flushed: End::default(),
            index,
            flying: 0,
            change: Change::None,
            stage: Stage::Idle,
            changes: 0,
            ride: None,
            shown: 0,
            area: Area::default(),
            notes: Notes::default(),
            hold: 0,
            hold_prefix: 0,
            raw,
            report: None,
            repair: Repair::None,
            doubt: false,
            spans,
        };
        log.life = Some(crate::life::Life::start(&mut log));
        log
    }

    /// An empty log that continues after op `after`, whose `sum` is
    /// `parent`: no entry, no chunk, every place nil.
    pub(crate) fn empty_after(&mut self, after: u64, parent: u128) {
        let nil = End {
            op: after,
            sum: parent,
            at: Place::default(),
        };
        self.begin_op = after + 1;
        self.begin_parent = parent;
        self.begin = Place::default();
        self.first_pos = self.first_pos.wrapping_add(self.links);
        self.links = 0;
        self.last = nil;
        self.landed = nil;
        self.flushed = nil;
    }

    /// What is not yet reported of ops above `after` is not reported:
    /// the log no longer holds them.
    pub(crate) fn cap_notes(&mut self, after: u64) {
        self.notes.landed = self.notes.landed.map(|op| op.min(after));
        self.notes.flushed = self.notes.flushed.map(|op| op.min(after));
    }

    /// Whether the log has something to report.
    pub(crate) fn has_notes(&self) -> bool {
        let n = &self.notes;
        n.landed.is_some()
            || n.flushed.is_some()
            || n.record_set
            || n.done.is_some()
            || n.repaired.is_some()
            || n.dropped
            || n.unreadable
            || self.report.is_some()
    }

    /// The handle of the log in slot `slot`.
    pub(crate) fn handle(&self, slot: u32) -> Log {
        Log {
            slot,
            generation: self.generation,
        }
    }

    fn ring(&self, pos: u32) -> usize {
        pos as usize % self.chain.len().max(1)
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
