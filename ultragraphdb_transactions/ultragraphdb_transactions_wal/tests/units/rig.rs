// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A set of logs on the simulator, turned by hand, with a spy on what it
//! submits.

use longshore_common::io::extents::Extent;
use longshore_common::io::{Completion, Completions, Io};
use longshore_common::sim::{DiskConfig, Faults, SimIo};
use longshore_file::Span;
use longshore_file::check::Kind;
use longshore_file::check::{Spy, fail, must};
use ultragraphdb_transactions_wal::{
    Event, Extents, Format, Limits, Log, LogClass, Logs, Plain, PlainBody, Policy, Report,
    WalConfig, WalSizes,
};

/// Bytes of a block.
pub const BLOCK: u32 = 4096;
/// Bytes of a block-aligned buffer.
pub const EXTENT: u32 = 16 * BLOCK;
/// Blocks of a chunk.
pub const CHUNK_BLOCKS: u32 = 8;

/// The backend's limits before the set's plan.
pub fn limits() -> Limits {
    Limits::BASE
        .with_buffers(1)
        .with_buffer_size(EXTENT)
        .with_small_buffer_size(1024)
        .with_aligned_buffers(8)
        .with_aligned_buffer_size(EXTENT)
        .with_block_size(BLOCK)
}

/// Two logs of entries up to two blocks, in a pool of eight chunks.
pub fn sizes() -> WalSizes {
    let class = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK)).with_chunks(4);
    WalSizes::new(u64::from(CHUNK_BLOCKS) * u64::from(BLOCK), 8).with_class(class)
}

/// A simulated disk that holds the pool and its unsynced writes, and
/// tears a write at sectors of `sector` bytes.
fn disk(sector: u32) -> DiskConfig {
    DiskConfig::BASE
        .with_max_files(8)
        .with_max_dirs(4)
        .with_max_bytes_per_file(1 << 20)
        .with_max_name_len(64)
        .with_write_log_entries(256)
        .with_write_log_bytes(2 << 20)
        .with_read_error_sectors(16)
        .with_sector_size(sector)
}

/// The set, its backend and its buffers; of the default format unless
/// another is named.
pub struct Rig<F: Format = Plain> {
    pub io: Spy<SimIo>,
    pub logs: Logs<F>,
    pub x: Extents,
    pub config: WalConfig,
    pub out: Completions,
    pub events: Vec<Event>,
    /// Bytes of a block of the pool.
    pub block: u32,
    /// The number of the last sync [`Rig::turn`] told the set of: what
    /// was written before it is durable.
    pub synced: Option<u64>,
}

impl Rig {
    /// A set of `sizes` on a fresh simulated disk.
    pub fn new(sizes: WalSizes) -> Rig {
        Rig::seeded(sizes, 11)
    }

    /// A set of `sizes` on a fresh simulated disk whose choices follow
    /// `seed`.
    pub fn seeded(sizes: WalSizes, seed: u64) -> Rig {
        Rig::on_disk(sizes, seed, 512)
    }

    /// A set of `sizes` on a fresh simulated disk of sectors of `sector`
    /// bytes: with the pool's block, a block is written whole or not at
    /// all, as on a drive whose atomic unit it is.
    pub fn on_disk(sizes: WalSizes, seed: u64, sector: u32) -> Rig {
        Rig::built(limits(), sizes, seed, sector)
    }
}

impl<F: Format> Rig<F> {
    /// A set of `sizes` and of the format `F`, planned on top of `base`,
    /// on a fresh simulated disk of sectors of `sector` bytes whose
    /// choices follow `seed`.
    pub fn built(base: Limits, sizes: WalSizes, seed: u64, sector: u32) -> Rig<F> {
        let (limits, config) = must(WalConfig::plan(base, sizes), "the plan");
        let mut sim = SimIo::new(limits, seed, Faults::NONE);
        sim.setup_disk(disk(sector));
        let io = Spy::new(sim, 4096);
        let mut x = Extents::new(limits.aligned(0), limits.aligned_buffers());
        let logs = must(Logs::new(config, &limits, &mut x), "the set");
        Rig {
            io,
            logs,
            x,
            config,
            out: Completions::new(64),
            events: Vec::new(),
            block: limits.block_size(),
            synced: None,
        }
    }

    /// Note completion `c` if it is a sync's: the operation it answers is
    /// the last one given under its token, which no other takes while it
    /// is in flight.
    fn note_sync(&mut self, c: Completion) {
        let to = self.io.submitted();
        let answered = (to.saturating_sub(256)..to)
            .rev()
            .filter_map(|n| self.io.at(n))
            .find(|s| s.token() == c.token());
        if let Some(sync) = answered.filter(|s| s.describe().0 == Kind::Sync) {
            self.synced = Some(sync.number());
        }
    }

    /// Turn the backend once, route what completed, poll, and keep the
    /// events.
    pub fn turn(&mut self) {
        let wait = self.io.outstanding() > 0;
        must(self.io.tick(wait, &mut self.out), "tick");
        while let Some(c) = self.out.pop() {
            self.note_sync(c);
            let _: bool = self.logs.on_completion(&mut self.io, &mut self.x, c);
        }
        self.logs.poll(&mut self.io, &mut self.x);
        while let Some(e) = self.logs.next_event() {
            self.events.push(e);
        }
    }

    /// Let everything in flight complete before the set hears of any of
    /// it, then route it all at once.
    pub fn land_together(&mut self) {
        let mut done = Vec::new();
        for _ in 0..1000 {
            if self.io.outstanding() == 0 {
                break;
            }
            must(self.io.tick(true, &mut self.out), "tick");
            while let Some(c) = self.out.pop() {
                done.push(c);
            }
        }
        for c in done {
            let _: bool = self.logs.on_completion(&mut self.io, &mut self.x, c);
        }
    }

