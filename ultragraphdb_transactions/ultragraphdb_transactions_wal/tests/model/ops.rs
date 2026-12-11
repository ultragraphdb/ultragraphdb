// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The operations of a run, each asked of the set and, when it is taken,
//! of the model. A refusal changes nothing in the model; an operation the
//! contract says a log does not take now, and the set took, fails the run.

use super::model::{Doing, Kept, Sealed, Version};

use super::run::Run;
use longshore_common::io::Io;
use longshore_common::io::extents::Extent;
use longshore_file::Span;
use longshore_file::check::fail;
use ultragraphdb_transactions_wal::RefusedErrorEnum;
use ultragraphdb_transactions_wal::{Format, Log, Plain, PlainBody, RefusedError};

/// Bytes of the header of the entries a run appends.
pub const HEADER: usize = 64;

/// The parent a reset gives the log's next entry: any but 0, so that a
/// reset's chain is told from a new log's.
pub const RESET_PARENT: u128 = 0x55;

impl Run {
    /// A change of slot `s` was accepted: one is in flight for a log at a
    /// time (C10).
    fn change_taken(&self, s: usize, what: &str) {
        let slot = &self.slots[s];
        if slot.changing {
            fail(format_args!(
                "{}: {what} of slot {s} accepted with {:?} in flight (C10)",
                self.what, slot.doing
            ));
        }
    }

    /// Add a log to `class` with `identity`; whether the set took it.
    pub fn add(&mut self, class: u32, identity: u64) -> bool {
        let (io, x) = (&mut self.rig.io, &mut self.rig.x);
        let Ok(log) = self.rig.logs.add(io, x, class, identity) else {
            return false;
        };
        let s = log.slot() as usize;
        let free = !self.slots[s].changing && !self.slots[s].now().exists;
        if !free || self.class_of(s) != class {
            fail(format_args!(
                "{}: a log added to slot {s}, which is not free in class {class}",
                self.what
            ));
        }
        let added = &mut self.slots[s];
        added.handle = Some(log);
        added.identity = identity;
        // Its record's copies are of another `born`: empty, both.
        added.prior = 0;
        added.change(
            Version {
                exists: true,
                ..Version::NONE
            },
            Doing::Add,
        );
        true
    }

    /// An entry of `kept` in `extent`, unsealed: its spans.
    pub fn write_entry(&mut self, extent: Extent, kept: Kept) -> [Span; 1] {
        let (size, fill) = kept;
        let len = size.div_ceil(self.rig.block) * self.rig.block;
        let bytes = &mut self.rig.io.buf(extent.buf())[..len as usize];
        bytes.fill(0);
        bytes[HEADER..size as usize].fill(fill);
        bytes[40..44].copy_from_slice(&size.to_le_bytes());
        [Span::Extent { extent, at: 0, len }]
    }

    /// Append the entry of `kept` that `spans` hold in `extent`; whether
    /// the set took it.
    pub fn append_spans(
        &mut self,
        s: usize,
        log: Log,
        now: &Version,
        kept: Kept,
        (extent, spans): (Extent, &[Span]),
    ) -> bool {
        let taken = self
            .rig
            .logs
            .append(&mut self.rig.io, &mut self.rig.x, log, spans);
        match taken {
            Ok(op) => {
                assert_eq!(op, now.last() + 1, "{}: ops without gaps", self.what);
                let slot = &self.slots[s];
                // Appends go on during a trim, and during nothing else
                // that changes the log (C10); a held log takes none (C7).
                let refused = slot.held.is_some()
                    || (slot.changing && slot.doing != Doing::Trim)
                    || self.poisoned;
                if refused {
                    fail(format_args!(
                        "{}: op {op} appended to slot {s} with {:?} in flight, held {:?} (C7, C10)",
                        self.what, slot.doing, slot.held
                    ));
                }
                let header = &self.rig.io.buf(extent.buf())[..HEADER];
                let sealed = Sealed {
                    op,
                    kept,
                    parent: Plain::parent(header),
                    identity: Plain::log(header),
                    sum: Plain::sum(header),
                };
                // Sealed as its log's, at its op, its parent the sum of an
                // entry of op `op - 1` this log sealed; the first entry
                // of a log, or after a reset, 0 or the reset's parent (C5).
                let before: Vec<u128> = slot
                    .archive
                    .iter()
                    .filter(|e| e.op + 1 == op && e.identity == slot.identity)
                    .map(|e| e.sum)
                    .collect();
                let starts = now.entries.is_empty() && [0, RESET_PARENT].contains(&sealed.parent);
                let chained = starts || before.contains(&sealed.parent);
                if Plain::op(header) != op || sealed.identity != slot.identity || !chained {
                    fail(format_args!(
                        "{}: op {op} of slot {s} (log {}) sealed as {sealed:?} at op {}, after \
                         sums {before:?}",
                        self.what,
                        slot.identity,
                        Plain::op(header)
                    ));
                }
                let appended = &mut self.slots[s];
                appended.appended(kept);
                appended.archive.push(sealed);
                appended.made += 1;
                true
            }
            Err(RefusedError(RefusedErrorEnum::Stale)) => {
                fail(format_args!("{}: a live handle is stale", self.what))
            }
            Err(_) => false,
        }
    }

