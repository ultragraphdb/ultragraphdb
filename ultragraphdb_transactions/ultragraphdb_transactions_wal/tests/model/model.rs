// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What a log may hold. A change of a log (a truncation, a trim, a reset,
//! a removal, an addition) is in effect when its event arrives; until
//! then a crash leaves the log as it was, or changed: both histories are
//! candidates. An event that no accepted operation accounts for, or that
//! comes a second time, breaks W7.

use longshore_wal::{Event, Log};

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
    /// An opening read the log's record from no copy, and none has been
    /// set since: it is found so again, since nothing but its user
    /// writes a record anew.
    pub record_gone: bool,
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
            record_gone: false,
        }
    }

    /// The slot as an opening found it: one history, nothing in flight.
    /// What was ever appended to it is kept.
    pub fn found(&mut self, handle: Option<Log>, version: Version, held: Option<Held>) {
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
        if self.held.is_none() {
            version.flushed = prefix;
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
            // A dropped change may or may not have reached the disk.
            Event::Dropped { .. } => {
                self.changing = false;
                self.doing = Doing::Nothing;
                self.recording = None;
                self.repairing = false;
                Ok(())
            }
            Event::RecordSet { .. } => {
                self.record_gone = false;
                let Some(fill) = self.recording.take() else {
                    return Err("a record reported set that was not being written (W7)");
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