    /// Turn until nothing is in flight, taking no event: what the set has
    /// to report waits in it.
    pub fn drive(&mut self) {
        for _ in 0..10_000 {
            let wait = self.io.outstanding() > 0;
            must(self.io.tick(wait, &mut self.out), "tick");
            while let Some(c) = self.out.pop() {
                let _: bool = self.logs.on_completion(&mut self.io, &mut self.x, c);
            }
            self.logs.poll(&mut self.io, &mut self.x);
            if self.io.outstanding() == 0 {
                self.logs.poll(&mut self.io, &mut self.x);
                if self.io.outstanding() == 0 {
                    return;
                }
            }
        }
        fail(format_args!("the set did not come to rest"))
    }

    /// Every event the set has to report now, without turning it.
    pub fn drain(&mut self) -> Vec<Event> {
        let mut events = std::mem::take(&mut self.events);
        while let Some(e) = self.logs.next_event() {
            events.push(e);
        }
        events
    }

    /// Turn until nothing is in flight, and give the events since the last
    /// call.
    pub fn settle(&mut self) -> Vec<Event> {
        for _ in 0..10_000 {
            self.turn();
            if self.io.outstanding() == 0 {
                self.turn();
                if self.io.outstanding() == 0 {
                    return std::mem::take(&mut self.events);
                }
            }
        }
        fail(format_args!("the set did not settle"))
    }

    /// Add a log of the first class with `identity`, and wait for it.
    pub fn add(&mut self, identity: u64) -> Log {
        let log = must(self.logs.add(&mut self.io, &mut self.x, 0, identity), "add");
        assert_eq!(self.settle(), vec![Event::Added { log }]);
        log
    }

    /// How many operations of `kind` the set has submitted since the
    /// `from`-th.
    pub fn count(&self, from: u64, kind: Kind) -> usize {
        self.io
            .since(from)
            .filter(|s| s.describe().0 == kind)
            .count()
    }

    /// How many operations the set has submitted: all of them, not only
    /// those the spy's record still holds.
    pub fn submitted(&self) -> u64 {
        self.io.submitted()
    }

    /// Lose power: what no sync covered is kept, lost or torn as the
    /// simulated disk decides; the set forgets everything.
    pub fn power_loss(&mut self) {
        self.io.inner_mut().power_loss();
        self.io.lost();
        self.logs.lost(&mut self.x);
        self.events.clear();
    }

    /// Open the pool with `policy`, and give what opening reports.
    pub fn open(&mut self, policy: Policy) -> Vec<Event> {
        must(
            self.logs.open(&mut self.io, &mut self.x, "/pool", policy),
            "open",
        );
        self.settle()
    }

    /// Close the set and open its pool again.
    pub fn reopen(&mut self, policy: Policy) -> Vec<Event> {
        must(self.logs.close(&mut self.io, &mut self.x), "close");
        let closed = self.settle();
        assert_eq!(closed.last(), Some(&Event::Closed), "{closed:?}");
        self.open(policy)
    }
}

impl Rig {
    /// A set whose pool is made, with one log of identity 7 added.
    pub fn with_log() -> (Rig, Log) {
        let mut rig = Rig::new(sizes());
        must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
        assert_eq!(rig.settle(), vec![Event::Ready]);
        let log = rig.add(7);
        (rig, log)
    }

    /// An entry of `size` bytes, header and body, in an extent of its own,
    /// its body filled with `fill`; unsealed.
    pub fn entry(&mut self, size: u32, fill: u8) -> (Extent, [Span; 1]) {
        let extent = match self.x.take() {
            Some(e) => e,
            None => fail(format_args!("no extent left for an entry")),
        };
        let len = size.div_ceil(self.block) * self.block;
        let bytes = &mut self.io.buf(extent.buf())[..len as usize];
        bytes.fill(0);
        bytes[64..size as usize].fill(fill);
        bytes[40..44].copy_from_slice(&size.to_le_bytes());
        (extent, [Span::Extent { extent, at: 0, len }])
    }

    /// An entry as [`Rig::entry`] makes it, sealed with `op`, `parent` and
    /// the identity 7, as the log of [`Rig::with_log`] seals its own.
    pub fn sealed(&mut self, size: u32, fill: u8, op: u64, parent: u128) -> (Extent, [Span; 1]) {
        let (extent, spans) = self.entry(size, fill);
        let bytes = &mut self.io.buf(extent.buf())[..size as usize];
        let (header, rest) = bytes.split_at_mut(64);
        let mut body = PlainBody::default();
        Plain::body_add(&mut body, rest);
        Plain::seal(header, &body, op, parent, 7);
        (extent, spans)
    }

    /// Append an entry of `size` bytes filled with `fill`; its op. The
    /// extent goes back when its write has completed.
    pub fn append(&mut self, log: Log, size: u32, fill: u8) -> u64 {
        let (extent, spans) = self.entry(size, fill);
        let op = must(
            self.logs.append(&mut self.io, &mut self.x, log, &spans),
            "append",
        );
        let _: bool = must(self.x.release(extent), "release");
        op
    }
}

/// What opening reported of the log in `slot`.
pub fn opened(events: &[Event], slot: u32) -> (Log, Report) {
    let found = events.iter().find_map(|e| {
        if let Event::Opened { log, report } = *e {
            (log.slot() == slot).then_some((log, report))
        } else {
            None
        }
    });
    match found {
        Some(found) => found,
        None => fail(format_args!("slot {slot} was not reported in {events:?}")),
    }
}

/// The events of `log` among `events`, in their order.
pub fn of_log(events: &[Event], log: Log) -> Vec<Event> {
    events
        .iter()
        .filter(|e| log_of(e) == Some(log))
        .copied()
        .collect()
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