    /// End the log after `after`.
    pub fn truncate(&mut self, s: usize, log: Log, now: &Version, after: u64) {
        let (io, x) = (&mut self.rig.io, &mut self.rig.x);
        if self.rig.logs.truncate(io, x, log, after).is_ok() {
            self.change_taken(s, "a truncation");
            let keep = usize::try_from(after + 1 - now.first).unwrap_or(0);
            let mut next = now.clone();
            next.entries.truncate(keep);
            next.flushed = next.flushed.min(after);
            self.slots[s].cut = Some(after);
            self.slots[s].change(next, Doing::Truncate);
        }
    }

    /// Drop the log's entries through `through`.
    pub fn trim(&mut self, s: usize, log: Log, now: &Version, through: u64) {
        let (io, x) = (&mut self.rig.io, &mut self.rig.x);
        if self.rig.logs.trim(io, x, log, through).is_ok() {
            self.change_taken(s, "a trim");
            // A trim goes from the log's beginning to its `flushed`.
            if through < now.first || through > now.flushed {
                fail(format_args!(
                    "{}: a trim of slot {s} through {through} accepted, the log \
                     beginning at {} and flushed through {}",
                    self.what, now.first, now.flushed
                ));
            }
            // A trim leaves the log's later entries, and appends go on:
            // both histories take them.
            let gone = usize::try_from(through + 1 - now.first).unwrap_or(0);
            let mut next = now.clone();
            next.entries = next.entries.split_off(gone);
            next.first = through + 1;
            self.slots[s].change(next, Doing::Trim);
        }
    }

    /// Empty the log, to go on after `after`, its next entry's parent
    /// [`RESET_PARENT`].
    pub fn reset(&mut self, s: usize, log: Log, now: &Version, after: u64) {
        let (io, x) = (&mut self.rig.io, &mut self.rig.x);
        if self.rig.logs.reset(io, x, log, after, RESET_PARENT).is_ok() {
            self.change_taken(s, "a reset");
            let next = Version {
                exists: true,
                first: after + 1,
                entries: Vec::new(),
                flushed: after,
                record: now.record,
            };
            self.slots[s].change(next, Doing::Reset);
        }
    }

    /// Remove the log.
    pub fn remove(&mut self, s: usize, log: Log) {
        let (io, x) = (&mut self.rig.io, &mut self.rig.x);
        if self.rig.logs.remove(io, x, log).is_ok() {
            self.change_taken(s, "a removal");
            self.slots[s].change(Version::NONE, Doing::Remove);
        }
    }

    /// Write a record of the log, filled with a byte of its own: not that
    /// of the record durable or of the one before it, so that what an
    /// opening finds names the record it is.
    pub fn record(&mut self, s: usize, log: Log) {
        let slot = &self.slots[s];
        let taken = [slot.versions[0].record, slot.now().record, slot.prior];
        let mut fill = u8::try_from(slot.made % 250).unwrap_or(0) + 1;
        while taken.contains(&fill) {
            fill = fill % 250 + 1;
        }
        let area = [fill; 4];
        let (io, x) = (&mut self.rig.io, &mut self.rig.x);
        if self.rig.logs.set_record(io, x, log, &area).is_ok() {
            let setting = &mut self.slots[s];
            // One is in flight for a log at a time (C8); a log being
            // removed takes nothing but reads (C10).
            if setting.recording.is_some() || setting.doing == Doing::Remove {
                fail(format_args!(
                    "{}: a record of slot {s} taken with {:?} in flight, {:?} being written",
                    self.what, setting.doing, setting.recording
                ));
            }
            setting.recording = Some(fill);
            setting.made += 1;
        }
    }

    /// The sealed entry `sealed` in `extent`: its spans.
    pub fn write_sealed(&mut self, extent: Extent, sealed: &Sealed) -> [Span; 1] {
        let spans = self.write_entry(extent, sealed.kept);
        let size = sealed.kept.0 as usize;
        let bytes = &mut self.rig.io.buf(extent.buf())[..size];
        let (header, rest) = bytes.split_at_mut(HEADER);
        let mut body = PlainBody::default();
        Plain::body_add(&mut body, rest);
        Plain::seal(header, &body, sealed.op, sealed.parent, sealed.identity);
        spans
    }
}
