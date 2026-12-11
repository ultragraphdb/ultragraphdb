// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

#![no_main]
//! Opening a pool whose blocks the fuzzer has edited. A pool is made on
//! the simulated disk with two logs and some entries; then blocks of it
//! are changed: a bit flipped, or bytes set and, for the set's own blocks,
//! the checksum made right again, so that what a table entry or a record
//! says is the fuzzer's and is believed as far as its checksum goes.
//! Opening must then end, in `Ready` or `Failed`, without a panic and
//! without reading outside the pool; every entry of a prefix it reports
//! must read back and verify; a log must be held exactly for the reasons
//! its report gives, under the policy the input draws (`Policy::Alone`
//! opening a log held for an unjudged tail alone); and a held log must
//! open when its user truncates it at its prefix, and take an entry.

use libfuzzer_sys::fuzz_target;
use longshore_common::io::extents::{Extent, Extents};
use longshore_common::io::{Completions, Io, Limits, OpenFlags};
use longshore_common::sim::{DiskConfig, Faults, SimIo};
use longshore_file::{Event as FileEvent, FileConfig, FileSizes, Files};
use ultragraphdb_transactions_wal::{
    Event, Format, Log, LogClass, Logs, Plain, PlainBody, Policy, Report, reseal,
};
use ultragraphdb_transactions_wal::{WalConfig, WalSizes};

const BLOCK: u32 = 4096;
const TURNS: u32 = 100_000;

struct Rig {
    io: SimIo,
    logs: Logs<Plain>,
    files: Files,
    x: Extents,
    out: Completions,
    blocks: u64,
}

fn rig() -> Rig {
    let class = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK)).with_chunks(2);
    let sizes = WalSizes::new(8 * u64::from(BLOCK), 4).with_class(class);
    let base = Limits::BASE
        .with_small_buffer_size(1024)
        .with_aligned_buffers(4)
        .with_aligned_buffer_size(16 * BLOCK)
        .with_block_size(BLOCK);
    let (limits, config) = WalConfig::plan(base, sizes).expect("the plan");
    let own = FileSizes::new(1, 2)
        .with_paths(1)
        .with_token_base(config.token_base() + config.tokens());
    let (limits, file_config) = FileConfig::plan(limits, own).expect("the file plan");
    let mut io = SimIo::new(limits, 1, Faults::NONE);
    io.setup_disk(
        DiskConfig::BASE
            .with_max_files(4)
            .with_max_dirs(2)
            .with_max_bytes_per_file(1 << 20)
            .with_max_name_len(32)
            .with_write_log_entries(256)
            .with_write_log_bytes(2 << 20)
            .with_read_error_sectors(8)
            .with_sector_size(BLOCK),
    );
    let mut x = Extents::new(limits.aligned(0), limits.aligned_buffers());
    let logs = Logs::new(config, &limits, &mut x).expect("the set");
    Rig {
        io,
        logs,
        files: Files::new(file_config, &limits),
        x,
        out: Completions::new(64),
        blocks: config.pool_bytes() / u64::from(BLOCK),
    }
}

impl Rig {
    /// Turn until the set and the file set are at rest; the set's events
    /// and the file set's results.
    fn settle(&mut self) -> (Vec<Event>, Option<longshore_file::File>) {
        let (mut events, mut done) = (Vec::new(), None);
        let mut idle = 0;
        for _ in 0..TURNS {
            self.io.tick(false, &mut self.out).expect("tick");
            let mut moved = false;
            while let Some(c) = self.out.pop() {
                moved = true;
                if !self.logs.on_completion(&mut self.io, &mut self.x, c) {
                    let _ = self.files.on_completion(&mut self.io, &mut self.x, c);
                }
            }
            self.logs.poll(&mut self.io, &mut self.x);
            self.files.poll(&mut self.io, &mut self.x);
            while let Some(e) = self.logs.next_event() {
                moved = true;
                events.push(e);
            }
            while let Some(FileEvent::Done { file, result, .. }) = self.files.next_event() {
                moved = true;
                result.expect("an edit of the pool");
                done = file;
            }
            idle = if moved { 0 } else { idle + 1 };
            if idle > 8 {
                return (events, done);
            }
        }
        panic!("the set did not come to rest");
    }

