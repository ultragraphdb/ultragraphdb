// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A model of the coverage run that the campaigns are not: a held log
//! repaired whole. The campaigns never repair, so this one takes the row
//! of a log's life that none of them does, `held.REPAIRED`: a pool whose
//! log holds five entries has one of them damaged on the medium, is
//! opened and finds the log held, and the log is given the lost entry
//! again; the entries beyond it are intact, so the repair reaches the
//! target and the hold ends (contract C7, as `units/repair.rs` has it).

use longshore_common::io::Io;
use longshore_file::check::{fail, must};
use ultragraphdb_transactions_wal::{Event, Format, Log, Plain, Policy, TestRig};

/// Bytes of a block of the rig's pool.
const BLOCK: u32 = TestRig::BLOCK;

/// Entries of the log, ops 1 to `ENTRIES`.
const ENTRIES: u64 = 5;
/// Bytes of each entry.
const SIZE: u32 = 100;

/// For each op from the second to the last, a log that lost it repaired
/// whole, then appended to and found open by a reopening.
pub fn repairs() {
    for lost in 2..=ENTRIES {
        repaired_whole(lost);
    }
}

/// A log that lost op `lost` on the medium, held when it is opened, and
/// repaired with that op as it was sealed.
fn repaired_whole(lost: u64) {
    let (mut rig, log) = damaged(lost);
    let events = must(rig.open(Policy::Report), "open");
    let (held, report) = must(TestRig::opened(&events, log.slot()), "opened");
    assert!(report.held(), "op {lost} lost: {report:?}");
    assert_eq!(report.prefix(), lost - 1, "op {lost} lost: {report:?}");
    let parent = sum_of(&mut rig, held, lost - 1);
    let fill = u8::try_from(lost).unwrap_or(0);
    let (extent, same) = must(rig.sealed(SIZE, fill, lost, parent), "a sealed entry");
    must(
        rig.call(|logs, io, x| logs.repair(io, x, held, &same)),
        "repair",
    );
    let _: bool = must(rig.x_mut().release(extent), "release");
    let repaired = Event::Repaired {
        log: held,
        prefix: ENTRIES,
    };
    assert_eq!(
        must(rig.settle(), "settle"),
        vec![repaired],
        "op {lost} lost"
    );
    // Whole: it takes an append again, and a reopening finds it open.
    assert_eq!(must(rig.append(held, SIZE, 6), "append"), ENTRIES + 1);
    let _: Vec<Event> = must(rig.settle(), "settle");
    let again = must(rig.reopen(Policy::Report), "reopen");
    let (_, whole) = must(TestRig::opened(&again, log.slot()), "opened");
    assert_eq!((whole.prefix(), whole.held()), (ENTRIES + 1, false));
}

/// A pool whose log holds ops 1 to [`ENTRIES`], each filled with its op,
/// closed; op `lost` then damaged on the medium.
fn damaged(lost: u64) -> (TestRig, Log) {
    let (mut rig, log) = must(TestRig::with_log(), "a set with a log");
    for fill in 1..=ENTRIES {
        let _: u64 = must(
            rig.append(log, SIZE, u8::try_from(fill).unwrap_or(0)),
            "append",
        );
    }
    let _: Vec<Event> = must(rig.settle(), "settle");
    must(rig.call(|logs, io, x| logs.close(io, x)), "close");
    let _: Vec<Event> = must(rig.settle(), "settle");
    // The log's first chunk is the pool's first; an entry a block.
    let at = (4 + lost - 1) * u64::from(BLOCK) + 90;
    must(
        rig.io_mut().inner_mut().corrupt_medium_bit("/pool", at, 2),
        "a bit",
    );
    (rig, log)
}

/// The `sum` of op `op` of `log`, read from the pool: the parent of the
/// op after it.
fn sum_of(rig: &mut TestRig, log: Log, op: u64) -> u128 {
    let Some(extent) = rig.x_mut().take() else {
        fail(format_args!("no extent left to read into"));
    };
    must(
        rig.call(|logs, io, x| logs.read(io, x, log, op, (extent, 0, BLOCK))),
        "read",
    );
    let events = must(rig.settle(), "settle");
    assert!(
        matches!(events[..], [Event::Read { result: Ok(_), .. }]),
        "{events:?}"
    );
    let sum = Plain::sum(&rig.io_mut().buf(extent.buf())[..64]);
    let _: bool = must(rig.x_mut().release(extent), "release");
    sum
}
