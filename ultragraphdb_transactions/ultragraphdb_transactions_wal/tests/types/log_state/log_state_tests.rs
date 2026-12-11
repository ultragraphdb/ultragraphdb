// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The tests of a log in memory (`src/types/log_state/mod.rs`): what its entries earned is reported
//! before the change that empties it (C5, C12, W7).

use crate::utils_test::probe::fill;
use ultragraphdb_tool_bdd::{Context, TestError, TestResult};
use ultragraphdb_transactions_wal::{Event, Log, TestRig};

// From `units/earned.rs`:
// Events earned before a change are reported after it (C5, C12, W7): a
// trim, a reset or a removal that empties a log reports what its entries
// earned first, every op exactly once, and nothing of an op the log never
// held.
/// The ops of every `Landed` and `Flushed` of `log` in `events`, in order.
fn told(events: &[Event], log: Log) -> (Vec<u64>, Vec<u64>) {
    let (mut landed, mut flushed) = (Vec::new(), Vec::new());
    for e in events {
        if let Event::Landed { log: l, op } = *e
            && l == log
        {
            landed.push(op);
        }
        if let Event::Flushed { log: l, op } = *e
            && l == log
        {
            flushed.push(op);
        }
    }
    (landed, flushed)
}

/// Append `count` entries and let them land and flush, taking no event.
fn earned(count: u64) -> TestResult<(TestRig, Log)> {
    let (mut rig, log) = TestRig::with_log()?;
    for fill in 1..=count {
        let _: u64 = rig.append(log, 100, fill as u8)?;
    }
    rig.drive()?;
    Ok((rig, log))
}

/// What `events` says of `log`: `Landed` and `Flushed` of `last` once
/// each, both before the change's own event `change`.
fn reported_before(events: &[Event], log: Log, last: u64, change: &Event) -> TestResult {
    let (landed, flushed) = told(events, log);
    assert_eq!(landed, vec![last], "one Landed, of the last op: {events:?}");
    assert_eq!(
        flushed,
        vec![last],
        "one Flushed, of the last op: {events:?}"
    );
    let at = |want: &dyn Fn(&Event) -> bool| events.iter().position(want);
    let change_at = at(&|e| e == change);
    let landed_at = at(&|e| matches!(e, Event::Landed { .. }));
    let flushed_at = at(&|e| matches!(e, Event::Flushed { .. }));
    assert!(change_at.is_some(), "{change:?} reported: {events:?}");
    assert!(
        landed_at < change_at && flushed_at < change_at,
        "{events:?}"
    );
    Ok(())
}

#[test]
fn a_trim_through_the_last_op_reports_what_it_earned() -> TestResult {
    let (mut rig, log) = earned(3)?;
    assert_eq!(rig.call(|logs, io, x| logs.trim(io, x, log, 3)), Ok(()));
    let events = rig.settle()?;
    reported_before(&events, log, 3, &Event::Trimmed { log })?;
    Ok(())
}

#[test]
fn a_reset_reports_what_the_entries_before_it_earned() -> TestResult {
    let (mut rig, log) = earned(2)?;
    assert_eq!(rig.call(|logs, io, x| logs.reset(io, x, log, 5, 0)), Ok(()));
    let events = rig.settle()?;
    reported_before(&events, log, 2, &Event::Reset { log })?;
    // The log goes on after 5, and its next op is told as its own.
    let op = rig.append(log, 100, 9)?;
    assert_eq!(op, 6);
    let (landed, flushed) = told(&rig.settle()?, log);
    assert_eq!((landed, flushed), (vec![6], vec![6]));
    Ok(())
}

#[test]
fn a_removal_reports_what_its_entries_earned() -> TestResult {
    let (mut rig, log) = earned(2)?;
    assert_eq!(rig.call(|logs, io, x| logs.remove(io, x, log)), Ok(()));
    let events = rig.settle()?;
    reported_before(&events, log, 2, &Event::Removed { log })?;
    Ok(())
}

#[test]
fn a_truncation_below_the_beginning_reports_no_op_it_never_held() -> TestResult {
    let (mut rig, log) = earned(4)?;
    // Told of ops 1 to 4; then the log begins after 2.
    assert_eq!(told(&rig.settle()?, log), (vec![4], vec![4]));
    assert_eq!(rig.call(|logs, io, x| logs.trim(io, x, log, 2)), Ok(()));
    let _: Vec<Event> = rig.settle()?;
    let _: u64 = rig.append(log, 100, 5)?;
    rig.drive()?;
    // Emptied to before its beginning, with op 5 landed and flushed and
    // not yet told: op 5 is truncated away, ops 3 and 4 were told, and
    // ops 1 and 2 were trimmed. Nothing of any of them is reported again.
    assert_eq!(rig.call(|logs, io, x| logs.truncate(io, x, log, 2)), Ok(()));
    let events = rig.settle()?;
    let (landed, flushed) = told(&events, log);
    assert!(landed.is_empty() && flushed.is_empty(), "{events:?}");
    assert!(events.contains(&Event::Truncated { log }), "{events:?}");
    Ok(())
}
