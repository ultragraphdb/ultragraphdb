// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The tests of a log's entry in the table as bytes (`src/utils/entry.rs`, contract C8).

use crate::utils_test::held::held_at_two;
use crate::utils_test::must::must;
use crate::utils_test::plan::{class, sizes};
use crate::utils_test::probe::{CHUNKS, ENTRY_AT, block_of, chunk_reads, close, closed, fill, flip, forge, newest_table, place_of, written};
use longshore_common::io::Io;
use longshore_file::check::Kind;
use ultragraphdb_tool_bdd::{Context, TestError, TestResult};
use ultragraphdb_transactions_wal::{Event, Format, LogClass, Part, Plain, PlainBody, Policy, TestRig, WalSizes};

// From `units/mutants/opening.rs`:
// What an opening reads, writes and syncs, and in which order.
/// A log whose entries the class bounds at eight, trimmed as it goes so
/// that it holds fewer: its entry in the table is taken by the span from
/// its beginning to its target, not by how high its ops have climbed
/// (`entry.rs`'s `ops_hold`, `t - (b - 1) <= entries`). Closed and
/// opened, it is whole.
#[test]
fn a_trimmed_log_whose_ops_passed_its_bound_opens_whole() -> TestResult {
    let class = LogClass::new(2, 2 * TestRig::BLOCK, 6 * u64::from(TestRig::BLOCK))
        .with_chunks(4)
        .with_entries(8);
    let sizes = WalSizes::new(8 * u64::from(TestRig::BLOCK), 8).with_class(class);
    let mut rig = TestRig::new(sizes)?;
    must(rig.call(|logs, io, x| logs.create(io, x, "/pool")), "create")?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    let log = rig.add(7)?;
    for op in 1..=12u64 {
        assert_eq!(rig.append(log, 100, 1)?, op);
        let _: Vec<Event> = rig.settle()?;
        if op >= 3 {
            must(rig.call(|logs, io, x| logs.trim(io, x, log, op - 2)), "trim")?;
            let _: Vec<Event> = rig.settle()?;
        }
    }
    let events = rig.reopen(Policy::Report)?;
    assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
    let (_, report) = TestRig::opened(&events, log.slot())?;
    assert_eq!((report.first(), report.prefix()), (11, 12), "{report:?}");
    assert!(!report.held(), "{report:?}");
    Ok(())
}
