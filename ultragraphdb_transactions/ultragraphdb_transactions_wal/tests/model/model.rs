// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What a log may hold. A change of a log (a truncation, a trim, a reset,
//! a removal, an addition) is in effect when its event arrives; until
//! then a crash leaves the log as it was, or changed: both histories are
//! candidates. An event that no accepted operation accounts for, or that
//! comes a second time, breaks W7.
//!
//! A log's record, as the model holds it (C6, C8, W5, W11), each rule
//! checked at every opening (`checks.rs`, `record_allowed`, and
//! `hold_allowed`) and between steps (`invariants.rs`):
//!
//! - A record whose `RecordSet` was reported is durable: until another is
//!   set, every opening finds it, from two copies (C8: the operation
//!   completes once a barrier's sync has covered its write; C6).
//! - A `set_record` in flight, or dropped by a poisoning (C11), when the
//!   power is lost, the process ends or the set is closed: the opening
//!   finds the record that was durable or the new one, each whole and
//!   never a mix, from two copies (W5). It writes the copy that does not
//!   hold the newest (C8), so the copy holding the old record is not
//!   touched; a write a failed sync left readable is made durable by the
//!   opening that reports it, or not reported (C7, C11). On a disk whose
//!   sectors are smaller than the block the write may be torn within its
//!   block; that copy does not verify, and the old record is read from
//!   one copy (C8, *A block is replaced whole*).
//! - Between two steps the set shows the record last reported durable,
//!   not one in flight (`Logs::record`).
//! - A copy damaged on the medium: the record is read from the other, the
//!   newest or the one before it, and reported from one copy (C8: "the
//!   copy read may be older than the last its user was told was
//!   durable"); that opening writes the damaged copy again from it, so
//!   the next finds two (C7, C8).
//! - Both copies damaged: the area is empty, reported from no copy, at
//!   every opening until its user sets a record (W11). The set then
//!   writes one copy (C8 says copy 0; the set writes copy 1, which
//!   `tests/README.md` notes), so the next opening reads one copy and
//!   writes the other again; the one after reads two.
//! - A log added to a slot has an empty record: the copies there are of
//!   another `born` (C8, C10). A reset keeps the record; a removal takes
//!   it with the log.

use longshore_wal::{Copies, Event, Log};

/// An entry as it was appended: its size and the byte its body is filled
/// with.
pub type Kept = (u32, u8);

/// An entry as it was sealed, to give again as a repair, and to know an
/// entry a log returns as one that was appended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Sealed {
    pub op: u64,
    pub kept: Kept,
    pub parent: u128,
    pub identity: u64,
}

/// One history a log may have.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Version {
    /// Whether the slot holds a log.
    pub exists: bool,
    /// The first op.
    pub first: u64,
    /// The entries from the first op on.
    pub entries: Vec<Kept>,
    /// The highest op reported flushed.
    pub flushed: u64,
    /// The byte the log's record is filled with as it was last reported
    /// durable; 0 for an empty record.
    pub record: u8,
}

impl Version {
    pub const NONE: Version = Version {
        exists: false,
        first: 1,
        entries: Vec::new(),
        flushed: 0,
        record: 0,
    };

    pub fn last(&self) -> u64 {
        self.first + self.entries.len() as u64 - 1
    }

    pub fn entry(&self, op: u64) -> Option<Kept> {
        let i = usize::try_from(op.checked_sub(self.first)?).ok()?;
        self.entries.get(i).copied()
    }
}

/// The change of a log that is in flight.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Doing {
    Nothing,
    Add,
    Truncate,
    Trim,
    Reset,
    Remove,
}

/// A hold its user has not resolved: what opening reported of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Held {
    /// The prefix the first opening found: what it took was made durable
    /// before it was reported, so no later opening finds less.
    pub found: u64,
    /// The prefix found, and since repaired to.
    pub prefix: u64,
    /// The target of the log's entry in the table.
    pub target: u64,
    /// Held only for ops missing or unjudged: a repair to the target ends
    /// it.
    pub short_only: bool,
}

