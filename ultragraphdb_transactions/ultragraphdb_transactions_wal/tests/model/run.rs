// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The campaigns: operations drawn from a seed, the set and the model
//! taken through them together, and every reopening checked.

use super::model::{Slot, Version};
use super::rig::{log_of, opened, Rig, BLOCK};
use longshore_common::io::Io;
use longshore_common::sim::DiskFaults;
use longshore_file::check::{fail, must};
use longshore_wal::{Copies, Event, Log, LogClass, Policy, Refused, Report, WalSizes};

/// Two logs of two chunks each in a pool of four: a log is often at its
/// quota, and a chunk it trims away is the next it takes.
fn tight() -> WalSizes {
    let class = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK)).with_chunks(2);
    WalSizes::new(8 * u64::from(BLOCK), 4).with_class(class)
}

/// A small generator: the same seed, the same run.
struct Draw(u64);

impl Draw {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }
}

/// What a campaign does to the set between its operations.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Campaign {
    /// Closes and reopens.
    Clean,
    /// Power losses.
    Power,
    /// Syncs that fail, and power losses.
    Syncs,
    /// A bit flipped on the medium of a closed pool, anywhere in it.
    Bits,
}

struct Run {
    rig: Rig,
    slots: Vec<Slot>,
    draw: Draw,
    campaign: Campaign,
    poisoned: bool,
    what: String,
}

impl Run {
    fn new(campaign: Campaign, seed: u64) -> Run {
        // A block of the pool is the disk's unit of atomic write (C1).
        let mut rig = Rig::on_disk(tight(), seed, BLOCK);
        must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
        assert_eq!(rig.settle(), vec![Event::Ready]);
        Run {
            rig,
            slots: vec![Slot::new(), Slot::new()],
            draw: Draw(seed),
            campaign,
            poisoned: false,
            what: format!("WAL_MODEL={campaign:?}:{seed}"),
        }
    }

    /// Take the set's events into the model.
    fn take(&mut self, events: &[Event]) {
        for event in events {
            if matches!(event, Event::Poisoned(_)) {
                self.poisoned = true;
            }
            if let Some(log) = log_of(event) {
                self.slots[log.slot() as usize].took(event);
            }
        }
    }

    fn turn(&mut self) {
        self.rig.turn();
        let events = std::mem::take(&mut self.rig.events);
        self.take(&events);
    }

    fn settle(&mut self) {
        let events = self.rig.settle();
        self.take(&events);
    }

    /// One operation, drawn; a refusal changes nothing in the model.
    fn step(&mut self) {
        let s = self.draw.below(2) as usize;
        let Some(log) = self.slots[s].handle else {
            return self.add(s);
        };
        let now = self.slots[s].now().clone();
        let (io, x) = (&mut self.rig.io, &mut self.rig.x);
        match self.draw.below(20) {
            0..=11 => self.append(s, log, &now),
            12..=13 => {
                let after = now.first - 1 + self.draw.below(now.entries.len() as u64 + 1);
                if self.rig.logs.truncate(io, x, log, after).is_ok() {
                    let keep = usize::try_from(after + 1 - now.first).unwrap_or(0);
                    let mut next = now.clone();
                    next.entries.truncate(keep);
                    next.flushed = next.flushed.min(after);
                    self.slots[s].cut = Some(after);
                    self.slots[s].change(next);
                }
            }
            14..=15 => {
                let flushed = now.flushed.max(now.first);
                let through = now.first + self.draw.below(flushed + 1 - now.first);
                if self.rig.logs.trim(io, x, log, through).is_ok() {
                    // A trim leaves the log's later entries, and appends
                    // go on: both histories take them.
                    let gone = usize::try_from(through + 1 - now.first).unwrap_or(0);
                    let mut next = now.clone();
                    next.entries = next.entries.split_off(gone);
                    next.first = through + 1;
                    self.slots[s].change(next);
                }
            }
            16 => {
                let after = now.last() + self.draw.below(5);
                if self.rig.logs.reset(io, x, log, after, 0x55).is_ok() {
                    self.slots[s].change(Version {
                        exists: true,
                        first: after + 1,
                        entries: Vec::new(),
                        flushed: after,
                    });
                }
            }
            17 if self.rig.logs.remove(io, x, log).is_ok() => self.slots[s].change(Version::NONE),
            _ => {}
        }
    }