    fn entry(&mut self, size: u32, fill: u8) -> Extent {
        let extent = self.x.take().expect("an extent");
        let len = (size.div_ceil(BLOCK) * BLOCK) as usize;
        let bytes = &mut self.io.buf(extent.buf())[..len];
        bytes.fill(0);
        bytes[64..size as usize].fill(fill);
        bytes[40..44].copy_from_slice(&size.to_le_bytes());
        extent
    }

    fn append(&mut self, log: Log, size: u32, fill: u8) -> bool {
        let extent = self.entry(size, fill);
        let len = size.div_ceil(BLOCK) * BLOCK;
        let spans = [longshore_file::Span::Extent { extent, at: 0, len }];
        let taken = self
            .logs
            .append(&mut self.io, &mut self.x, log, &spans)
            .is_ok();
        let _ = self.x.release(extent);
        taken
    }

    /// Change block `block` of the closed pool as `edit` says.
    fn edit(&mut self, block: u64, edit: &[u8; 5]) {
        let flags = OpenFlags::NONE
            .with_read(true)
            .with_write(true)
            .with_direct(true);
        let _ = self.files.open(&mut self.io, "/pool", flags).expect("open");
        let (_, opened) = self.settle();
        let file = opened.expect("the pool, opened");
        let extent = self.x.take().expect("an extent");
        let range = (extent, 0, BLOCK);
        let off = block * u64::from(BLOCK);
        let _ = self
            .files
            .read_at(&mut self.io, &mut self.x, file, range, off)
            .expect("read");
        let (_, _) = self.settle();
        let at = usize::from(u16::from_le_bytes([edit[1], edit[2]])) % BLOCK as usize;
        let bytes = &mut self.io.buf(extent.buf())[..BLOCK as usize];
        match edit[0] % 3 {
            0 => bytes[at] ^= 1 << (edit[3] & 7),
            1 => bytes[at] = edit[3],
            _ => {
                // A value in a field, and the block's checksum made right.
                bytes[at] = edit[3];
                bytes[(at + 1) % BLOCK as usize] = edit[4];
                reseal(bytes);
            }
        }
        let _ = self
            .files
            .write_at(&mut self.io, &mut self.x, file, range, off)
            .expect("write");
        let (_, _) = self.settle();
        let _ = self.files.sync(&mut self.io, file, true).expect("sync");
        let (_, _) = self.settle();
        let _ = self.files.close(&mut self.io, file).expect("close");
        let (_, _) = self.settle();
        let _ = self.x.release(extent);
    }

    /// Read op `op` of `log`; it must be reported, and verify if good.
    fn read_checked(&mut self, log: Log, op: u64) {
        let extent = self.x.take().expect("an extent");
        let into = (extent, 0, 2 * BLOCK);
        self.logs
            .read(&mut self.io, &mut self.x, log, op, into)
            .expect("a read of the prefix");
        let (events, _) = self.settle();
        let size = events.iter().find_map(|e| match *e {
            Event::Read {
                op: o,
                result: Ok(size),
                ..
            } if o == op => Some(size),
            _ => None,
        });
        let size = size.expect("an entry of a reported prefix reads");
        let bytes = self.io.buf(extent.buf());
        let mut body = PlainBody::default();
        Plain::body_add(&mut body, &bytes[64..size as usize]);
        assert!(Plain::header_holds(&bytes[..64]) && Plain::body_holds(&bytes[..64], &body));
        assert_eq!(Plain::op(&bytes[..64]), op);
        let _ = self.x.release(extent);
    }
}

