// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What an explored run may ask of the set at a step, by what the model
//! holds, and each operation as an explored run asks it: with what is
//! not explored fixed, so that the same operations in another order
//! leave the same state.

use super::drive::{Act, FLIPPED, FULL, Pre, REFUSED, Target, WAITED};

use ultragraphdb_transactions_wal::RefusedErrorEnum;

use super::model::{Doing, Version};
use super::run::Run;
use super::world::{BLOCK, SLOTS, TABLE_BLOCKS, entry_bytes, header_at, record_at, table_at};
use longshore_common::io::Io;
use longshore_file::check::{fail, must, some};
use ultragraphdb_transactions_wal::WalErrorEnum;
use ultragraphdb_transactions_wal::{Log, RefusedError, WalError};

/// The most operations a step chooses among.
pub const MOST: usize = 32;

/// What a flip is aimed at.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Aim {
    /// Nothing: the log it would fall on holds no entry.
    Nothing,
    /// A byte of the pool.
    Byte(u64),
    /// The entry with this op of the log in this slot.
    Entry(usize, u64),
}

/// The identity of the log in slot `s`: the same for every log the slot
/// holds, so that an entry of an earlier one would chain into a later.
fn identity_of(s: usize) -> u64 {
    100 + s as u64
}

impl Run {
    /// The operations the run may ask now, by the model: for each of its
    /// slots, what its log takes, and an operation it must refuse where
    /// the refusal is the point.
    pub fn choices(&self, list: &mut [Option<(Act, usize)>; MOST]) -> usize {
        let Some(explored) = &self.explored else {
            return 0;
        };
        if explored.ops_left == 0 {
            return 0;
        }
        let mut count = 0;
        let mut put = |act: Act, s: usize| {
            if count < MOST {
                list[count] = Some((act, s));
                count += 1;
            }
        };
        let how = &explored.how;
        for &s in how.slots {
            let slot = &self.slots[s];
            let now = slot.now();
            for &act in how.palette {
                let free = slot.handle.is_none() && !slot.changing;
                let open = slot.handle.is_some() && now.exists && !slot.changing;
                let held = slot.held.is_some();
                let offered = match act {
                    Act::Add => free,
                    // During a change too: an append is refused then.
                    Act::Append => slot.handle.is_some() && now.exists && !held,
                    Act::Truncate | Act::Reset | Act::Remove => open,
                    Act::Trim => open && !held && now.flushed >= now.first,
                    Act::Record => open && slot.recording.is_none(),
                    Act::Read => open && !now.entries.is_empty() && explored.reading.is_none(),
                    Act::Repair => open && !slot.repairing && (held || !now.entries.is_empty()),
                    Act::Restart | Act::Flip => false,
                };
                if offered {
                    put(act, s);
                }
            }
        }
        if how.palette.contains(&Act::Restart) {
            put(Act::Restart, 0);
        }
        if how.palette.contains(&Act::Flip) && !explored.flipped {
            put(Act::Flip, 0);
        }
        count
    }

    /// Ask `act` of slot `s`.
    pub fn act(&mut self, act: Act, s: usize) {
        let now = self.slots[s].now().clone();
        let entries = now.entries.len() as u64;
        self.note(format_args!("{act:?} of slot {s}, which is {now:?}"));
        if act == Act::Add {
            let class = self.class_of(s);
            let _: bool = self.add(class, identity_of(s));
            return;
        }
        if act == Act::Restart {
            self.quiet(|r| {
                r.settle();
                r.settled();
                r.restart();
            });
            return;
        }
        if act == Act::Flip {
            self.quiet(|r| {
                r.settle();
                r.settled();
            });
            let aim = self.flip_aim();
            self.quiet(|r| r.flip_explored(aim));
            // What an opening reports is durable.
            self.power_loss();
            self.quiet(|r| r.reopen_checked(true));
            return;
        }
        let log = some(self.slots[s].handle, "the slot's log");
        let waits = self.rig.logs.usage().writes() > 0;
        match act {
            Act::Append => self.append_fixed(s, log, &now),
            Act::Truncate => {
                let after = now.first - 1 + self.which(entries + 1);
                self.truncate(s, log, &now, after);
            }
            Act::Trim => {
                let through = now.first + self.which(now.flushed + 1 - now.first);
                self.trim(s, log, &now, through);
            }
            Act::Reset => {
                let after = now.last() + self.which(2);
                self.reset(s, log, &now, after);
            }
            Act::Remove => self.remove(s, log),
            Act::Record => self.record(s, log),
            Act::Read => {
                let op = now.first + self.which(entries);
                self.read_asked(s, log, op);
            }
            Act::Repair => self.repair_asked(s, log, &now),
            Act::Add | Act::Restart | Act::Flip => {}
        }
        let waited = matches!(act, Act::Truncate | Act::Reset | Act::Remove);
        if waited && waits && self.slots[s].changing {
            self.mark(WAITED);
        }
    }

