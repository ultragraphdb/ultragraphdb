// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What every reopening is held to: each log is one of the histories the
//! model allows, holds every op it reported flushed, returns every entry
//! as it was appended, and is held only where the contract says a log
//! may be (W3, W4, W10, W12).

use super::model::{Held, Version};
use super::ops::HEADER;
use super::run::Run;
use super::world::Campaign;
use longshore_common::io::extents::Extent;
use longshore_common::io::{Io, Op};
use longshore_file::check::{fail, must};
use ultragraphdb_transactions_wal::Part;
use ultragraphdb_transactions_wal::{Copies, Event, Format, Log, Plain, Policy, Report, TestRig};

impl Run {
    /// A buffer to read an entry into: an explored run's own, or a free
    /// one.
    pub fn reader(&mut self) -> Extent {
        if let Some(explored) = &self.explored {
            return explored.buffers[explored.buffers.len() - 2];
        }
        match self.rig.x_mut().take() {
            Some(extent) => extent,
            None => fail(format_args!("no extent left to read into")),
        }
    }

    /// The reader's buffer is done with.
    pub fn reader_done(&mut self, extent: Extent) {
        if self.explored.is_none() {
            let _: bool = must(self.rig.x_mut().release(extent), "release");
        }
    }

    /// Read op `op` of `log` into `extent`, and wait for it: the size the
    /// set reports of it, if it read and verified.
    pub fn read_now(&mut self, log: Log, op: u64, extent: Extent) -> Option<u32> {
        let into = (extent, 0, 2 * self.rig.block());
        must(
            self.rig.call(|logs, io, x| logs.read(io, x, log, op, into)),
            "read",
        );
        let events = must(self.rig.settle(), "settle");
        events.iter().find_map(|e| {
            if let Event::Read {
                op: o,
                result: Ok(size),
                ..
            } = *e
            {
                (o == op).then_some(size)
            } else {
                None
            }
        })
    }

    /// The `flushed` and target an opening read from slot `s`'s entry in
    /// the table, held to what the model knows of them without the set:
    /// `flushed` at most the target, the target at most the last op the
    /// slot's log ever had, and, read from both copies, at least the
    /// highest op it reported flushed (C6). A copy read alone may be older
    /// than the flushes reported: `newest` false.
    pub fn table_entry_bounded(&self, s: usize, report: &Report, what: &str, newest: bool) {
        let slot = &self.slots[s];
        let sealed = slot.archive.iter().filter(|e| e.identity == slot.identity);
        let top = sealed
            .map(|e| e.op)
            .chain(slot.versions.iter().map(Version::last))
            .max()
            .unwrap_or(0);
        let floor = (0..slot.versions.len())
            .map(|i| slot.flushed_of(i))
            .min()
            .unwrap_or(0);
        let read_newest = newest && report.table() == Copies::Two;
        assert!(
            report.flushed() <= report.target()
                && report.target() <= top
                && (!read_newest || report.target() >= floor),
            "{what}: slot {s}'s table entry holds flushed {} and target {}: the log's last op \
             was at most {top}, and {floor} was reported flushed (C6)",
            report.flushed(),
            report.target()
        );
    }

    /// Where op `op` of slot `s`'s log lies in the pool: the bytes the set
    /// reads it from, held to what is there. They lie in chunks (C4), and
    /// what they hold is the entry the model has at `op`, whole, sealed
    /// at `op` as the slot's log's; a location the set has wrong reads as
    /// another entry, or none. `None` when the read does not complete.
    pub fn entry_span(
        &mut self,
        s: usize,
        log: Log,
        op: u64,
        extent: Extent,
    ) -> Option<(u64, u64)> {
        let from = self.rig.io().submitted();
        let size = self.read_now(log, op, extent)?;
        let reads: Vec<(u64, u64)> = self
            .rig
            .io()
            .since(from)
            .filter_map(|sent| {
                if let Op::FileRead { len, file_off, .. } = sent.op() {
                    Some((file_off, u64::from(len)))
                } else {
                    None
                }
            })
            .collect();
        let block = u64::from(self.rig.block());
        let layout = self.layout;
        let in_chunks = |&(at, len): &(u64, u64)| {
            (at / block..(at + len).div_ceil(block))
                .all(|b| matches!(layout.part(b), Some(Part::Chunk(_))))
        };
        let bytes = &self.rig.io_mut().buf(extent.buf())[..size as usize];
        let (header, body) = bytes.split_at(HEADER.min(bytes.len()));
        let kept = self.slots[s].now().entry(op);
        let whole = kept.is_some_and(|(k, fill)| k == size && body.iter().all(|&b| b == fill))
            && header.len() == HEADER
            && Plain::header_holds(header)
            && Plain::op(header) == op
            && Plain::log(header) == self.slots[s].identity;
        match reads.as_slice() {
            [read] if whole && in_chunks(read) => Some(*read),
            _ => fail(format_args!(
                "{}: op {op} of slot {s}, which the model has as {kept:?}, read from {reads:?} \
                 as {size} bytes (C4, W4)",
                self.what
            )),
        }
    }

