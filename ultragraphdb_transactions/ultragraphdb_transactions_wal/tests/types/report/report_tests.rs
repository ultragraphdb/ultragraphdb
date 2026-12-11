// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The tests of what an opening reports of a log (`src/types/report/mod.rs`).

use crate::utils_test::must::must;
use crate::utils_test::probe::{close, fill};
use ultragraphdb_tool_bdd::TestResult;
use ultragraphdb_transactions_wal::{Copies, Policy, TestRig};

/// Bytes of a block of the rig's pool.
const BLOCK: u32 = TestRig::BLOCK;

// From `units/pr83_report.rs`:
// A log held for its table block, as the report shows it once the block
// is whole again (review of pull request 83, `report.rs`).

/// Held for its table block, the reason kept across an opening that reads
/// the block, written again since, from two copies.
#[test]
fn a_log_held_for_its_table_block_says_so_once_the_block_is_whole() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    fill(&mut rig, log, 1)?;
    close(&mut rig)?;
    // Copy 0 of the one table block is the pool's second block.
    must(
        rig.io_mut()
            .inner_mut()
            .corrupt_medium_bit("/pool", u64::from(BLOCK) + 200, 5),
        "a bit",
    )?;
    let events = rig.open(Policy::Report)?;
    let (_, first) = TestRig::opened(&events, log.slot())?;
    assert_eq!(first.table(), Copies::One, "{first:?}");
    assert!(first.held() && first.table_held(), "{first:?}");
    // The opening wrote the lost copy again: the next reads two, and the
    // log is held for the same reason, which only this shows.
    let next = rig.reopen(Policy::Report)?;
    let (_, again) = TestRig::opened(&next, log.slot())?;
    assert_eq!(again.table(), Copies::Two, "{again:?}");
    assert!(again.held(), "{again:?}");
    assert!(!again.conflict(), "{again:?}");
    assert!(again.table_held(), "{again:?}");
    Ok(())
}

/// A log whose table block reads from both copies is not held for it.
#[test]
fn a_log_whole_in_its_table_is_not_held_for_it() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    fill(&mut rig, log, 2)?;
    let events = rig.reopen(Policy::Report)?;
    let (_, report) = TestRig::opened(&events, log.slot())?;
    assert!(!report.held() && !report.table_held(), "{report:?}");
    Ok(())
}