/// A log slot of the model.
#[derive(Clone, Debug, Hash)]
pub struct Slot {
    pub handle: Option<Log>,
    /// The histories a crash may leave; the last is what the set has in
    /// memory.
    pub versions: Vec<Version>,
    /// A change of the log is in flight.
    pub changing: bool,
    /// Which.
    pub doing: Doing,
    /// The op a truncation in flight ends the log after.
    pub cut: Option<u64>,
    /// The byte of a record whose write is in flight.
    pub recording: Option<u8>,
    /// A repair is in flight.
    pub repairing: bool,
    /// The log is held, and its user has not resolved it.
    pub held: Option<Held>,
    /// Entries appended to the slot so far: what the next is filled from.
    pub made: u32,
    /// Every entry ever appended to the slot.
    pub archive: Vec<Sealed>,
    /// The identity of the slot's log.
    pub identity: u64,
    /// From how many copies the next opening with no fault of the disk
    /// reads the slot's record: two; none, when an opening read it from
    /// no copy and nothing has set it since (nothing but its user writes
    /// a record anew); one, when a record was set since, into one copy.
    /// The slot's, not its log's: a log added keeps it.
    pub record_copies: Copies,
    /// The byte the record before the durable one was filled with: what
    /// the copy that does not hold the newest holds, and a read from one
    /// copy may give (C8).
    pub prior: u8,
}

impl Slot {
    pub fn new() -> Slot {
        Slot {
            handle: None,
            versions: vec![Version::NONE],
            changing: false,
            doing: Doing::Nothing,
            cut: None,
            recording: None,
            repairing: false,
            held: None,
            made: 0,
            archive: Vec::new(),
            identity: 0,
            record_copies: Copies::Two,
            prior: 0,
        }
    }

    /// The slot as an opening found it: one history, nothing in flight.
    /// What was ever appended to it is kept.
    pub fn found(&mut self, handle: Option<Log>, version: Version, held: Option<Held>) {
        if handle.is_none() {
            // An opening writes again a record copy that did not verify,
            // of a slot with a log or not.
            if self.record_copies == Copies::One {
                self.record_copies = Copies::Two;
            }
            self.prior = 0;
        }
        self.handle = handle;
        self.versions.clear();
        self.versions.push(version);
        self.changing = false;
        self.doing = Doing::Nothing;
        self.cut = None;
        self.recording = None;
        self.repairing = false;
        self.held = held;
    }

    /// An opening found the log's record filled with `record`, read from
    /// `copies`: what a later read from one copy may give in its place,
    /// and from how many copies the next opening reads it. Called before
    /// [`Slot::found`], while the model has what was durable before.
    pub fn record_found(&mut self, copies: Copies, record: u8) {
        let last = self.versions[0].record;
        self.prior = match copies {
            // The copy that did not verify is written again from the one
            // read.
            Copies::One | Copies::None => record,
            // The other copy holds the record before the newest: the one
            // it held, or, if a record in flight landed, the one that was
            // durable.
            Copies::Two if record == last => self.prior,
            Copies::Two => last,
        };
        self.record_copies = match copies {
            Copies::None => Copies::None,
            Copies::One | Copies::Two => Copies::Two,
        };
    }

    pub fn now(&self) -> &Version {
        &self.versions[self.versions.len() - 1]
    }

    /// An entry was appended: to every history it can still follow.
    pub fn appended(&mut self, kept: Kept) {
        for v in &mut self.versions {
            v.entries.push(kept);
        }
    }

    /// A change takes the log from what it is to `next`.
    pub fn change(&mut self, next: Version, doing: Doing) {
        self.versions.push(next);
        self.changing = true;
        self.doing = doing;
    }

    /// The change's event arrived: only the new history is left.
    fn changed(&mut self) {
        let mut next = self.versions[self.versions.len() - 1].clone();
        if let Some(after) = self.cut.take() {
            next.flushed = self.versions[0].flushed.min(after);
        }
        self.versions.clear();
        self.versions.push(next);
        self.changing = false;
        self.doing = Doing::Nothing;
    }

