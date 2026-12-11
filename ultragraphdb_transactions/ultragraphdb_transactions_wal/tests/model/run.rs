// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! One run: the set and the model taken through operations together, the
//! set's events judged as they come and the model's invariants after
//! every step. Its decisions are drawn from a seed, as the campaigns
//! draw them, or asked of the simulator's chooser, which an exploration
//! answers in every way.

use super::drive::How;
use super::model::{Kept, Slot};
use super::world::{Campaign, Layout};
use longshore_common::io::Completions;
use longshore_common::io::extents::Extent;
use longshore_common::sim::choose::{Chooser, Fault, Kind};
use longshore_file::check::{fail, must};
use ultragraphdb_transactions_wal::part_at;
use ultragraphdb_transactions_wal::{Event, Log, LogClass, TestRig, WalSizes};

/// Bytes of a block of the campaigns' pool, and of a sector of its disk.
const BLOCK: u32 = TestRig::BLOCK;

/// Two logs of two chunks each in a pool of four: a log is often at its
/// quota, and a chunk it trims away is the next it takes.
fn tight() -> WalSizes {
    let class = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK)).with_chunks(2);
    WalSizes::new(8 * u64::from(BLOCK), 4).with_class(class)
}

/// The layout of [`tight`]'s pool: one class of two slots, one table
/// block; four chunks of eight blocks.
pub const TIGHT: Layout = Layout {
    tables: 1,
    slots: 2,
    chunk_blocks: 8,
    chunks: 4,
};

#[test]
fn the_campaigns_pools_layout_is_the_sets() {
    let rig = must(TestRig::on_disk(tight(), 1, BLOCK), "the set");
    assert_eq!(rig.config().pool_bytes(), TIGHT.blocks() * u64::from(BLOCK));
    for block in 0..=TIGHT.blocks() {
        assert_eq!(
            TIGHT.part(block),
            part_at(rig.config(), block),
            "block {block}"
        );
    }
}

/// A small generator: the same seed, the same run.
pub struct Draw(pub u64);

impl Draw {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

/// What an explored run keeps beside the model: its decisions are the
/// chooser's.
pub struct Explored {
    /// What the run may do.
    pub how: How,
    /// Operations left to the run.
    pub ops_left: u32,
    /// The set was handed a completion since it was last polled, and a
    /// poll would do something: the driver polls before it asks anything
    /// else of the set.
    pub unpolled: bool,
    /// The buffers entries are appended from, two a slot, then the one
    /// read into and the one repaired from: a log's entries lie where
    /// its slot and their ops say, so two orders of the same appends
    /// leave the same memory.
    pub buffers: Vec<Extent>,
    /// The turn's completions, one at a time, while the set is explored;
    /// the checks between take them as they come.
    pub one: Completions,
    /// The cases the last step reached, one bit each.
    pub just: u16,
    /// The read in flight: its log, its op and the entry it must bring.
    pub reading: Option<(Log, u64, Kept)>,
    /// A bit was flipped: one a run.
    pub flipped: bool,
    /// The entry with this op of this slot's log was damaged on the
    /// medium while the pool was open: until it is repaired, a read of
    /// it may fail, and the log may be found held short of it.
    pub damaged: Option<(usize, u64)>,
    /// Print each step.
    pub trace: bool,
    /// The rig's events as the last step, or the build, left them: what
    /// the digest takes of them, since the rig lends them only mutably
    /// and the digest reads the run (`Run::keep_events_seen`).
    pub events: Vec<Event>,
}

pub struct Run {
    pub rig: TestRig,
    pub slots: Vec<Slot>,
    pub draw: Draw,
    pub campaign: Campaign,
    pub poisoned: bool,
    pub what: String,
    /// The slots of each class of the pool: its first, and how many.
    pub classes: Vec<(usize, usize)>,
    /// Where the pool's parts lie, as the model has it (C4).
    pub layout: Layout,
    /// No power loss, process exit or failed sync since the pool was last
    /// opened: no log may then be held for a tail (W10).
    pub clean: bool,
    /// A bit of the pool was flipped, or writes were misplaced, and no
    /// opening has written the damaged copies again since: the next may
    /// find a slot unreadable, or a record from one copy.
    pub flipped: bool,
    /// A power loss on a disk of sectors smaller than a block came while
    /// a write of a block of the table was not yet durable: the next
    /// opening may find that block torn within itself (`Sectors`).
    pub torn: bool,
    /// `Some` for a run an exploration drives.
    pub explored: Option<Explored>,
    /// Where the writes the disk put elsewhere and reported done have
    /// landed since the pool was last opened: each one's byte offset
    /// and length.
    pub landed: Vec<(u64, u64)>,
    /// How many such writes the run has noted, since it began.
    pub noted: u64,
}

impl Run {
    pub fn new(campaign: Campaign, seed: u64) -> Run {
        // A block of the pool is the disk's unit of atomic write (C1),
        // but in the campaign that is about a disk on which it is not.
        let sector = if campaign == Campaign::Sectors {
            BLOCK / 8
        } else {
            BLOCK
        };
        let mut rig = must(TestRig::on_disk(tight(), seed, sector), "the set");
        must(
            rig.call(|logs, io, x| logs.create(io, x, "/pool")),
            "create",
        );
        assert_eq!(must(rig.settle(), "settle"), vec![Event::Ready]);
        Run {
            rig,
            slots: vec![Slot::new(), Slot::new()],
            draw: Draw(seed),
            campaign,
            poisoned: false,
            what: format!("WAL_MODEL={campaign:?}:{seed}"),
            classes: vec![(0, 2)],
            layout: TIGHT,
            clean: true,
            flipped: false,
            torn: false,
            explored: None,
            landed: Vec::new(),
            noted: 0,
        }
    }