    /// Read every op of `version` through `prefix` and compare it with
    /// what was appended; whether all are as they were.
    pub fn reads_as(&mut self, log: Log, version: &Version, prefix: u64) -> bool {
        // The writes in flight hold the extents; let them land.
        self.settle();
        let extent = self.reader();
        let mut same = true;
        for op in version.first..=prefix {
            let Some((size, fill)) = version.entry(op) else {
                same = false;
                break;
            };
            let read = self.read_now(log, op, extent) == Some(size);
            let bytes = &self.rig.io_mut().buf(extent.buf())[64..size as usize];
            if !read || !bytes.iter().all(|&b| b == fill) {
                same = false;
                break;
            }
        }
        self.reader_done(extent);
        same
    }

    /// The byte the record of `log` is filled with as the set has it; 0
    /// for an empty record. A run sets records of four bytes of one fill:
    /// any other is a mix of two, or one never set (W5).
    pub fn record_of(&self, log: Log) -> u8 {
        let record = must(self.rig.logs().record(log), "a record");
        let fill = record.first().copied().unwrap_or(0);
        assert!(
            matches!(record.len(), 0 | 4) && record.iter().all(|&b| b == fill),
            "{}: a record of mixed bytes: {record:?}",
            self.what
        );
        fill
    }

    /// Whether slot `s`'s log may open with the record filled with
    /// `record`, read from `copies`, where its history `durable` holds
    /// the one last reported durable (the rules of `model.rs`): from two
    /// copies, that one, or the one in flight or dropped; from one, also
    /// the one before it, which the copy that does not hold the newest
    /// holds, if that copy may have been damaged; from none, an empty
    /// area. A write torn within its block tears the copy it writes,
    /// which does not hold the newest: the newest is read.
    pub fn record_allowed(&self, s: usize, copies: Copies, record: u8, durable: u8) -> bool {
        let slot = &self.slots[s];
        let set = record == durable || Some(record) == slot.recording;
        match copies {
            Copies::Two => set,
            Copies::One => set || (self.flipped && record == slot.prior),
            Copies::None => record == 0,
        }
    }

    /// Whether the last power loss may have torn a block of the table
    /// within itself, on a disk of small sectors: one was being written,
    /// and the opening that followed has not reported. Not after an
    /// opening that reported nothing happened since (`strict`).
    fn table_torn(&self, strict: bool) -> bool {
        self.campaign == Campaign::Sectors && !strict && self.torn
    }

    /// The history among `candidates` of slot `s` that the log opened
    /// as: its beginning, a prefix that holds what it reported flushed
    /// and no more than was appended, every entry as it was appended, and
    /// its record one the history allows.
    fn history(
        &mut self,
        (s, log): (usize, Log),
        report: &Report,
        candidates: &[Version],
    ) -> Option<Version> {
        let prefix = report.prefix();
        let record = self.record_of(log);
        for v in candidates {
            let fits = v.exists
                && v.first == report.first()
                && prefix >= v.flushed
                && prefix + 1 >= v.first
                && prefix <= v.last()
                && self.record_allowed(s, report.record(), record, v.record);
            if fits && self.reads_as(log, v, prefix) {
                let mut found = v.clone();
                found.record = record;
                return Some(found);
            }
        }
        None
    }