    /// The `flushed` the set may show for history `i`: a truncation in
    /// flight lowers what was flushed before it took effect.
    pub fn flushed_of(&self, i: usize) -> u64 {
        let v = &self.versions[i];
        match self.cut {
            Some(after) if i + 1 == self.versions.len() => self.versions[0].flushed.min(after),
            Some(_) | None => v.flushed,
        }
    }

    /// The event of change `doing` arrived, which must be the one in
    /// flight.
    fn done(&mut self, doing: Doing) -> Result<(), &'static str> {
        if !self.changing || self.doing != doing {
            return Err("a change reported that was not in flight (W7)");
        }
        self.changed();
        Ok(())
    }

    /// A repair moved a held log's prefix to `prefix`: the entries up to
    /// it are those last appended with their ops.
    fn repaired(&mut self, prefix: u64) -> Result<(), &'static str> {
        if !core::mem::take(&mut self.repairing) {
            return Err("a repair reported that was not in flight (W7)");
        }
        let Some(mut held) = self.held else {
            return Ok(());
        };
        let archive = &self.archive;
        let version = &mut self.versions[0];
        while version.last() < prefix {
            let op = version.last() + 1;
            let Some(sealed) = archive.iter().rev().find(|e| e.op == op) else {
                return Err("a repair took an entry that was never appended (W4)");
            };
            version.entries.push(sealed.kept);
        }
        held.prefix = prefix;
        self.held = (!held.short_only || prefix < held.target).then_some(held);
        // Above `F` a repair's progress holds across a restart only once
        // it has reached the target: then the log is durable to it, held
        // or not, and a truncation later keeps that; until then a restart
        // finds the prefix at `F` again (C7).
        if prefix >= held.target {
            version.flushed = version.flushed.max(prefix);
        }
        Ok(())
    }

    /// The log was reported flushed through `op`.
    fn flushed(&mut self, op: u64) -> Result<(), &'static str> {
        let mut any = false;
        for v in &mut self.versions {
            if v.exists && op <= v.last() && op + 1 >= v.first {
                v.flushed = v.flushed.max(op);
                any = true;
            }
        }
        if any {
            Ok(())
        } else {
            Err("an op reported flushed that no history of the log holds (W2)")
        }
    }

    /// Take an event of this slot's log into the model; why it breaks the
    /// contract, if it does.
    pub fn took(&mut self, event: &Event) -> Result<(), &'static str> {
        match *event {
            Event::Flushed { op, .. } => self.flushed(op),
            Event::Added { .. } => self.done(Doing::Add),
            Event::Trimmed { .. } => self.done(Doing::Trim),
            Event::Truncated { .. } => {
                self.held = None;
                self.done(Doing::Truncate)
            }
            Event::Reset { .. } => {
                self.held = None;
                self.done(Doing::Reset)
            }
            Event::Removed { .. } => {
                self.handle = None;
                self.held = None;
                if self.recording.is_some() {
                    return Err("a log removed with a write of its record in flight (C10)");
                }
                self.done(Doing::Remove)
            }
            // A dropped change may or may not have reached the disk; so
            // may a record's write, which stays in `recording` for the
            // next opening to find or not.
            Event::Dropped { .. } => {
                self.changing = false;
                self.doing = Doing::Nothing;
                self.repairing = false;
                Ok(())
            }
            Event::RecordSet { .. } => {
                let Some(fill) = self.recording.take() else {
                    return Err("a record reported set that was not being written (W7)");
                };
                // The copy written held the record before the durable
                // one; it now holds the newest. Over two copies lost, the
                // set wrote one of them; over one, the other.
                self.prior = self.versions[0].record;
                self.record_copies = match self.record_copies {
                    Copies::None => Copies::One,
                    Copies::One | Copies::Two => Copies::Two,
                };
                for v in &mut self.versions {
                    if v.exists {
                        v.record = fill;
                    }
                }
                Ok(())
            }
            Event::Repaired { prefix, .. } => self.repaired(prefix),
            Event::Ready
            | Event::Failed(_)
            | Event::Closed
            | Event::Poisoned(_)
            | Event::Landed { .. }
            | Event::Read { .. }
            | Event::Opened { .. }
            | Event::Unreadable { .. } => Ok(()),
        }
    }
}