    /// Add a log to slot `s`'s class, if the model has none there.
    fn add(&mut self, s: usize) {
        let slot = &self.slots[s];
        if slot.changing || slot.now().exists {
            return;
        }
        let identity = 100 + self.draw.below(1000);
        let (io, x) = (&mut self.rig.io, &mut self.rig.x);
        if let Ok(log) = self.rig.logs.add(io, x, 0, identity) {
            let added = &mut self.slots[log.slot() as usize];
            added.handle = Some(log);
            added.change(Version {
                exists: true,
                ..Version::NONE
            });
        }
    }

    /// Append an entry of a drawn size and fill.
    fn append(&mut self, s: usize, log: Log, now: &Version) {
        // The writes in flight hold the extents: let them land first.
        let free = self
            .rig
            .x
            .take()
            .is_some_and(|e| self.rig.x.release(e).is_ok());
        if !free {
            return self.settle();
        }
        let size = 64 + u32::try_from(self.draw.below(u64::from(2 * BLOCK - 64))).unwrap_or(0);
        let fill = u8::try_from(self.draw.below(250)).unwrap_or(0) + 1;
        let (extent, spans) = self.rig.entry(size, fill);
        let taken = self
            .rig
            .logs
            .append(&mut self.rig.io, &mut self.rig.x, log, &spans);
        let _: bool = must(self.rig.x.release(extent), "release");
        match taken {
            Ok(op) => {
                assert_eq!(op, now.last() + 1, "{}: ops without gaps", self.what);
                self.slots[s].appended((size, fill));
            }
            Err(Refused::Stale) => fail(format_args!("{}: a live handle is stale", self.what)),
            Err(_) => {}
        }
    }

    /// Read every op of `version` through `prefix` and compare it with
    /// what was appended; whether all are as they were.
    fn reads_as(&mut self, log: Log, version: &Version, prefix: u64) -> bool {
        // The writes in flight hold the extents; let them land.
        self.settle();
        let Some(extent) = self.rig.x.take() else {
            fail(format_args!("no extent left to read into"));
        };
        let mut same = true;
        for op in version.first..=prefix {
            let Some((size, fill)) = version.entry(op) else {
                same = false;
                break;
            };
            let into = (extent, 0, 2 * BLOCK);
            must(
                self.rig
                    .logs
                    .read(&mut self.rig.io, &mut self.rig.x, log, op, into),
                "read",
            );
            let events = self.rig.settle();
            let read = events.iter().any(|e| {
                matches!(*e, Event::Read { op: o, result: Ok(got), .. } if o == op && got == size)
            });
            let bytes = &self.rig.io.buf(extent.buf())[64..size as usize];
            if !read || !bytes.iter().all(|&b| b == fill) {
                same = false;
                break;
            }
        }
        let _: bool = must(self.rig.x.release(extent), "release");
        same
    }

    /// The history among `candidates` that the log opened as: its
    /// beginning, a prefix that holds what it reported flushed and no
    /// more than was appended, and every entry as it was appended.
    fn history(&mut self, log: Log, report: &Report, candidates: &[Version]) -> Option<Version> {
        let prefix = report.prefix();
        for v in candidates {
            let fits = v.exists
                && v.first == report.first()
                && prefix >= v.flushed
                && prefix + 1 >= v.first
                && prefix <= v.last();
            if fits && self.reads_as(log, v, prefix) {
                return Some(v.clone());
            }
        }
        None
    }