    /// The histories slot `s` may be found with. A held log may also be
    /// found further along, to its target: a repair writes the entries
    /// last appended with their ops, and one cut by a power loss, an exit
    /// or a failed sync after its write landed is found by the walk (C7,
    /// W12).
    fn candidates(&self, s: usize, was: Option<Held>) -> Vec<Version> {
        let slot = &self.slots[s];
        let mut candidates = slot.versions.clone();
        if let Some(h) = was {
            let mut further = slot.versions[0].clone();
            while further.exists && further.last() < h.target {
                let op = further.last() + 1;
                let Some(sealed) = slot.archive.iter().rev().find(|e| e.op == op) else {
                    break;
                };
                further.entries.push(sealed.kept);
            }
            if further != slot.versions[0] {
                candidates.push(further);
            }
        }
        candidates
    }

    /// Whether a hold a reopening finds is left for the run to resolve.
    fn keeps_holds(&self) -> bool {
        self.explored.as_ref().is_some_and(|e| e.how.keep_holds)
    }

    /// Open the pool and hold every log to the model: it is one of the
    /// histories a crash could leave, holds what it reported flushed, and
    /// reads back as it was appended. With `same`, nothing happened since
    /// the last opening reported: every log is found exactly as it was
    /// then (C7, *What opening makes durable before it reports*).
    pub fn reopen_checked(&mut self, same: bool) {
        let _: Vec<Event> = self.reopen_judged(same);
    }

    /// `reopen_checked`, giving what the opening reported.
    pub fn reopen_judged(&mut self, same: bool) -> Vec<Event> {
        let events = must(self.rig.open(Policy::Report), "open");
        assert_eq!(
            events.last(),
            Some(&Event::Ready),
            "{}: {events:?}",
            self.what
        );
        let strict = self.clean || same;
        self.note(format_args!(
            "opened, strict {strict}, same {same}: {events:?}"
        ));
        let damaged = self.explored.as_mut().and_then(|e| e.damaged.take());
        for s in 0..self.slots.len() {
            let slot = u32::try_from(s).unwrap_or(u32::MAX);
            let held = events.iter().any(|e| {
                matches!(e, Event::Opened { log, report } if log.slot() == slot && report.held())
            });
            if held && damaged.is_some_and(|(of, _)| of == s) {
                // An entry of the slot's log was damaged on the medium,
                // and the log is held for it: what is found of it reads
                // back, and it ends there.
                self.flipped_slot(s, &events, ("an entry damaged", 1 << s));
            } else {
                self.reopened_slot(s, &events, (strict, same));
            }
        }
        self.clean = true;
        // The opening wrote again every copy it found damaged.
        self.flipped = false;
        self.torn = false;
        events
    }

