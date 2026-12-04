// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What a log may hold. A change of a log (a truncation, a trim, a reset,
//! a removal, an addition) is in effect when its event arrives; until
//! then a crash leaves the log as it was, or changed: both histories are
//! candidates.

use longshore_wal::{Event, Log};

/// An entry as it was appended: its size and the byte its body is filled
/// with.
pub type Kept = (u32, u8);

/// One history a log may have.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    /// Whether the slot holds a log.
    pub exists: bool,
    /// The first op.
    pub first: u64,
    /// The entries from the first op on.
    pub entries: Vec<Kept>,
    /// The highest op reported flushed.
    pub flushed: u64,
}

impl Version {
    pub const NONE: Version = Version {
        exists: false,
        first: 1,
        entries: Vec::new(),
        flushed: 0,
    };

    pub fn last(&self) -> u64 {
        self.first + self.entries.len() as u64 - 1
    }

    pub fn entry(&self, op: u64) -> Option<Kept> {
        let i = usize::try_from(op.checked_sub(self.first)?).ok()?;
        self.entries.get(i).copied()
    }
}

/// A log slot of the model.
#[derive(Clone, Debug)]
pub struct Slot {
    pub handle: Option<Log>,
    /// The histories a crash may leave; the last is what the set has in
    /// memory.
    pub versions: Vec<Version>,
    /// A change of the log is in flight.
    pub changing: bool,
    /// The op a truncation in flight ends the log after.
    pub cut: Option<u64>,
}

impl Slot {
    pub fn new() -> Slot {
        Slot {
            handle: None,
            versions: vec![Version::NONE],
            changing: false,
            cut: None,
        }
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
    pub fn change(&mut self, next: Version) {
        self.versions.push(next);
        self.changing = true;
    }

    /// The change's event arrived: only the new history is left.
    fn changed(&mut self) {
        let mut next = self.versions[self.versions.len() - 1].clone();
        if let Some(after) = self.cut.take() {
            next.flushed = self.versions[0].flushed.min(after);
        }
        self.versions = vec![next];
        self.changing = false;
    }

    /// Take an event of this slot's log into the model.
    pub fn took(&mut self, event: &Event) {
        match *event {
            Event::Flushed { op, .. } => {
                for v in &mut self.versions {
                    if v.exists && op <= v.last() && op + 1 >= v.first {
                        v.flushed = v.flushed.max(op);
                    }
                }
            }
            Event::Added { .. }
            | Event::Truncated { .. }
            | Event::Trimmed { .. }
            | Event::Reset { .. } => self.changed(),
            Event::Removed { .. } => {
                self.changed();
                self.handle = None;
            }
            // A dropped change may or may not have reached the disk.
            Event::Dropped { .. } => self.changing = false,
            Event::Ready
            | Event::Failed(_)
            | Event::Closed
            | Event::Poisoned(_)
            | Event::Landed { .. }
            | Event::RecordSet { .. }
            | Event::Read { .. }
            | Event::Repaired { .. }
            | Event::Opened { .. }
            | Event::Unreadable { .. } => {}
        }
    }
}

/// The log an event is of.
pub fn log_of(event: &Event) -> Option<Log> {
    match *event {
        Event::Added { log }
        | Event::Removed { log }
        | Event::Landed { log, .. }
        | Event::Flushed { log, .. }
        | Event::Truncated { log }
        | Event::Trimmed { log }
        | Event::Reset { log }
        | Event::RecordSet { log }
        | Event::Read { log, .. }
        | Event::Dropped { log }
        | Event::Repaired { log, .. }
        | Event::Opened { log, .. } => Some(log),
        Event::Ready
        | Event::Failed(_)
        | Event::Closed
        | Event::Poisoned(_)
        | Event::Unreadable { .. } => None,
    }
}