/// A log is held exactly for the reasons its report names (C7, C13): ops
/// missing, a conflict, its table block, or, under `Policy::Report`
/// alone, an unjudged tail, which `Policy::Alone` truncates and opens.
fn held_for_its_reasons(policy: Policy, report: &Report) {
    let kept = report.missing().is_some() || report.conflict() || report.table_held();
    let tail = report.unjudged().is_some() && policy == Policy::Report;
    assert_eq!(report.held(), kept || tail, "{policy:?}: {report:?}");
}

fuzz_target!(|data: &[u8]| {
    let Some((&[entries, shape], edits)) = data.split_first_chunk::<2>() else {
        return;
    };
    let mut rig = rig();
    rig.logs
        .create(&mut rig.io, &mut rig.x, "/pool")
        .expect("create");
    let (_, _) = rig.settle();
    let a = rig.logs.add(&mut rig.io, &mut rig.x, 0, 7).expect("add");
    let b = rig.logs.add(&mut rig.io, &mut rig.x, 0, 8).expect("add");
    let (_, _) = rig.settle();
    for n in 0..entries % 12 {
        let size = if (shape >> (n % 8)) & 1 == 0 {
            300
        } else {
            2 * BLOCK
        };
        let _ = rig.append(a, size, n + 1);
        let _ = rig.append(b, 100 + u32::from(n) * 600, n + 1);
        let (_, _) = rig.settle();
    }
    if shape & 0x80 != 0 {
        let _ = rig.logs.trim(&mut rig.io, &mut rig.x, a, 2);
        let _ = rig.logs.truncate(&mut rig.io, &mut rig.x, b, 1);
        let (_, _) = rig.settle();
        let _ = rig.append(b, 500, 99);
    }
    rig.logs.close(&mut rig.io, &mut rig.x).expect("close");
    let (closed, _) = rig.settle();
    assert_eq!(closed.last(), Some(&Event::Closed));
    for edit in edits.chunks_exact(7).take(16) {
        let block = u64::from(u16::from_le_bytes([edit[0], edit[1]])) % rig.blocks;
        let edit: &[u8; 5] = edit[2..].try_into().expect("five bytes");
        rig.edit(block, edit);
    }
    // The policy from the first byte's high bit, which `entries % 12`
    // leaves free to take any count with either.
    let policy = if entries & 0x80 != 0 {
        Policy::Alone
    } else {
        Policy::Report
    };
    rig.logs
        .open(&mut rig.io, &mut rig.x, "/pool", policy)
        .expect("open");
    let (events, _) = rig.settle();
    let ended = events.last();
    if matches!(ended, Some(Event::Failed(_))) {
        return;
    }
    assert_eq!(ended, Some(&Event::Ready), "{events:?}");
    for event in &events {
        let Event::Opened { log, report } = *event else {
            continue;
        };
        assert!(report.prefix() + 1 >= report.first());
        held_for_its_reasons(policy, &report);
        for op in report.first()..=report.prefix() {
            rig.read_checked(log, op);
        }
        if report.held() {
            // Its user accepts it as ending at its prefix.
            let cut = rig
                .logs
                .truncate(&mut rig.io, &mut rig.x, log, report.prefix());
            cut.expect("a held log is truncated at its prefix");
            let (resolved, _) = rig.settle();
            assert!(resolved.contains(&Event::Truncated { log }), "{resolved:?}");
        }
        // Open now: it takes an entry, unless its chunks are all in use.
        if rig.append(log, 200, 7) {
            let (after, _) = rig.settle();
            let flushed = after
                .iter()
                .any(|e| matches!(e, Event::Flushed { log: l, .. } if *l == log));
            assert!(flushed, "{after:?}");
        }
    }
    rig.logs.close(&mut rig.io, &mut rig.x).expect("close");
    let (last, _) = rig.settle();
    assert_eq!(last.last(), Some(&Event::Closed), "{last:?}");
});
