// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A bit flipped on the medium of a closed pool: a log is whole as the
//! model has it, or held, and only where the bit fell; a held log's
//! prefix reads without error and holds nothing that was never appended,
//! what it reported flushed lies in its prefix or in the ranges its
//! report names, and the log opens when its user truncates it there
//! (W3, W4, W11, W12).

use super::model::{Held, Version};
use super::run::Run;
use longshore_common::io::Io;
use longshore_file::check::{fail, must};
use ultragraphdb_transactions_wal::Part;
use ultragraphdb_transactions_wal::{Copies, Event, Log, Policy, Report, TestRig};

impl Run {
    /// Close the pool, ready for a bit of it to be flipped.
    pub fn close_for_flip(&mut self) {
        self.settle();
        must(self.rig.call(|logs, io, x| logs.close(io, x)), "close");
        self.settle();
        self.closed_reported();
    }

    /// Flip bit `bit` of byte `at` of the closed pool, open it, and hold
    /// every slot to what one flipped bit may do to it: only the logs of
    /// the slots of `holdable`, one bit each, whose entries or table
    /// block the byte lies in, may be held.
    pub fn flip_closed(&mut self, at: u64, bit: u8, holdable: u8) {
        must(
            self.rig
                .io_mut()
                .inner_mut()
                .corrupt_medium_bit("/pool", at, bit),
            "a bit",
        );
        self.flipped = true;
        let flipped = format!("{}, bit {bit} of byte {at} flipped", self.what);
        let events = must(self.rig.open(Policy::Report), "open");
        assert_eq!(events.last(), Some(&Event::Ready), "{flipped}: {events:?}");
        if std::env::var("WAL_MODEL_TRACE").is_ok() {
            eprintln!("{flipped}: {events:?}");
        }
        for s in 0..self.slots.len() {
            self.flipped_slot(s, &events, (&flipped, holdable));
        }
        // Resolved, the pool is whole again: the opening wrote the
        // damaged copy again.
        self.clean = true;
        self.flipped = false;
        self.restart();
    }

    /// The slots whose logs a flip of byte `at` of the open pool may
    /// hold: those of the table block it lies in, or the one whose entry
    /// it lies in, as the set reads them; none for the header or a
    /// record. One table block a class, as in every pool a run plans.
    pub fn holdable_at(&mut self, at: u64) -> u8 {
        let block = at / u64::from(self.rig.block());
        let part = self.layout.part(block);
        if let Some(Part::Table(_, index)) = part {
            let (first, count) = self.classes[index as usize];
            return (first..first + count).fold(0, |mask, s| mask | 1 << s);
        }
        let mut mask = 0;
        if matches!(part, Some(Part::Chunk(_))) {
            for s in 0..self.slots.len() {
                if self.entry_holds(s, at) {
                    mask |= 1 << s;
                }
            }
        }
        mask
    }

    /// Whether byte `at` lies in an entry of slot `s`'s log, as the set
    /// reads it.
    fn entry_holds(&mut self, s: usize, at: u64) -> bool {
        let (Some(log), now) = (self.slots[s].handle, self.slots[s].now().clone()) else {
            return false;
        };
        let extent = self.reader();
        let mut holds = false;
        for op in now.first..=now.last() {
            let read = self.entry_span(s, log, op, extent);
            holds |= read.is_some_and(|(off, len)| (off..off + len).contains(&at));
        }
        self.reader_done(extent);
        holds
    }

    /// What a flip left of slot `s`, against the model: the log held only
    /// if its slot is of `holdable`.
    pub fn flipped_slot(&mut self, s: usize, events: &[Event], (flipped, holdable): (&str, u8)) {
        let slot = u32::try_from(s).unwrap_or(u32::MAX);
        let there = events
            .iter()
            .any(|e| matches!(e, Event::Opened { log, .. } if log.slot() == slot));
        let now = self.slots[s].now().clone();
        if !there {
            // No log: as the model has it, or lost with the newer
            // copy of its table block, and reported.
            let lost = events.contains(&Event::Unreadable { slot });
            assert!(!now.exists || lost, "{flipped}: slot {s}: {events:?}");
            self.slots[s].found(None, Version::NONE, None);
            return;
        }
        let (log, report) = must(TestRig::opened(events, slot), "opened");
        let prefix = report.prefix();
        self.record_flipped(s, log, &report, flipped);
        if !now.exists {
            // A log the newer copy of the table had removed: held, and
            // removed again.
            let stale = report.held() && report.table() == Copies::One;
            assert!(stale, "{flipped}: {report:?}");
            must(
                self.rig.call(|logs, io, x| logs.remove(io, x, log)),
                "remove a held log",
            );
            let removed = must(self.rig.settle(), "settle");
            assert!(
                removed.contains(&Event::Removed { log }),
                "{flipped}: {removed:?}"
            );
            self.slots[s].found(None, Version::NONE, None);
            return;
        }
        self.table_entry_bounded(s, &report, flipped, !self.flipped);
        if report.held() {
            self.held_by_flip(s, &report, holdable, flipped);
            // What is found reads back, whatever version of the table
            // it was found through.
            let mut found = self.adopt(s, log, (report.first(), prefix), flipped);
            if self.explored.as_ref().is_some_and(|e| e.how.keep_holds) {
                // Held, the log shows the `flushed` of its entry in the
                // table.
                found.flushed = prefix.min(report.flushed());
                let held = Held {
                    found: prefix,
                    prefix,
                    target: report.target(),
                    short_only: !report.conflict() && report.table() == Copies::Two,
                };
                self.slots[s].found(Some(log), found, Some(held));
                return;
            }
            must(
                self.rig
                    .call(|logs, io, x| logs.truncate(io, x, log, prefix)),
                "truncate a held log",
            );
            // What the walk took above the entry's `flushed` is
            // reported flushed once the log is open again.
            let resolved = must(self.rig.settle(), "settle");
            assert!(
                resolved.contains(&Event::Truncated { log }),
                "{flipped}: {resolved:?}"
            );
            self.slots[s].found(Some(log), found, None);
        } else {
            // Not held: the log is as it was closed.
            let whole = prefix == now.last() && report.first() == now.first;
            assert!(
                whole,
                "{flipped}: slot {s} opened as {report:?}, not {now:?} (W3)"
            );
            assert!(
                self.reads_as(log, &now, prefix),
                "{flipped}: slot {s} reads otherwise (W4)"
            );
            let mut version = now;
            version.record = self.record_of(log);
            self.slots[s].found(Some(log), version, None);
        }
    }