    /// Open the pool and hold every log to the model: it is one of the
    /// histories a crash could leave, holds what it reported flushed, and
    /// reads back as it was appended.
    fn reopen_checked(&mut self) {
        let events = self.rig.open(Policy::Report);
        assert_eq!(
            events.last(),
            Some(&Event::Ready),
            "{}: {events:?}",
            self.what
        );
        for s in 0..self.slots.len() {
            let slot = u32::try_from(s).unwrap_or(u32::MAX);
            let there = events
                .iter()
                .any(|e| matches!(e, Event::Opened { log, .. } if log.slot() == slot));
            let report = there.then(|| opened(&events, slot));
            let candidates = self.slots[s].versions.clone();
            let Some((log, report)) = report else {
                assert!(
                    candidates.iter().any(|v| !v.exists),
                    "{}: slot {s} holds no log; the model: {candidates:?}",
                    self.what
                );
                self.slots[s] = Slot::new();
                continue;
            };
            // With no fault of the disk a log is held only for a tail the
            // power loss cut: nothing is missing, and its table block was
            // read whole (W10).
            let cut_tail = report.held() && report.unjudged().is_some() && !report.conflict();
            assert!(
                (!report.held() || cut_tail)
                    && report.missing().is_none()
                    && report.table() == Copies::Two
                    && report.record() == Copies::Two,
                "{}: slot {s}, with no fault of the disk: {report:?}",
                self.what
            );
            let prefix = report.prefix();
            if report.held() {
                // Its user accepts the log as ending at its prefix.
                let (io, x) = (&mut self.rig.io, &mut self.rig.x);
                must(
                    self.rig.logs.truncate(io, x, log, prefix),
                    "truncate a held log",
                );
                let resolved = self.rig.settle();
                assert!(
                    resolved.contains(&Event::Truncated { log }),
                    "{}: {resolved:?}",
                    self.what
                );
            }
            let found = self.history(log, &report, &candidates);
            let Some(mut version) = found else {
                fail(format_args!(
                    "{}: slot {s} opened as {report:?}, which is none of {candidates:?}",
                    self.what
                ));
            };
            let keep = usize::try_from(prefix + 1 - version.first).unwrap_or(0);
            version.entries.truncate(keep);
            version.flushed = prefix;
            self.slots[s] = Slot {
                handle: Some(log),
                versions: vec![version],
                changing: false,
                cut: None,
            };
        }
    }

    /// Lose power and open again.
    fn crash(&mut self) {
        self.rig.power_loss();
        self.poisoned = false;
        self.rig.io.inner_mut().set_disk_faults(DiskFaults::NONE);
        self.reopen_checked();
        // What opening reported is durable: a second loss changes nothing.
        if self.draw.below(3) == 0 {
            self.rig.power_loss();
            self.reopen_checked();
        }
    }

    /// Close the pool, flip one bit of it on the medium, and open it: a
    /// log is whole as the model has it, or held; a held log's prefix
    /// reads without error, and the log opens when its user truncates it
    /// there (W3, W4, W11, W12).
    fn flip(&mut self) {
        self.settle();
        must(
            self.rig.logs.close(&mut self.rig.io, &mut self.rig.x),
            "close",
        );
        self.settle();
        let bytes = self.rig.config.pool_bytes();
        let at = self.draw.below(bytes);
        let bit = u8::try_from(self.draw.below(8)).unwrap_or(0);
        must(
            self.rig.io.inner_mut().corrupt_medium_bit("/pool", at, bit),
            "a bit",
        );
        let flipped = format!("{}, bit {bit} of byte {at} flipped", self.what);
        let events = self.rig.open(Policy::Report);
        assert_eq!(events.last(), Some(&Event::Ready), "{flipped}: {events:?}");
        if std::env::var("WAL_MODEL_TRACE").is_ok() {
            eprintln!("{flipped}: {events:?}");
        }
        for s in 0..self.slots.len() {
            self.flipped_slot(s, &events, &flipped);
        }
        // Resolved, the pool is whole again.
        self.restart();
    }

