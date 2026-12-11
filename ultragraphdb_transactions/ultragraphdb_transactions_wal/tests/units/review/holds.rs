// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The review's findings on a hold resolved by its user: a truncation at
//! a prefix above the entry's `flushed`, where the log's `flushed` and
//! its window must follow the prefix.

use super::super::probe::{TABLE_AT, newest_table};
use super::super::rig::{BLOCK, Rig, opened};
use super::{close, unconfirmed};
use longshore_file::check::must;
use ultragraphdb_transactions_wal::{Event, Policy};

/// The copy of the table block that a barrier did not write last: with it
/// damaged, an opening reads the newest from the other, and holds its
/// logs for the copy it lost.
fn older_table(rig: &Rig) -> u64 {
    let newest = newest_table(rig);
    if newest == TABLE_AT[0] {
        TABLE_AT[1]
    } else {
        TABLE_AT[0]
    }
}

/// R8: a held log with entries above F in its prefix, resolved by a truncation at its prefix.
#[test]
fn r8_a_resolved_hold_with_a_prefix_above_flushed() {
    let (mut rig, log) = unconfirmed();
    // The older copy of the table block does not verify: the newest is
    // read from one copy, and shows op 1 as its target alone.
    let older = older_table(&rig);
    rig.power_loss();
    must(
        rig.io
            .inner_mut()
            .corrupt_medium_bit("/pool", older * u64::from(BLOCK) + 200, 5),
        "a bit",
    );
    let events = rig.open(Policy::Report);
    let (held, report) = opened(&events, log.slot());
    eprintln!("R8 report {report:?}");
    assert!(
        report.held() && report.prefix() == 1 && report.flushed() == 0,
        "{report:?}"
    );
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, held, 1), Ok(()));
    let ev = rig.settle();
    eprintln!(
        "R8 after truncate: {ev:?}; last {:?} flushed {:?}",
        rig.logs.last(held),
        rig.logs.flushed(held)
    );
    for _ in 0..5 {
        rig.turn();
    }
    eprintln!(
        "R8 later: {:?}; last {:?} flushed {:?}",
        rig.events,
        rig.logs.last(held),
        rig.logs.flushed(held)
    );
    let n = rig.io.submitted();
    let ev = close(&mut rig);
    let kinds: Vec<_> = rig.io.since(n).map(|s| s.describe().0).collect();
    eprintln!("R8 close: {ev:?} ops {kinds:?}");
    let next = rig.open(Policy::Report);
    let (_, r) = opened(&next, log.slot());
    eprintln!("R8 next: {r:?}");
    assert_eq!(r.flushed(), 1, "a close confirms: no tail unjudged");
}

/// R14: a hold resolved by a truncation at a prefix a window above F: appends are refused for ever.
#[test]
fn r14_a_resolved_hold_refuses_appends_with_window() {
    let (mut rig, log) = Rig::with_log();
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 2 * BLOCK, fill);
    }
    rig.land_together();
    rig.logs.poll(&mut rig.io, &mut rig.x);
    rig.land_together();
    rig.land_together();
    assert_eq!(rig.logs.flushed(log), Ok(3));
    let older = older_table(&rig);
    rig.power_loss();
    must(
        rig.io
            .inner_mut()
            .corrupt_medium_bit("/pool", older * u64::from(BLOCK) + 200, 5),
        "a bit",
    );
    let events = rig.open(Policy::Report);
    let (held, report) = opened(&events, log.slot());
    eprintln!("R14 report {report:?}");
    assert!(
        report.held() && report.prefix() == 3 && report.flushed() == 0,
        "{report:?}"
    );
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, held, 3), Ok(()));
    let resolved = rig.settle();
    assert!(
        resolved.contains(&Event::Truncated { log: held }),
        "{resolved:?}"
    );
    assert!(
        resolved.contains(&Event::Flushed { log: held, op: 3 }),
        "{resolved:?}"
    );
    // Every append after is taken, each the next op: the window is
    // measured from the `flushed` the truncation left, at the prefix.
    for op in 4..=8 {
        let (extent, spans) = rig.entry(2 * BLOCK, 9);
        let taken = rig.logs.append(&mut rig.io, &mut rig.x, held, &spans);
        let _ = rig.x.release(extent);
        let ev = rig.settle();
        eprintln!(
            "R14 append: {taken:?} events {ev:?} flushed {:?}",
            rig.logs.flushed(held)
        );
        assert_eq!(taken, Ok(op), "append {op} was not taken");
    }
}
