// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A whole set on the simulator, for the properties of a whole set: its shape
//! chosen by the property, a spy on what it submits, faults placed by
//! submission number, and a file set of its own that reads and writes the
//! pool's blocks behind the set's back.

use crate::utils_test::must::must;
use longshore_common::io::extents::{Extent, Extents};
use longshore_common::io::{Completions, Io, Limits, OpenFlags};
use longshore_common::sim::{DiskConfig, DiskFaults, Faults, PlacedFault, SimIo};
use longshore_file::check::{Kind, Spy};
use longshore_file::{Event as FileEvent, File, FileConfig, FileSizes, Files, Ticket};
use ultragraphdb_tool_bdd::{Context, TestError, TestResult};
use ultragraphdb_transactions_wal::{
    Event, Format, LogClass, Logs, Plain, Policy, WalConfig, WalSizes,
};

/// Bytes of a block.
pub const BLOCK: u32 = 4096;
/// Bytes of a block-aligned buffer.
pub const EXTENT: u32 = 16 * BLOCK;

/// The shape of a set: its classes, its pool and its disk.
pub struct Shape<'a> {
    pub seed: u64,
    pub classes: &'a [LogClass],
    pub chunk_blocks: u32,
    pub chunks: u32,
    pub sector: u32,
    pub writes: u32,
    pub reads: u32,
    pub durable_writes: bool,
}

/// Give `ext` back to the extents; it may be held still.
pub fn release(x: &mut Extents, ext: Extent) -> TestResult {
    let _: bool = must(x.release(ext), "release")?;
    Ok(())
}

/// The set, its backend, its buffers, and a file set that edits the pool.
pub struct Rig<F: Format = Plain> {
    pub io: Spy<SimIo>,
    pub logs: Logs<F>,
    pub editor: Files,
    pub x: Extents,
    pub limits: Limits,
    pub config: WalConfig,
    pub out: Completions,
    pub events: Vec<Event>,
    pub block: u32,
    pub pool_blocks: u64,
}

impl Rig<Plain> {
    /// A set of the default format, of shape `s`.
    pub fn with_shape(s: &Shape<'_>) -> TestResult<Self> {
        let mut sizes = WalSizes::new(u64::from(s.chunk_blocks) * u64::from(BLOCK), s.chunks)
            .with_writes(s.writes)
            .with_reads(s.reads)
            .with_spans(4)
            .with_durable_writes(s.durable_writes);
        for &class in s.classes {
            sizes = sizes.with_class(class);
        }
        let base = Limits::BASE
            .with_buffers(4)
            .with_buffer_size(EXTENT)
            .with_small_buffer_size(1024)
            .with_aligned_buffers(12)
            .with_aligned_buffer_size(EXTENT)
            .with_area_pages(2)
            .with_block_size(BLOCK);
        Self::built(base, sizes, s.seed, s.sector)
    }
}

impl<F: Format> Rig<F> {
    /// A set of `sizes` and of the format `F`, planned over `base`, on a
    /// fresh simulated disk of sectors of `sector` bytes following `seed`.
    pub fn built(base: Limits, sizes: WalSizes, seed: u64, sector: u32) -> TestResult<Self> {
        let (limits, config) = must(WalConfig::plan(base, sizes), "the plan")?;
        let editor_sizes = FileSizes::new(1, 2)
            .with_paths(1)
            .with_token_base(config.token_base() + config.tokens());
        let (limits, editor_cfg) = must(FileConfig::plan(limits, editor_sizes), "the editor")?;
        let mut sim = SimIo::new(limits, seed, Faults::NONE);
        sim.setup_disk(
            DiskConfig::BASE
                .with_max_files(8)
                .with_max_dirs(4)
                .with_max_bytes_per_file(4 << 20)
                .with_max_name_len(64)
                .with_write_log_entries(512)
                .with_write_log_bytes(4 << 20)
                .with_read_error_sectors(32)
                .with_sector_size(sector),
        );
        let io = Spy::new(sim, 8192);
        let mut x = Extents::new(limits.aligned(0), limits.aligned_buffers());
        let logs = must(Logs::new(config, &limits, &mut x), "the set")?;
        let editor = Files::new(editor_cfg, &limits);
        let block = limits.block_size();
        Ok(Self {
            io,
            logs,
            editor,
            x,
            limits,
            config,
            out: Completions::new(64),
            events: Vec::new(),
            block,
            pool_blocks: config.pool_bytes() / u64::from(block),
        })
    }

