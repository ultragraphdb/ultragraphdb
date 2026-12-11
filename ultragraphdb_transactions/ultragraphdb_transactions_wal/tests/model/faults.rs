// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What the campaigns do to the disk and the process beyond a power
//! loss: writes the disk loses, tears or misplaces and reports done
//! (W11); operations it reports failed, before or after they took
//! effect; the process ended with its writes kept; and the power lost
//! again while the pool is being opened.

use super::run::Run;
use longshore_common::sim::PlacedFault;
use longshore_file::check::{fail, must};
use ultragraphdb_transactions_wal::Part;
use ultragraphdb_transactions_wal::{Event, Policy, TestRig, WalError};

/// Bytes of a block of the campaigns' pool.
const BLOCK: u32 = TestRig::BLOCK;

impl Run {
    /// An entry appended whose write the disk loses, tears or puts
    /// elsewhere, and reports done. Whether the run goes on: where the
    /// set did not take the entry the fault waits for whatever it
    /// submits next, a block of the table perhaps, which W11 leaves out,
    /// so the run ends there, unjudged.
    pub fn silently(&mut self) -> bool {
        let s = self.draw.below(2) as usize;
        let slot = &self.slots[s];
        let Some(log) = slot.handle else {
            return true;
        };
        if slot.held.is_some() || slot.changing || self.poisoned {
            return true;
        }
        let fault = match self.draw.below(3) {
            0 => PlacedFault::LostSilent,
            1 => PlacedFault::TornSilent,
            _ => PlacedFault::MisdirectedWrite,
        };
        let now = slot.now().clone();
        if std::env::var("WAL_MODEL_TRACE").is_ok() {
            eprintln!("{}: {fault:?} on the next append to slot {s}", self.what);
        }
        let free = self
            .rig
            .x_mut()
            .take()
            .is_some_and(|e| self.rig.x_mut().release(e).is_ok());
        if !free {
            self.settle();
            return true;
        }
        self.append_with(s, log, &now, Some(fault))
    }

    /// Note the writes the disk has put elsewhere since the last look:
    /// the simulator misplaces one when it carries the write out.
    pub fn landings(&mut self) {
        let count = self.rig.io().inner().misdirected_write_count();
        while self.noted < count {
            let Some(landed) = self.rig.io().inner().misdirected_write(self.noted) else {
                fail(format_args!(
                    "{}: a misplaced write went unnoted",
                    self.what
                ));
            };
            if std::env::var("WAL_MODEL_TRACE").is_ok() {
                let block = landed.0 / u64::from(BLOCK);
                eprintln!("{}: landed at block {block}, {} bytes", self.what, landed.1);
            }
            self.landed.push(landed);
            self.noted += 1;
        }
    }

    /// Whether the writes the disk misplaced since the pool was last
    /// opened fell on both copies of its header: the one damage of theirs
    /// two copies do not outlast. A table block is written again by the
    /// barriers, and a record by its user, so what fell on those may be
    /// gone again; nothing writes the header but an opening.
    fn header_gone(&self) -> bool {
        let block = u64::from(BLOCK);
        let hit = |copy: u32| {
            self.landed.iter().any(|&(at, len)| {
                (at / block..(at + len).div_ceil(block))
                    .any(|b| self.layout.part(b) == Some(Part::Header(copy)))
            })
        };
        hit(0) && hit(1)
    }

    /// Close the pool and open it, and hold it to what entries lost, torn
    /// or misplaced may do to it (W3, W4 and W11): it opens, unless both
    /// copies of its header were written over, and then it is refused as
    /// no pool; each slot's log is whole, or held with a prefix that
    /// reads, and whole again once truncated there. Whether the run goes
    /// on.
    pub fn found_out(&mut self) -> bool {
        self.close_for_flip();
        self.landings();
        self.flipped = true;
        let silent = format!("{}, after silent faults", self.what);
        let gone = self.header_gone();
        self.landed.clear();
        let events = must(self.rig.open(Policy::Report), "open");
        if gone {
            let refused = [Event::Failed(WalError::not_a_pool())];
            assert_eq!(events, refused, "{silent}: no copy of the header is left");
            return false;
        }
        assert_eq!(events.last(), Some(&Event::Ready), "{silent}: {events:?}");
        // A misplaced write may have fallen on any log's entries.
        for s in 0..self.slots.len() {
            self.flipped_slot(s, &events, (&silent, u8::MAX));
        }
        // The opening wrote again every copy it found damaged.
        self.clean = true;
        self.flipped = false;
        self.restart();
        true
    }