    /// Append the next entry of slot `s`, with a fill of its own, from
    /// the one of the slot's two buffers that its count of entries says.
    fn append_fixed(&mut self, s: usize, log: Log, now: &Version) {
        let Some(explored) = &self.explored else {
            return;
        };
        let extent = explored.buffers[2 * s + (self.slots[s].made % 2) as usize];
        // The last write from the buffer is still in flight: not now.
        if self.rig.x.holds(extent) != Some(1) {
            return;
        }
        let fill = u8::try_from(self.slots[s].made % 250).unwrap_or(0) + 1;
        let wide = explored.how.wide;
        let size = entry_bytes(wide);
        let spans = self.write_entry(extent, (size, fill));
        // The set's own answer, for the cases a refusal reaches.
        let slot = &self.slots[s];
        let refuses = slot.held.is_some() || (slot.changing && slot.doing != Doing::Trim);
        let entries = slot.now().entries.len();
        if !self.append_spans(s, log, now, (size, fill), (extent, &spans)) {
            if refuses {
                self.mark(REFUSED);
            } else if entries >= if wide { 2 } else { 4 } {
                self.mark(FULL);
            }
        }
    }

    /// Ask for op `op` of slot `s` to be read.
    fn read_asked(&mut self, s: usize, log: Log, op: u64) {
        let Some(kept) = self.slots[s].now().entry(op) else {
            return;
        };
        let extent = self.reader();
        // No entry's fill is 0: a read that writes nothing into the
        // buffer reads as no entry, never as the last one read into it.
        self.rig.io.buf(extent.buf())[..2 * BLOCK as usize].fill(0);
        let into = (extent, 0, 2 * BLOCK);
        let asked = self
            .rig
            .logs
            .read(&mut self.rig.io, &mut self.rig.x, log, op, into);
        match asked {
            Ok(()) => {
                if let Some(explored) = self.explored.as_mut() {
                    explored.reading = Some((log, op, kept));
                }
            }
            // Its write has not completed, or the reads planned are in
            // flight.
            Err(RefusedError(RefusedErrorEnum::Busy)) => {}
            Err(why) => fail(format_args!(
                "{}: a read of op {op} of slot {s} refused: {why:?}",
                self.what
            )),
        }
    }

    /// A read was reported: the one asked for, with the entry as it was
    /// appended, or gone with a change of its log.
    pub fn read_reported(&mut self, log: Log, op: u64, result: Result<u32, WalError>) {
        let Some(explored) = self.explored.as_mut() else {
            return;
        };
        let Some((asked, of, kept)) = explored.reading.take() else {
            fail(format_args!(
                "{}: a read of op {op} reported that was not asked for (W7)",
                self.what
            ));
        };
        // Only the entry damaged on the medium may read as corrupt.
        let damaged = explored.damaged == Some((log.slot() as usize, op));
        let extent = self.reader();
        let bytes = self.rig.io.buf(extent.buf());
        let fill = bytes[super::ops::HEADER];
        // Every byte of the body, each the fill it was appended with.
        let whole = |size: u32| {
            size == kept.0
                && bytes[super::ops::HEADER..size as usize]
                    .iter()
                    .all(|&b| b == kept.1)
        };
        let whole = match result {
            Ok(size) => whole(size),
            Err(_) => false,
        };
        let slot = &self.slots[log.slot() as usize];
        let changed = slot.changing || slot.handle != Some(log) || slot.now().entry(op).is_none();
        let good = match result {
            Ok(_) => whole,
            Err(WalError(WalErrorEnum::Gone)) => changed,
            Err(WalError(WalErrorEnum::Corrupt { .. })) => damaged,
            Err(_) => false,
        };
        assert!(
            good && (asked, of) == (log, op),
            "{}: op {of} of {asked:?}, appended as {kept:?}, read as {result:?} of op {op}, fill {fill}",
            self.what
        );
    }

    /// Repair the slot's log: a held log with the entry after its
    /// prefix, an open one with one of its own entries again.
    fn repair_asked(&mut self, s: usize, log: Log, now: &Version) {
        let op = match self.slots[s].held {
            Some(held) => held.prefix + 1,
            None => now.first + self.which(now.entries.len() as u64),
        };
        let found = self.slots[s].archive.iter().rev().find(|e| e.op == op);
        let (Some(sealed), Some(explored)) = (found.copied(), &self.explored) else {
            return;
        };
        let extent = explored.buffers[explored.buffers.len() - 1];
        if self.rig.x.holds(extent) != Some(1) {
            return;
        }
        let spans = self.write_sealed(extent, &sealed);
        let (io, x) = (&mut self.rig.io, &mut self.rig.x);
        let taken = self.rig.logs.repair(io, x, log, &spans);
        self.note(format_args!("repair with op {op}: {taken:?}"));
        if taken.is_ok() {
            self.slots[s].repairing = true;
        }
    }

