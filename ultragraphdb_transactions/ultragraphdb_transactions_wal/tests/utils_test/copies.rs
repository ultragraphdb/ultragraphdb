// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Damage to one copy of a block beside the chunks, and what an opening of such a pool writes
//! again.

use crate::utils_test::must::must;
use crate::utils_test::probe::{ENTRY_AT, close, closed, fill, flip, forge, newest_table, place_of, written};
use crate::utils_test::review::close;
use longshore_file::check::Kind;
use ultragraphdb_tool_bdd::{Context, TestError, TestResult};
use ultragraphdb_transactions_wal::{Copies, Event, Log, LogClass, Part, Policy, TestRig, WalError, WalSizes};

/// Damage copy `copy` of `part` on the medium: one bit of its body.
pub fn damage(rig: &mut TestRig, part: Part) -> TestResult {
    let block = place_of(rig, part)?;
    flip(rig, block, 100, 3)?;
    Ok(())
}

/// Open the pool, which must open; what it reported, and the blocks it
/// wrote while opening.
pub fn open_noting(rig: &mut TestRig) -> TestResult<(Vec<Event>, Vec<u64>)> {
    let from = rig.submitted();
    let events = rig.open(Policy::Report)?;
    assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
    Ok((events, written(rig, from, Kind::Write)))
}

/// A closed pool whose log holds three ops and was given the record
/// `old`, then `new`: the first set writes copy 1, the second copy 0
/// (C8).
pub fn closed_with_records() -> TestResult<(TestRig, Log)> {
    let (mut rig, log) = TestRig::with_log()?;
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 100, fill)?;
    }
    let _: Vec<Event> = rig.settle()?;
    for area in [&b"old"[..], b"new"] {
        must(
            rig.call(|logs, io, x| logs.set_record(io, x, log, area)),
            "set",
        )?;
        assert_eq!(rig.settle()?, vec![Event::RecordSet { log }]);
    }
    close(&mut rig)?;
    Ok((rig, log))
}