    /// A log held after a flip: of a slot the flip may hold; and, found
    /// through two copies of its table block and no chunk named twice, at
    /// the beginning the model has, with every op it reported flushed in
    /// its prefix or in the missing or unjudged range its report names
    /// (W3).
    fn held_by_flip(&self, s: usize, report: &Report, holdable: u8, flipped: &str) {
        assert!(
            holdable & (1 << s) != 0,
            "{flipped}: slot {s} held, and nothing of it was damaged: {report:?}"
        );
        if report.table() != Copies::Two || report.conflict() {
            return;
        }
        let named = |range: Option<(u64, u64)>, op: u64| {
            range.is_some_and(|(from, to)| (from..=to).contains(&op))
        };
        let versions = &self.slots[s].versions;
        let fits = versions.iter().any(|v| {
            v.exists
                && v.first == report.first()
                && (report.prefix() + 1..=v.flushed)
                    .all(|op| named(report.missing(), op) || named(report.unjudged(), op))
        });
        assert!(
            fits,
            "{flipped}: slot {s} held as {report:?}, which none of {versions:?} allows (W3)"
        );
    }

    /// What a flip left of slot `s`'s record, against the model: the last
    /// reported durable, or, read from one copy, the one before it; from
    /// none, empty (W11). A log found through one copy of its table block
    /// may be a version behind, one since removed among them (C7), whose
    /// record is its own.
    fn record_flipped(&mut self, s: usize, log: Log, report: &Report, flipped: &str) {
        let record = self.record_of(log);
        let now = self.slots[s].now();
        let behind = !now.exists || report.table() != Copies::Two;
        assert!(
            behind || self.record_allowed(s, report.record(), record, now.record),
            "{flipped}: slot {s}'s record {record} from {:?}; {now:?}, before it {}",
            report.record(),
            self.slots[s].prior
        );
        self.slots[s].record_found(report.record(), record);
    }

    /// The entries of `log` from `first` through `prefix`, as they read
    /// back: each verified by the set, and each one that was appended to
    /// the slot with its op (W4).
    fn adopt(&mut self, s: usize, log: Log, (first, prefix): (u64, u64), what: &str) -> Version {
        let extent = self.reader();
        let mut entries = Vec::new();
        for op in first..=prefix {
            let Some(size) = self.read_now(log, op, extent) else {
                fail(format_args!("{what}: op {op} of a held log's prefix"));
            };
            // An entry of a header alone has no byte of a body to tell; a
            // body is one fill throughout, as `ops.rs` writes it.
            let body = &self.rig.io_mut().buf(extent.buf())[64..size as usize];
            let fill = body.first().copied();
            if !body.iter().all(|&b| Some(b) == fill) {
                fail(format_args!(
                    "{what}: op {op} of slot {s} reads as a body of mixed bytes, which was \
                     never appended (W4)"
                ));
            }
            let appended = self.slots[s]
                .archive
                .iter()
                .find(|e| e.op == op && e.kept.0 == size && fill.is_none_or(|f| f == e.kept.1));
            let Some(appended) = appended else {
                fail(format_args!(
                    "{what}: op {op} of slot {s} reads as {size} bytes of {fill:?}, which was \
                     never appended (W4)"
                ));
            };
            entries.push(appended.kept);
        }
        self.reader_done(extent);
        Version {
            exists: true,
            first,
            entries,
            flushed: prefix,
            record: self.record_of(log),
        }
    }
}
