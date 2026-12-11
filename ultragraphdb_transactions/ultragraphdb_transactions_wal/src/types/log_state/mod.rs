// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A log in memory (contract C4, C9): its chain of chunks, the index of
//! its entries, and its three ends: what is appended, what has landed and
//! what is flushed. Places here count a chain's chunks from when the log
//! was added, so trimming moves no entry of the index; an entry of the
//! table counts them from the chain's first.

use crate::types::area::Area;
use crate::types::change::Change;
use crate::types::end::End;
use crate::types::link::Link;
use crate::types::log_class::LogClass;
use crate::types::note::Note;
use crate::types::notes::Notes;
use crate::types::place::Place;
use crate::types::repair::Repair;
use crate::types::ride::Ride;
use crate::types::stage::Stage;
use crate::types::tables::Tables;

mod log_state_chain;
mod log_state_life;

/// No chunk.
pub(crate) const NONE: u32 = u32::MAX;

/// A log.
pub(crate) struct LogState {
    /// Where the log's life stands (`life.rs`); always there once the
    /// slot is made.
    pub(crate) life: Option<crate::types::life::Life>,
    pub(crate) generation: u32,
    pub(crate) class: LogClass,
    pub(crate) identity: u64,
    pub(crate) born: u64,
    pub(crate) begin_op: u64,
    pub(crate) begin_parent: u128,
    pub(crate) begin: Place,
    /// The chain, a ring indexed relative to `first_pos` from `ring_head`.
    pub(crate) chain: Box<[Link]>,
    pub(crate) ring_head: usize,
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
        let raw = crate::utils::geometry::entry_bytes(class.chunks).unwrap_or(0) as usize;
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
            ring_head: 0,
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
        log.life = Some(crate::types::life::Life::start(&mut log));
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
        self.ring_head = (self.ring_head + self.links as usize) % self.chain.len().max(1);
        self.first_pos = self.first_pos.wrapping_add(self.links);
        self.links = 0;
        self.last = nil;
        self.landed = nil;
        self.flushed = nil;
    }

    /// What is not yet reported of ops above `after` is not reported:
    /// the log no longer holds them. `begin` is the log's first op before
    /// the change: a note is kept down to it, so that what entries earned
    /// before a trim, a reset or a removal emptied the log is still
    /// reported (C12, W7), while an op below it, which the log never held,
    /// or one already reported, is not.
    pub(crate) fn cap_notes(&mut self, after: u64, begin: u64) {
        self.notes.landed = self
            .notes
            .landed
            .map(|op| op.min(after))
            .filter(|&op| op >= begin && op > self.notes.reported_landed);
        self.notes.flushed = self
            .notes
            .flushed
            .map(|op| op.min(after))
            .filter(|&op| op >= begin && op > self.notes.reported_flushed);
        self.notes.reported_landed = self.notes.reported_landed.min(after);
        self.notes.reported_flushed = self.notes.reported_flushed.min(after);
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
}