    /// An entry appended, and one of the set's next operations, the
    /// entry's write, a block of the table or a sync, failed as the disk
    /// reports it: before it took effect or after, cut short, torn or
    /// lost. The set is then poisoned, or the fault fell where it does
    /// nothing; what the next opening finds is judged as after a failed
    /// sync. Whether the run goes on: where the set did not take the
    /// entry, or did not come to the operation, the fault waits for one
    /// of an opening, and the run ends there, unjudged.
    pub fn erring(&mut self) -> bool {
        let s = self.draw.below(2) as usize;
        let slot = &self.slots[s];
        let Some(log) = slot.handle else {
            return true;
        };
        if slot.held.is_some() || slot.changing || self.poisoned {
            return true;
        }
        let fault = match self.draw.below(5) {
            0 => PlacedFault::Fail,
            1 => PlacedFault::FailAfter,
            2 => PlacedFault::ShortWrite,
            3 => PlacedFault::TornReported,
            _ => PlacedFault::LostReported,
        };
        let now = slot.now().clone();
        let ahead = self.draw.below(4);
        self.settle();
        let next = self.rig.submitted();
        self.rig
            .io_mut()
            .inner_mut()
            .place_disk_fault(next + 1 + ahead, fault);
        if !self.append_with(s, log, &now, None) {
            return false;
        }
        self.settle();
        if std::env::var("WAL_MODEL_TRACE").is_ok() {
            let came = self.rig.submitted() > next + ahead;
            let kind = self
                .rig
                .io()
                .since(next + ahead)
                .next()
                .map(|op| op.describe().0);
            eprintln!(
                "erring: {fault:?} on {kind:?}, came {came}, poisoned {}",
                self.poisoned
            );
        }
        self.rig.submitted() > next + ahead
    }

    /// The process ends: what it wrote is kept, synced or not, and the
    /// set is gone. The pool opened again is judged as after a power
    /// loss.
    pub fn exit(&mut self) {
        self.process_exit();
        self.reopen_checked(false);
    }

    fn process_exit(&mut self) {
        self.rig.io_mut().inner_mut().process_exit();
        self.rig.io_mut().lost();
        self.rig.call(|logs, _, x| logs.lost(x));
        self.rig.events_mut().clear();
        self.poisoned = false;
        self.clean = false;
    }

    /// The power is lost, and lost again, or the process ended, while
    /// the pool is being opened, after some of the opening's turns: what
    /// an opening has written when it is cut off must leave the pool one
    /// that opens, to one of the histories the first loss could leave
    /// (W3, W4); and what that opening reports is durable.
    pub fn crash_opening(&mut self) {
        self.power_loss();
        must(
            self.rig
                .call(|logs, io, x| logs.open(io, x, "/pool", Policy::Report)),
            "open",
        );
        for _ in 0..self.draw.below(24) {
            must(self.rig.turn(), "turn");
        }
        if std::env::var("WAL_MODEL_TRACE").is_ok() {
            let done = self.rig.events_mut().contains(&Event::Ready);
            eprintln!(
                "opening cut off: done {done}, in flight {}",
                self.rig.io().outstanding()
            );
        }
        let reported = self.reported_ready();
        if self.draw.below(2) == 0 {
            self.power_loss();
        } else {
            self.process_exit();
        }
        let events = self.reopen_judged(false);
        // What the cut-off opening reported was durable before it did
        // (C7): the next finds each log to at least that prefix.
        for &(slot, prefix) in &reported {
            let (_, found) = must(TestRig::opened(&events, slot), "opened");
            if found.prefix() < prefix {
                fail(format_args!(
                    "{}: slot {slot} reported to {prefix} by an opening cut off after it was \
                     ready, found to {} by the next (C7): {events:?}",
                    self.what,
                    found.prefix()
                ));
            }
        }
        if self.draw.below(3) == 0 {
            self.power_loss();
            self.reopen_checked(true);
        }
    }

    /// The prefix each log was reported opened to, if the opening has
    /// reported it is ready; none otherwise.
    fn reported_ready(&mut self) -> Vec<(u32, u64)> {
        let events = &*self.rig.events_mut();
        if !events.contains(&Event::Ready) {
            return Vec::new();
        }
        let opened = events.iter().filter_map(|e| {
            if let Event::Opened { log, report } = *e {
                Some((log.slot(), report.prefix()))
            } else {
                None
            }
        });
        opened.collect()
    }
}
