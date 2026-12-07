// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Shared deterministic simulator rig for Ephyra property tests of `longshore_wal`.

use longshore_common::io::extents::{Extent, Extents};
use longshore_common::io::{Completions, Io, Limits, OpenFlags};
use longshore_common::sim::{DiskConfig, DiskFaults, Faults, PlacedFault, SimIo};
use longshore_file::check::{fail, must, Kind, Spy};
use longshore_file::{Event as FileEvent, File, FileConfig, FileSizes, Files, Span, Ticket};
use longshore_wal::{
    Event, Format, Log, LogClass, Logs, Plain, PlainBody, Policy, Report, WalConfig, WalError,
    WalSizes,
};

pub(crate) const BLOCK: u32 = 4096;
pub(crate) const EXTENT: u32 = 16 * BLOCK;

pub(crate) struct Shape<'a> {
    pub(crate) seed: u64,
    pub(crate) classes: &'a [LogClass],
    pub(crate) chunk_blocks: u32,
    pub(crate) chunks: u32,
    pub(crate) sector: u32,
    pub(crate) writes: u32,
    pub(crate) reads: u32,
    pub(crate) durable_writes: bool,
}

pub(crate) fn take_some<T>(opt: Option<T>, why: &str) -> T {
    match opt {
        Some(v) => v,
        None => fail(format_args!("missing {why}")),
    }
}

pub(crate) fn release_ext(x: &mut Extents, ext: Extent) {
    discard(x.release(ext));
}

pub(crate) fn discard<T>(val: T) {
    drop(val);
}

pub(crate) struct WalRig<F: Format = Plain> {
    pub(crate) io: Spy<SimIo>,
    pub(crate) logs: Logs<F>,
    pub(crate) editor: Files,
    pub(crate) x: Extents,
    pub(crate) limits: Limits,
    pub(crate) config: WalConfig,
    pub(crate) out: Completions,
    pub(crate) events: Vec<Event>,
    pub(crate) block: u32,
    pub(crate) pool_blocks: u64,
}