    /// Turn the backend once, route what completed, poll both file sets,
    /// and keep the set's events if `drain`; whether anything moved.
    pub fn step_once(&mut self, drain: bool) -> TestResult<bool> {
        let wait = self.io.outstanding() > 0;
        must(self.io.tick(wait, &mut self.out), "tick")?;
        let mut moved = false;
        while let Some(c) = self.out.pop() {
            moved = true;
            if !self.logs.on_completion(&mut self.io, &mut self.x, c) {
                let _: bool = self.editor.on_completion(&mut self.io, &mut self.x, c);
            }
        }
        self.logs.poll(&mut self.io, &mut self.x);
        self.editor.poll(&mut self.io, &mut self.x);
        if drain {
            while let Some(e) = self.logs.next_event() {
                moved = true;
                self.events.push(e);
            }
        }
        Ok(moved)
    }

    /// Turn `steps` times, taking no event: what the set has to report
    /// waits in it.
    pub fn step_no_drain(&mut self, steps: usize) -> TestResult {
        for _ in 0..steps {
            let wait = self.io.outstanding() > 0;
            must(self.io.tick(wait, &mut self.out), "tick")?;
            while let Some(c) = self.out.pop() {
                let _: bool = self.logs.on_completion(&mut self.io, &mut self.x, c);
            }
            self.logs.poll(&mut self.io, &mut self.x);
        }
        Ok(())
    }

    /// Every event kept and every event the set has to report now.
    pub fn drain_events(&mut self) -> Vec<Event> {
        while let Some(e) = self.logs.next_event() {
            self.events.push(e);
        }
        core::mem::take(&mut self.events)
    }

    /// Turn until nothing moves for a few turns; the events since the
    /// last call.
    pub fn settle(&mut self) -> TestResult<Vec<Event>> {
        let mut idle = 0u32;
        for _ in 0..50_000 {
            let moved = self.step_once(true)?;
            if moved || self.io.outstanding() > 0 {
                idle = 0;
            } else {
                idle += 1;
                if idle > 6 {
                    return Ok(core::mem::take(&mut self.events));
                }
            }
        }
        Err(TestError::new("the set did not settle within 50,000 turns"))
    }

    /// Turn until the editor comes to rest; the file its last operation
    /// opened, if one did.
    fn settle_editor(&mut self) -> TestResult<Option<File>> {
        let mut done = None;
        let mut idle = 0u32;
        for _ in 0..20_000 {
            let wait = self.io.outstanding() > 0;
            must(self.io.tick(wait, &mut self.out), "tick")?;
            let mut moved = false;
            while let Some(c) = self.out.pop() {
                moved = true;
                if !self.editor.on_completion(&mut self.io, &mut self.x, c) {
                    let _: bool = self.logs.on_completion(&mut self.io, &mut self.x, c);
                }
            }
            self.editor.poll(&mut self.io, &mut self.x);
            while let Some(FileEvent::Done { file, result, .. }) = self.editor.next_event() {
                moved = true;
                let _: u64 = must(result, "an editor's operation")?;
                done = file;
            }
            if moved || self.io.outstanding() > 0 {
                idle = 0;
            } else {
                idle += 1;
                if idle > 4 {
                    return Ok(done);
                }
            }
        }
        Err(TestError::new("the editor did not settle"))
    }

    /// Make a pool at `path`; what making it reports.
    pub fn create(&mut self, path: &str) -> TestResult<Vec<Event>> {
        must(self.logs.create(&mut self.io, &mut self.x, path), "create")?;
        self.settle()
    }

    /// Open the pool at `path` with `policy`; what opening reports.
    pub fn open(&mut self, path: &str, policy: Policy) -> TestResult<Vec<Event>> {
        must(
            self.logs.open(&mut self.io, &mut self.x, path, policy),
            "open",
        )?;
        self.settle()
    }

    /// Lose power: what no sync covered is kept, lost or torn.
    pub fn power_loss(&mut self) {
        self.io.inner_mut().power_loss();
        self.io.lost();
        self.logs.lost(&mut self.x);
        self.events.clear();
    }