    /// What a flip left of slot `s`, against the model.
    fn flipped_slot(&mut self, s: usize, events: &[Event], flipped: &str) {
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
            self.slots[s] = Slot::new();
            return;
        }
        let (log, report) = opened(events, slot);
        let prefix = report.prefix();
        if !now.exists {
            // A log the newer copy of the table had removed: held, and
            // removed again.
            let stale = report.held() && report.table() == Copies::One;
            assert!(stale, "{flipped}: {report:?}");
            let (io, x) = (&mut self.rig.io, &mut self.rig.x);
            must(self.rig.logs.remove(io, x, log), "remove a held log");
            let removed = self.rig.settle();
            assert!(
                removed.contains(&Event::Removed { log }),
                "{flipped}: {removed:?}"
            );
            self.slots[s] = Slot::new();
            return;
        }
        if report.held() {
            // What is found reads back, whatever version of the table
            // it was found through.
            let found = self.adopt(log, report.first(), prefix, flipped);
            let (io, x) = (&mut self.rig.io, &mut self.rig.x);
            must(
                self.rig.logs.truncate(io, x, log, prefix),
                "truncate a held log",
            );
            // What the walk took above the entry's `flushed` is
            // reported flushed once the log is open again.
            let resolved = self.rig.settle();
            assert!(
                resolved.contains(&Event::Truncated { log }),
                "{flipped}: {resolved:?}"
            );
            self.slots[s].versions = vec![found];
        } else {
            // Not held: the log is as it was closed.
            let whole = prefix == now.last() && report.first() == now.first;
            assert!(
                whole,
                "{flipped}: slot {s} opened as {report:?}, not {now:?}"
            );
            assert!(
                self.reads_as(log, &now, prefix),
                "{flipped}: slot {s} reads otherwise"
            );
        }
        self.slots[s].handle = Some(log);
    }

    /// The entries of `log` from `first` through `prefix`, as they read
    /// back: each verified by the set.
    fn adopt(&mut self, log: Log, first: u64, prefix: u64, what: &str) -> Version {
        let Some(extent) = self.rig.x.take() else {
            fail(format_args!("no extent left to read into"));
        };
        let mut entries = Vec::new();
        for op in first..=prefix {
            let into = (extent, 0, 2 * BLOCK);
            must(
                self.rig
                    .logs
                    .read(&mut self.rig.io, &mut self.rig.x, log, op, into),
                "read",
            );
            let events = self.rig.settle();
            let size = events.iter().find_map(|e| {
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
            });
            let Some(size) = size else {
                fail(format_args!(
                    "{what}: op {op} of a held log's prefix: {events:?}"
                ));
            };
            entries.push((size, self.rig.io.buf(extent.buf())[64]));
        }
        let _: bool = must(self.rig.x.release(extent), "release");
        Version {
            exists: true,
            first,
            entries,
            flushed: prefix,
        }
    }

    /// Close, and open again.
    fn restart(&mut self) {
        must(
            self.rig.logs.close(&mut self.rig.io, &mut self.rig.x),
            "close",
        );
        self.settle();
        self.poisoned = false;
        self.rig.io.inner_mut().set_disk_faults(DiskFaults::NONE);
        self.reopen_checked();
    }

    fn run(&mut self, steps: u32) {
        for _ in 0..steps {
            if self.poisoned {
                // A poisoned set is closed and opened again to go on.
                self.restart();
                if self.campaign != Campaign::Clean && self.draw.below(2) == 0 {
                    self.crash();
                }
                continue;
            }
            match (self.campaign, self.draw.below(40)) {
                (Campaign::Clean, 0) => {
                    self.settle();
                    self.restart();
                }
                (Campaign::Bits, 0) => self.flip(),
                (Campaign::Power | Campaign::Syncs, 0) => self.crash(),
                (Campaign::Syncs, 1) => {
                    let faults = DiskFaults::NONE.with_sync_fail(300_000);
                    self.rig.io.inner_mut().set_disk_faults(faults);
                }
                (_, 2..=9) => self.settle(),
                (_, 10..=19) => self.turn(),
                _ => self.step(),
            }
        }
        self.settle();
        if !self.poisoned {
            // Without a failure every operation has reported, and every
            // entry appended is flushed.
            for (s, slot) in self.slots.iter().enumerate() {
                assert!(!slot.changing, "{}: slot {s} still changing", self.what);
                let now = slot.now();
                if now.exists {
                    assert_eq!(now.flushed, now.last(), "{}: slot {s} {now:?}", self.what);
                }
            }
        }
        self.restart();
    }
}

fn campaign(campaign: Campaign) {
    let name = format!("{campaign:?}");
    let replay = std::env::var("WAL_MODEL").ok();
    if let Some((which, seed)) = replay.as_deref().and_then(|r| r.split_once(':')) {
        if which == name {
            let seed = must(seed.parse::<u64>(), "a seed");
            Run::new(campaign, seed).run(400);
        }
        return;
    }
    let seeds = std::env::var("WAL_MODEL_SEEDS").ok();
    let seeds = seeds.and_then(|n| n.parse::<u64>().ok()).unwrap_or(40);
    for seed in 1..=seeds {
        Run::new(campaign, seed).run(400);
    }
}

#[test]
fn clean() {
    campaign(Campaign::Clean);
}

#[test]
fn power_losses() {
    campaign(Campaign::Power);
}

#[test]
fn failed_syncs() {
    campaign(Campaign::Syncs);
}

#[test]
fn flipped_bits() {
    campaign(Campaign::Bits);
}