    fn chooser(&mut self) -> &mut Chooser {
        self.rig.io_mut().inner_mut().chooser_mut()
    }

    /// Which of `n` things an explored run does: every answer is tried.
    pub fn which(&mut self, n: u64) -> u64 {
        self.chooser().below(Kind::Act, n)
    }

    /// Whether `fault` happens now in an explored run: both answers are
    /// tried while the exploration's budget of faults lasts.
    pub fn fault(&mut self, fault: Fault) -> bool {
        self.chooser().chance(fault, 1)
    }

    /// An event of the set itself, or one that is judged where it is
    /// taken, whatever log it names.
    fn took_first(&mut self, event: &Event) {
        match event {
            Event::Poisoned(_) => {
                self.poisoned = true;
                self.clean = false;
                self.mark(super::drive::POISONED);
            }
            Event::Repaired { log, prefix } => {
                self.mark(super::drive::REPAIRED);
                let slot = log.slot() as usize;
                let open = self.slots[slot].held.is_none();
                if let Some(explored) = self.explored.as_mut() {
                    // The entry is whole again.
                    if open && explored.damaged == Some((slot, *prefix)) {
                        explored.damaged = None;
                    }
                }
            }
            // Nothing is reported flushed after the failure (W8).
            Event::Flushed { .. } if self.poisoned => fail(format_args!(
                "{}: {event:?} after the set was poisoned (W8)",
                self.what
            )),
            Event::Dropped { .. } if !self.poisoned => fail(format_args!(
                "{}: {event:?} of a set that is not poisoned (C11)",
                self.what
            )),
            Event::Ready
            | Event::Failed(_)
            | Event::Closed
            | Event::Added { .. }
            | Event::Removed { .. }
            | Event::Landed { .. }
            | Event::Flushed { .. }
            | Event::Truncated { .. }
            | Event::Trimmed { .. }
            | Event::Reset { .. }
            | Event::RecordSet { .. }
            | Event::Read { .. }
            | Event::Dropped { .. }
            | Event::Opened { .. }
            | Event::Unreadable { .. } => {}
        }
    }

    /// An explored run's step reached case `case`.
    pub fn mark(&mut self, case: usize) {
        if let Some(explored) = &mut self.explored {
            explored.just |= 1 << case;
        }
    }

    /// Take the set's events into the model, each judged as it comes.
    pub fn take(&mut self, events: &[Event]) {
        for event in events {
            self.took_first(event);
            if let Event::Read { log, op, result } = *event {
                self.read_reported(log, op, result);
                continue;
            }
            let Some(log) = TestRig::log_of(event) else {
                continue;
            };
            let slot = &mut self.slots[log.slot() as usize];
            // A log's events are its own: none comes under a handle that
            // is not the slot's (W7).
            let taken = if slot.handle == Some(log) {
                slot.took(event)
            } else {
                Err("an event of a log the slot does not hold (W7)")
            };
            if let Err(why) = taken {
                fail(format_args!("{}: {event:?}: {why}", self.what));
            }
        }
    }

    /// Take what the rig has kept of the set's events into the model.
    pub fn take_kept(&mut self) {
        let mut events = std::mem::take(self.rig.events_mut());
        self.take(&events);
        events.clear();
        *self.rig.events_mut() = events;
    }

    pub fn turn(&mut self) {
        must(self.rig.turn(), "turn");
        self.take_kept();
    }

    pub fn settle(&mut self) {
        let events = must(self.rig.settle(), "settle");
        self.take(&events);
    }

    /// The slot's class in the pool.
    pub fn class_of(&self, s: usize) -> u32 {
        let class = self
            .classes
            .iter()
            .position(|&(first, count)| s >= first && s < first + count);
        u32::try_from(class.unwrap_or(0)).unwrap_or(0)
    }
}