    /// What a reopening found of slot `s`, against the model.
    fn reopened_slot(&mut self, s: usize, events: &[Event], (strict, same): (bool, bool)) {
        let slot = u32::try_from(s).unwrap_or(u32::MAX);
        let there = events
            .iter()
            .any(|e| matches!(e, Event::Opened { log, .. } if log.slot() == slot));
        let report = there.then(|| must(TestRig::opened(events, slot), "opened"));
        let was = self.slots[s].held;
        let candidates = self.candidates(s, was);
        let Some((log, report)) = report else {
            // With no fault of the disk no slot is unreadable (W10); with
            // its table block torn within itself, an empty slot of the
            // copy that was read is, since the other may have held a log.
            let unreadable = events.contains(&Event::Unreadable { slot });
            let torn = self.table_torn(strict);
            assert!(
                candidates.iter().any(|v| !v.exists) && (self.flipped || torn || !unreadable),
                "{}: slot {s} holds no log in {events:?}; the model: {candidates:?}",
                self.what
            );
            self.slots[s].found(None, Version::NONE, None);
            return;
        };
        self.table_entry_bounded(s, &report, &self.what.clone(), true);
        self.hold_allowed(s, &report, was, strict);
        if report.held() {
            self.mark(super::drive::HELD);
        }
        let prefix = report.prefix();
        let keep = report.held() && self.keeps_holds();
        if report.held() && !keep {
            // Its user accepts the log as ending at its prefix.
            must(
                self.rig
                    .call(|logs, io, x| logs.truncate(io, x, log, prefix)),
                "truncate a held log",
            );
            let resolved = must(self.rig.settle(), "settle");
            assert!(
                resolved.contains(&Event::Truncated { log }),
                "{}: {resolved:?}",
                self.what
            );
        }
        let found = self.history((s, log), &report, &candidates);
        let Some(mut version) = found else {
            fail(format_args!(
                "{}: slot {s} opened as {report:?}, which is none of {candidates:?} (W3, W4)",
                self.what
            ));
        };
        assert!(
            !same || (prefix == version.last() && report.held() == was.is_some()),
            "{}: slot {s} opened as {report:?} with nothing done since it was {version:?}, held {was:?} (C7)",
            self.what
        );
        let keep_n = usize::try_from(prefix + 1 - version.first).unwrap_or(0);
        version.entries.truncate(keep_n);
        // A held log shows the `flushed` of its entry in the table until
        // its user resolves it.
        version.flushed = if keep {
            prefix.min(report.flushed())
        } else {
            prefix
        };
        let held = keep.then(|| Held {
            found: was.map_or(prefix, |h| h.found),
            prefix,
            target: report.target(),
            short_only: was.is_none_or(|h| h.short_only)
                && !report.conflict()
                && report.table() == Copies::Two,
        });
        self.slots[s].record_found(report.record(), version.record);
        self.slots[s].found(Some(log), version, held);
    }

    /// With no fault of the disk a log is held only for a tail the power
    /// loss, the process's exit or the failed sync cut: nothing is
    /// missing, and its table block was read whole (W10). A hold its user
    /// has not resolved is found again (W12).
    fn hold_allowed(&self, s: usize, report: &Report, was: Option<Held>, strict: bool) {
        let cut_tail = report.held() && report.unjudged().is_some() && !report.conflict();
        // On a disk whose sectors are smaller than a block, a power loss
        // may tear the block of the table that was being written: its
        // other copy is read, and a log of that table block is held
        // though nothing happened to it.
        let by_torn_table =
            self.table_torn(strict) && report.held() && report.table() == Copies::One;
        let held_rightly =
            !report.held() || (cut_tail && !strict) || was.is_some() || by_torn_table;
        let whole = (report.missing().is_none() || was.is_some())
            && (report.table() == Copies::Two || by_torn_table)
            && self.record_copies_allowed(s, report, strict);
        assert!(
            held_rightly && whole,
            "{}: slot {s}, with no fault of the disk, strict {strict}, held before {was:?}: {report:?} (W10)",
            self.what
        );
        if let Some(h) = was {
            // Held only for ops missing or unjudged, and whole to its
            // target, the log is whole: it opens, unless its table block
            // was read from one copy or a chunk of it is named twice now
            // (C7). Any other hold is its user's to end: by a change of
            // the log, which may have reached the disk though the crash
            // cut it before it was reported (C11).
            let to_target = h.short_only && report.prefix() == report.target();
            let opens = to_target && report.table() == Copies::Two && !report.conflict();
            let changed = self.slots[s].versions.len() > 1;
            assert!(
                (report.held() || to_target || changed)
                    && !(opens && report.held())
                    && (report.prefix() >= h.found || changed),
                "{}: slot {s} was held ({h:?}): {report:?} (W12, C7)",
                self.what
            );
        }
    }

    /// Whether slot `s`'s record was read from as many copies as the
    /// model expects (`Slot::record_copies`): a write of it in flight that
    /// landed is one copy more, and one in flight that the power loss tore
    /// within its block, on a disk of small sectors, leaves the record
    /// that was durable in one copy.
    fn record_copies_allowed(&self, s: usize, report: &Report, strict: bool) -> bool {
        let slot = &self.slots[s];
        let (expected, landed) = (slot.record_copies, slot.recording.is_some());
        let torn = self.campaign == Campaign::Sectors && !strict && landed;
        report.record() == expected
            || (report.record() == Copies::One && (torn || (landed && expected == Copies::None)))
            || (report.record() == Copies::Two && landed && expected != Copies::Two)
    }
}
