// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A set of logs on the simulator, turned by hand, with a spy on what it
//! submits.

use longshore_common::io::{Completions, Io};
use longshore_common::sim::{DiskConfig, Faults, SimIo};
use longshore_file::check::{fail, must, Spy};
use longshore_wal::{Event, Extents, Limits, LogClass, Logs, Plain, WalConfig, WalSizes};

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

/// A simulated disk that holds the pool and its unsynced writes.
fn disk() -> DiskConfig {
    DiskConfig::BASE
        .with_max_files(8)
        .with_max_dirs(4)
        .with_max_bytes_per_file(1 << 20)
        .with_max_name_len(64)
        .with_write_log_entries(256)
        .with_write_log_bytes(2 << 20)
        .with_read_error_sectors(16)
        .with_sector_size(512)
}

/// The set, its backend and its buffers.
pub struct Rig {
    pub io: Spy<SimIo>,
    pub logs: Logs<Plain>,
    pub x: Extents,
    pub config: WalConfig,
    pub out: Completions,
    pub events: Vec<Event>,
}

impl Rig {
    /// A set of `sizes` on a fresh simulated disk.
    pub fn new(sizes: WalSizes) -> Rig {
        let (limits, config) = must(WalConfig::plan(limits(), sizes), "the plan");
        let mut sim = SimIo::new(limits, 11, Faults::NONE);
        sim.setup_disk(disk());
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
        }
    }

    /// Turn the backend once, route what completed, poll, and keep the
    /// events.
    pub fn turn(&mut self) {
        let wait = self.io.outstanding() > 0;
        must(self.io.tick(wait, &mut self.out), "tick");
        while let Some(c) = self.out.pop() {
            let _: bool = self.logs.on_completion(&mut self.io, &mut self.x, c);
        }
        self.logs.poll(&mut self.io, &mut self.x);
        while let Some(e) = self.logs.next_event() {
            self.events.push(e);
        }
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
}