    /// What a flip of the run falls on: a copy of the header, of a block
    /// of the table or of a record, or an entry a log holds, as the
    /// chooser says.
    fn flip_aim(&mut self) -> Aim {
        let Some(targets) = self.explored.as_ref().map(|e| e.how.flips) else {
            return Aim::Nothing;
        };
        let target = targets[usize::try_from(self.which(targets.len() as u64)).unwrap_or(0)];
        let slots = SLOTS as u64;
        if target == Target::Entry {
            let s = usize::try_from(self.which(slots)).unwrap_or(0);
            let now = self.slots[s].now();
            let (first, entries) = (now.first, now.entries.len() as u64);
            if self.slots[s].handle.is_none() || entries == 0 {
                return Aim::Nothing;
            }
            return Aim::Entry(s, first + self.which(entries));
        }
        let copy = self.which(2);
        Aim::Byte(match target {
            Target::Header | Target::Entry => header_at(copy) + 9,
            Target::Table => table_at(copy, self.which(u64::from(TABLE_BLOCKS))) + 9,
            Target::Record => record_at(copy, self.which(slots)) + 9,
        })
    }

    /// The byte of the pool at which op `op` of `log` lies: where the set
    /// reads it from, held to what is there (`entry_span`).
    fn entry_at(&mut self, log: Log, op: u64) -> Option<u64> {
        let extent = self.reader();
        let s = log.slot() as usize;
        self.entry_span(s, log, op, extent).map(|(at, _)| at)
    }

    /// Close the pool, flip one bit of what `aim` names, and open it.
    fn flip_explored(&mut self, aim: Aim) {
        // Where an entry lies is asked of the open set.
        // So are the logs it may hold: of a header, a table block or a
        // record, without a read.
        let at = match aim {
            Aim::Nothing => None,
            Aim::Byte(at) => Some((at, self.holdable_at(at))),
            Aim::Entry(s, op) => {
                let log = some(self.slots[s].handle, "the slot's log");
                self.entry_at(log, op).map(|at| (at + 30, 1 << s))
            }
        };
        self.close_for_flip();
        if let Some(explored) = self.explored.as_mut() {
            explored.flipped = true;
        }
        let Some((at, holdable)) = at else {
            return self.reopen_checked(false);
        };
        self.note(format_args!("a bit of byte {at} flipped ({aim:?})"));
        self.mark(FLIPPED);
        self.flip_closed(at, 3, holdable);
    }

    /// One step of what a scenario does before its exploration.
    pub fn before(&mut self, pre: Pre) {
        match pre {
            Pre::Add(s) => {
                let class = self.class_of(s);
                assert!(self.add(class, identity_of(s)), "{pre:?}");
            }
            Pre::Append(s, count) => {
                for _ in 0..count {
                    let log = some(self.slots[s].handle, "the slot's log");
                    let now = self.slots[s].now().clone();
                    self.append_fixed(s, log, &now);
                    assert!(self.slots[s].now().last() > now.last(), "{pre:?}");
                    self.settle();
                }
            }
            Pre::Trim(s, through) => {
                let log = some(self.slots[s].handle, "the slot's log");
                let now = self.slots[s].now().clone();
                self.trim(s, log, &now, through);
                assert!(self.slots[s].changing, "{pre:?}");
            }
            Pre::Record(s) => {
                let log = some(self.slots[s].handle, "the slot's log");
                self.record(s, log);
                assert!(self.slots[s].recording.is_some(), "{pre:?}");
            }
            Pre::Damage(s, op) => {
                let log = some(self.slots[s].handle, "the slot's log");
                let at = some(self.entry_at(log, op), "where the entry lies");
                let sim = self.rig.io.inner_mut();
                must(sim.corrupt_medium_bit("/pool", at + 30, 3), "a bit");
                if let Some(explored) = self.explored.as_mut() {
                    explored.damaged = Some((s, op));
                }
            }
            Pre::Flip(at) => {
                // The flip's opening holds every slot to what a flipped
                // bit leaves, an entry damaged before it among that; the
                // openings after it hold a log to its hold. The logs it
                // may hold: those of the byte's table block or entry, and
                // the one with the entry damaged.
                let mut holdable = self.holdable_at(at);
                if let Some((s, _)) = self.explored.as_mut().and_then(|e| e.damaged.take()) {
                    holdable |= 1 << s;
                }
                self.close_for_flip();
                self.flip_closed(at, 3, holdable);
            }
            Pre::Restart => {
                self.settle();
                self.settled();
                self.restart();
            }
        }
        self.settle();
    }
}