    /// The process is killed: what it wrote is kept.
    pub fn process_exit(&mut self) {
        self.io.inner_mut().process_exit();
        self.io.lost();
        self.logs.lost(&mut self.x);
        self.events.clear();
    }

    /// How many operations have been submitted.
    pub fn submitted(&self) -> u64 {
        self.io.submitted()
    }

    /// How many writes have been submitted since the `from`-th operation.
    pub fn writes_since(&self, from: u64) -> usize {
        self.io
            .since(from)
            .filter(|s| s.describe().0 == Kind::Write)
            .count()
    }

    /// Place `fault` on the `op_num`-th operation.
    pub fn place_fault(&mut self, op_num: u64, fault: PlacedFault) {
        self.io.inner_mut().place_disk_fault(op_num, fault);
    }

    /// Fault the disk at random, at the rates of `faults`.
    pub fn set_disk_faults(&mut self, faults: DiskFaults) {
        self.io.inner_mut().set_disk_faults(faults);
    }

    /// Flip bit `bit` of byte `file_off` of the file at `path`, on the medium.
    pub fn corrupt_bit(&mut self, path: &str, file_off: u64, bit: u8) -> Result<(), i32> {
        self.io.inner_mut().corrupt_medium_bit(path, file_off, bit)
    }

    /// Block `block` of the file at `path`, as the medium holds it.
    pub fn read_raw_block(&mut self, path: &str, block: u64) -> TestResult<Vec<u8>> {
        let flags = OpenFlags::NONE.with_read(true).with_direct(true);
        let _: Ticket = must(self.editor.open(&mut self.io, path, flags), "editor open")?;
        let file = self.settle_editor()?.context("the editor's file")?;
        let ext = self.x.take().context("an extent")?;
        let off = block * u64::from(self.block);
        let _: Ticket = must(
            self.editor
                .read_at(&mut self.io, &mut self.x, file, (ext, 0, self.block), off),
            "editor read",
        )?;
        let _: Option<File> = self.settle_editor()?;
        let data = self.io.buf(ext.buf())[..self.block as usize].to_vec();
        release(&mut self.x, ext)?;
        let _: Ticket = must(self.editor.close(&mut self.io, file), "editor close")?;
        let _: Option<File> = self.settle_editor()?;
        Ok(data)
    }

    /// Write `data` over block `block` of the file at `path`, durably.
    pub fn write_raw_block(&mut self, path: &str, block: u64, data: &[u8]) -> TestResult {
        assert_eq!(data.len(), self.block as usize);
        let flags = OpenFlags::NONE
            .with_read(true)
            .with_write(true)
            .with_direct(true);
        let _: Ticket = must(self.editor.open(&mut self.io, path, flags), "editor open")?;
        let file = self.settle_editor()?.context("the editor's file")?;
        let ext = self.x.take().context("an extent")?;
        self.io.buf(ext.buf())[..self.block as usize].copy_from_slice(data);
        let off = block * u64::from(self.block);
        let _: Ticket = must(
            self.editor
                .write_at(&mut self.io, &mut self.x, file, (ext, 0, self.block), off),
            "editor write",
        )?;
        let _: Option<File> = self.settle_editor()?;
        let _: Ticket = must(self.editor.sync(&mut self.io, file, true), "editor sync")?;
        let _: Option<File> = self.settle_editor()?;
        release(&mut self.x, ext)?;
        let _: Ticket = must(self.editor.close(&mut self.io, file), "editor close")?;
        let _: Option<File> = self.settle_editor()?;
        Ok(())
    }
}

/// A set of two logs of entries up to two blocks, three chunks each, in a
/// pool of six chunks of `chunk_blocks` blocks, on a disk of sectors of
/// `sector` bytes following `seed`.
pub fn rig_of(seed: u64, chunk_blocks: u32, sector: u32) -> TestResult<Rig> {
    let class = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK))
        .with_chunks(3)
        .with_entries(32);
    Rig::with_shape(&Shape {
        seed,
        classes: &[class],
        chunk_blocks,
        chunks: 6,
        sector,
        writes: 4,
        reads: 2,
        durable_writes: false,
    })
}
