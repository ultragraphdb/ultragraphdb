// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The size of a record's area (contract C8): what a block leaves beside
//! the record's own 40 bytes and its checksum. A record of exactly that
//! is written whole and found again; one byte more is refused.

use super::rig::{BLOCK, Rig, limits, opened};
use longshore_common::io::Io;
use longshore_file::check::must;
use ultragraphdb_transactions_wal::{
    Copies, Event, Limits, LogClass, Plain, Policy, RefusedError, WalSizes,
};

/// A record that fills its area, every byte of it telling where it lies.
fn full(len: u32) -> Vec<u8> {
    (0..len)
        .map(|i| u8::try_from(i % 251).unwrap_or(0))
        .collect()
}

#[test]
fn a_record_of_the_whole_area_is_kept_across_a_close() {
    let (mut rig, log) = Rig::with_log();
    // 4,096 less 40 of the record's own and 8 of its checksum.
    assert_eq!(BLOCK, 4096);
    assert_eq!(rig.logs.record_max(), 4048);
    assert_eq!(rig.config.record_area(), 4048);
    let area = full(4048);
    assert_eq!(
        rig.logs.set_record(&mut rig.io, &mut rig.x, log, &area),
        Ok(())
    );
    assert_eq!(rig.logs.record(log), Ok(&[][..]), "not durable yet");
    assert_eq!(rig.settle(), vec![Event::RecordSet { log }]);
    assert_eq!(rig.logs.record(log), Ok(&area[..]));
    let over = full(4049);
    let before = rig.submitted();
    assert_eq!(
        rig.logs.set_record(&mut rig.io, &mut rig.x, log, &over),
        Err(RefusedError::too_large())
    );
    assert_eq!(rig.submitted(), before);
    assert_eq!(rig.logs.record(log), Ok(&area[..]));
    let events = rig.reopen(Policy::Report);
    let (again, report) = opened(&events, log.slot());
    assert_eq!(report.record(), Copies::Two, "{report:?}");
    assert_eq!(rig.logs.record(again), Ok(&area[..]));
    // And as the second copy, which the next record is written to.
    let mut next = area;
    next.reverse();
    assert_eq!(
        rig.logs.set_record(&mut rig.io, &mut rig.x, again, &next),
        Ok(())
    );
    assert_eq!(rig.settle(), vec![Event::RecordSet { log: again }]);
    let reopened = rig.reopen(Policy::Report);
    let (last, _) = opened(&reopened, log.slot());
    assert_eq!(rig.logs.record(last), Ok(&next[..]));
}

/// Limits and sizes as the rig's, in blocks of 8,192 bytes.
fn of_8192() -> (Limits, WalSizes) {
    let block = 8192;
    let base = limits()
        .with_buffer_size(4 * block)
        .with_aligned_buffer_size(4 * block)
        .with_block_size(block);
    let class = LogClass::new(2, 2 * block, 6 * u64::from(block)).with_chunks(4);
    let sizes = WalSizes::new(8 * u64::from(block), 8).with_class(class);
    (base, sizes)
}

// The pool's block is the backend's, and need not be 4,096 bytes: a set
// in blocks of 8,192, through a pool's creation, a log, a largest record,
// entries of one block and of two, a close and an opening.
#[test]
fn a_set_runs_in_blocks_of_8192_bytes() {
    let (base, sizes) = of_8192();
    let mut rig = Rig::<Plain>::built(base, sizes, 5, 512);
    assert_eq!(rig.block, 8192);
    // On either side of the eight chunks of eight blocks: a header, the
    // table's one block and two records.
    assert_eq!(rig.config.pool_bytes(), 8192 * (2 + 2 + 4 + 64));
    assert_eq!(rig.logs.record_max(), 8192 - 48);
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    let log = rig.add(7);
    let area = full(8192 - 48);
    assert_eq!(
        rig.logs.set_record(&mut rig.io, &mut rig.x, log, &area),
        Ok(())
    );
    assert_eq!(rig.settle(), vec![Event::RecordSet { log }]);
    // 3,100 to 15,100 bytes: one block, and two.
    for fill in 1u8..=5 {
        let size = 100 + 3000 * u32::from(fill);
        assert_eq!(rig.append(log, size, fill), u64::from(fill));
        let _: Vec<Event> = rig.settle();
    }
    // The largest entry there is, and one byte more.
    assert_eq!(rig.append(log, 2 * 8192, 6), 6);
    let (extent, spans) = rig.entry(2 * 8192, 7);
    let over = 2 * 8192 + 1_u32;
    rig.io.buf(extent.buf())[40..44].copy_from_slice(&over.to_le_bytes());
    assert_eq!(
        rig.logs.append(&mut rig.io, &mut rig.x, log, &spans),
        Err(RefusedError::too_large())
    );
    let _: bool = must(rig.x.release(extent), "release");
    let _: Vec<Event> = rig.settle();
    assert_eq!(rig.logs.flushed(log), Ok(6));
    let events = rig.reopen(Policy::Report);
    let (again, report) = opened(&events, log.slot());
    assert_eq!((report.prefix(), report.held()), (6, false), "{report:?}");
    assert_eq!(rig.logs.record(again), Ok(&area[..]));
    // Each entry reads back verified, the one of two blocks too.
    let (into, _) = rig.entry(100, 0);
    for (op, size) in [(1, 3100), (5, 15_100), (6, 2 * 8192)] {
        let range = (into, 0, 2 * 8192);
        must(
            rig.logs.read(&mut rig.io, &mut rig.x, again, op, range),
            "read",
        );
        let read = Event::Read {
            log: again,
            op,
            result: Ok(size),
        };
        assert_eq!(rig.settle(), vec![read]);
    }
    let _: bool = must(rig.x.release(into), "release");
}