impl WalRig<Plain> {
    pub(crate) fn with_shape(s: &Shape<'_>) -> Self {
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

impl<F: Format> WalRig<F> {
    pub(crate) fn built(base: Limits, sizes: WalSizes, seed: u64, sector: u32) -> Self {
        let (limits, config) = must(WalConfig::plan(base, sizes), "WalConfig::plan");
        let editor_sizes = FileSizes::new(1, 2)
            .with_paths(1)
            .with_token_base(config.token_base() + config.tokens());
        let (limits, editor_cfg) = must(FileConfig::plan(limits, editor_sizes), "FileConfig");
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
        let logs = must(Logs::new(config, &limits, &mut x), "Logs::new");
        let editor = Files::new(editor_cfg, &limits);
        let block = limits.block_size();
        let pool_blocks = config.pool_bytes() / u64::from(block);
        Self {
            io,
            logs,
            editor,
            x,
            limits,
            config,
            out: Completions::new(64),
            events: Vec::new(),
            block,
            pool_blocks,
        }
    }

    pub(crate) fn step_once(&mut self, drain: bool) -> bool {
        let wait = self.io.outstanding() > 0;
        must(self.io.tick(wait, &mut self.out), "tick");
        let mut moved = false;
        while let Some(c) = self.out.pop() {
            moved = true;
            if !self.logs.on_completion(&mut self.io, &mut self.x, c) {
                discard(self.editor.on_completion(&mut self.io, &mut self.x, c));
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
        moved
    }

    pub(crate) fn step_no_drain(&mut self, steps: usize) {
        for _ in 0..steps {
            let wait = self.io.outstanding() > 0;
            must(self.io.tick(wait, &mut self.out), "tick");
            while let Some(c) = self.out.pop() {
                discard(self.logs.on_completion(&mut self.io, &mut self.x, c));
            }
            self.logs.poll(&mut self.io, &mut self.x);
        }
    }

    pub(crate) fn drain_events(&mut self) -> Vec<Event> {
        while let Some(e) = self.logs.next_event() {
            self.events.push(e);
        }
        core::mem::take(&mut self.events)
    }

    pub(crate) fn settle(&mut self) -> Vec<Event> {
        let mut idle = 0u32;
        for _ in 0..50_000 {
            let moved = self.step_once(true);
            if moved || self.io.outstanding() > 0 {
                idle = 0;
            } else {
                idle += 1;
                if idle > 6 {
                    return core::mem::take(&mut self.events);
                }
            }
        }
        fail(format_args!("WalRig did not settle within 50_000 turns"))
    }

    pub(crate) fn settle_editor(&mut self) -> Option<File> {
        let mut done = None;
        let mut idle = 0u32;
        for _ in 0..20_000 {
            let wait = self.io.outstanding() > 0;
            must(self.io.tick(wait, &mut self.out), "tick");
            let mut moved = false;
            while let Some(c) = self.out.pop() {
                moved = true;
                if !self.editor.on_completion(&mut self.io, &mut self.x, c) {
                    discard(self.logs.on_completion(&mut self.io, &mut self.x, c));
                }
            }
            self.editor.poll(&mut self.io, &mut self.x);
            while let Some(FileEvent::Done { file, result, .. }) = self.editor.next_event() {
                moved = true;
                let _: u64 = must(result, "editor file op");
                done = file;
            }
            if moved || self.io.outstanding() > 0 {
                idle = 0;
            } else {
                idle += 1;
                if idle > 4 {
                    return done;
                }
            }
        }
        fail(format_args!("editor did not settle"))
    }

    pub(crate) fn create(&mut self, path: &str) -> Vec<Event> {
        must(self.logs.create(&mut self.io, &mut self.x, path), "create");
        self.settle()
    }

    pub(crate) fn open(&mut self, path: &str, policy: Policy) -> Vec<Event> {
        must(
            self.logs.open(&mut self.io, &mut self.x, path, policy),
            "open",
        );
        self.settle()
    }

    pub(crate) fn power_loss(&mut self) {
        self.io.inner_mut().power_loss();
        self.io.lost();
        self.logs.lost(&mut self.x);
        self.events.clear();
    }

    pub(crate) fn process_exit(&mut self) {
        self.io.inner_mut().process_exit();
        self.io.lost();
        self.logs.lost(&mut self.x);
        self.events.clear();
    }

    pub(crate) fn submitted(&self) -> u64 {
        self.io.submitted()
    }

    pub(crate) fn writes_since(&self, from: u64) -> usize {
        self.io
            .since(from)
            .filter(|s| s.describe().0 == Kind::Write)
            .count()
    }

    pub(crate) fn place_fault(&mut self, op_num: u64, fault: PlacedFault) {
        self.io.inner_mut().place_disk_fault(op_num, fault);
    }

    pub(crate) fn set_disk_faults(&mut self, faults: DiskFaults) {
        self.io.inner_mut().set_disk_faults(faults);
    }

    pub(crate) fn corrupt_bit(&mut self, path: &str, file_off: u64, bit: u8) -> Result<(), i32> {
        self.io.inner_mut().corrupt_medium_bit(path, file_off, bit)
    }

    pub(crate) fn read_raw_block(&mut self, path: &str, block: u64) -> Vec<u8> {
        let flags = OpenFlags::NONE.with_read(true).with_direct(true);
        let _: Ticket = must(self.editor.open(&mut self.io, path, flags), "editor open");
        let file = take_some(self.settle_editor(), "editor file");
        let ext = take_some(self.x.take(), "extent");
        let off = block * u64::from(self.block);
        let _: Ticket = must(
            self.editor
                .read_at(&mut self.io, &mut self.x, file, (ext, 0, self.block), off),
            "editor read",
        );
        discard(self.settle_editor());
        let data = self.io.buf(ext.buf())[..self.block as usize].to_vec();
        release_ext(&mut self.x, ext);
        let _: Ticket = must(self.editor.close(&mut self.io, file), "editor close");
        discard(self.settle_editor());
        data
    }

    pub(crate) fn write_raw_block(&mut self, path: &str, block: u64, data: &[u8]) {
        assert_eq!(data.len(), self.block as usize);
        let flags = OpenFlags::NONE
            .with_read(true)
            .with_write(true)
            .with_direct(true);
        let _: Ticket = must(self.editor.open(&mut self.io, path, flags), "editor open");
        let file = take_some(self.settle_editor(), "editor file");
        let ext = take_some(self.x.take(), "extent");
        self.io.buf(ext.buf())[..self.block as usize].copy_from_slice(data);
        let off = block * u64::from(self.block);
        let _: Ticket = must(
            self.editor
                .write_at(&mut self.io, &mut self.x, file, (ext, 0, self.block), off),
            "editor write",
        );
        discard(self.settle_editor());
        let _: Ticket = must(self.editor.sync(&mut self.io, file, true), "editor sync");
        discard(self.settle_editor());
        release_ext(&mut self.x, ext);
        let _: Ticket = must(self.editor.close(&mut self.io, file), "editor close");
        discard(self.settle_editor());
    }
}

pub(crate) fn make_plain_entry(rig: &mut WalRig<Plain>, size: u32, tag: u8) -> (Extent, u32) {
    let ext = take_some(rig.x.take(), "extent");
    let len = size.div_ceil(rig.block) * rig.block;
    let buf = &mut rig.io.buf(ext.buf())[..len as usize];
    buf.fill(0);
    for (i, b) in buf[Plain::HEADER..size as usize].iter_mut().enumerate() {
        *b = tag.wrapping_add((i as u8).wrapping_mul(31));
    }
    buf[40..44].copy_from_slice(&size.to_le_bytes());
    (ext, len)
}

pub(crate) fn make_sealed_plain_entry(
    rig: &mut WalRig<Plain>,
    size: u32,
    tag: u8,
    op: u64,
    parent: u128,
    identity: u64,
) -> (Extent, u32) {
    let (ext, len) = make_plain_entry(rig, size, tag);
    let buf = &mut rig.io.buf(ext.buf())[..size as usize];
    let (head, body_bytes) = buf.split_at_mut(Plain::HEADER);
    let mut body = PlainBody::default();
    Plain::body_add(&mut body, body_bytes);
    Plain::seal(head, &body, op, parent, identity);
    (ext, len)
}

pub(crate) fn append_plain(rig: &mut WalRig<Plain>, log: Log, size: u32, tag: u8) -> Option<u64> {
    let (ext, len) = make_plain_entry(rig, size, tag);
    let spans = [Span::Extent {
        extent: ext,
        at: 0,
        len,
    }];
    let res = rig.logs.append(&mut rig.io, &mut rig.x, log, &spans).ok();
    release_ext(&mut rig.x, ext);
    res
}

pub(crate) fn read_plain(
    rig: &mut WalRig<Plain>,
    log: Log,
    op: u64,
) -> Result<(u32, u64, u64, u128, Vec<u8>), WalError> {
    let ext = take_some(rig.x.take(), "extent");
    let cap = rig.limits.aligned_buffer_size();
    must(
        rig.logs
            .read(&mut rig.io, &mut rig.x, log, op, (ext, 0, cap)),
        "read accepted",
    );
    let events = rig.settle();
    let res = take_some(
        events.into_iter().find_map(|ev| match ev {
            Event::Read {
                log: l,
                op: o,
                result,
            } if l == log && o == op => Some(result),
            Event::Ready
            | Event::Failed(_)
            | Event::Closed
            | Event::Poisoned(_)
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
            | Event::Repaired { .. }
            | Event::Opened { .. }
            | Event::Unreadable { .. } => None,
        }),
        "Event::Read",
    );
    let out = match res {
        Ok(size) => {
            let buf = &rig.io.buf(ext.buf())[..size as usize];
            let hdr = &buf[..Plain::HEADER];
            let h_op = Plain::op(hdr);
            let h_log = Plain::log(hdr);
            let h_sum = Plain::sum(hdr);
            let body = buf[Plain::HEADER..size as usize].to_vec();
            Ok((size, h_op, h_log, h_sum, body))
        }
        Err(e) => Err(e),
    };
    release_ext(&mut rig.x, ext);
    out
}

pub(crate) fn opened_logs(events: &[Event]) -> Vec<(Log, Report)> {
    events
        .iter()
        .filter_map(|e| match *e {
            Event::Opened { log, report } => Some((log, report)),
            Event::Ready
            | Event::Failed(_)
            | Event::Closed
            | Event::Poisoned(_)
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
            | Event::Repaired { .. }
            | Event::Unreadable { .. } => None,
        })
        .collect()
}
