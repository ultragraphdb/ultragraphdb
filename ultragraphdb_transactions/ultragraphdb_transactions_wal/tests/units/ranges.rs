// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The ops a change of a log's entry takes (contract C10), each at its
//! ends: below, at and above them. A number outside is refused with
//! `Range`, nothing submitted and the log as it was (C12); one inside is
//! taken, reported once, and the log is then as C10 says, here and at the
//! next opening.

use super::probe::fill;
use super::rig::{Rig, of_log, opened};
use ultragraphdb_transactions_wal::{Event, Log, Policy, RefusedError};

/// A log of ops 1 to 6 of 100 bytes, each flushed, trimmed through op 2:
/// its beginning is op 3, and its last and its `flushed` op 6.
fn trimmed() -> (Rig, Log) {
    let (mut rig, log) = Rig::with_log();
    fill(&mut rig, log, 6);
    assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, log, 2), Ok(()));
    assert_eq!(rig.settle(), [Event::Trimmed { log }]);
    assert_eq!(ends(&rig, log), (3, 6, 6));
    (rig, log)
}

/// The log's beginning, last op and `flushed`.
fn ends(rig: &Rig, log: Log) -> (u64, u64, u64) {
    let of = |r: Result<u64, RefusedError>| r.unwrap_or(u64::MAX);
    (
        of(rig.logs.beginning(log)),
        of(rig.logs.last(log)),
        of(rig.logs.flushed(log)),
    )
}

/// `call` refused with `Range`: nothing submitted, the log as it was, and
/// no change of it reported.
fn out_of_range(
    rig: &mut Rig,
    log: Log,
    what: u64,
    call: impl FnOnce(&mut Rig) -> Result<(), RefusedError>,
) {
    let (before, was) = (rig.submitted(), ends(rig, log));
    assert_eq!(call(rig), Err(RefusedError::range()), "{what}");
    assert_eq!(rig.submitted(), before, "{what}: nothing submitted");
    assert_eq!(ends(rig, log), was, "{what}");
    let changes = [
        Event::Truncated { log },
        Event::Trimmed { log },
        Event::Reset { log },
    ];
    let events = rig.settle();
    let changed = events.iter().any(|e| changes.contains(e));
    assert!(!changed, "{what}: {events:?}");
}

// C10: `truncate(log, after)` for `after` from the op before the
// beginning to the last. The log ends at `after`, its `flushed` lowered
// to it, and an opening finds it so.
#[test]
fn a_truncation_takes_the_op_before_the_beginning_to_the_last() {
    // Taken: the op before the beginning (the log left empty), the
    // beginning (one entry), one inside, the last (nothing cut). RefusedError:
    // below the op before the beginning, above the last, the highest.
    let taken = [2, 3, 5, 6];
    for after in [0, 1, 2, 3, 5, 6, 7, u64::MAX] {
        let (mut rig, log) = trimmed();
        if !taken.contains(&after) {
            out_of_range(&mut rig, log, after, |r| {
                r.logs.truncate(&mut r.io, &mut r.x, log, after)
            });
            continue;
        }
        let truncated = rig.logs.truncate(&mut rig.io, &mut rig.x, log, after);
        assert_eq!(truncated, Ok(()), "after {after}");
        assert_eq!(rig.settle(), [Event::Truncated { log }], "after {after}");
        assert_eq!(ends(&rig, log), (3, after, after), "after {after}");
        let events = rig.reopen(Policy::Report);
        let (again, report) = opened(&events, log.slot());
        let found = (report.first(), report.prefix(), report.held());
        assert_eq!(found, (3, after, false), "after {after}: {report:?}");
        // Appends go on from the op after.
        assert_eq!(rig.append(again, 100, 9), after + 1, "after {after}");
    }
}

// C10: `trim(log, through)` for `through` from the beginning to the
// log's `flushed`, and not to an op landed and not yet flushed.
#[test]
fn a_trim_takes_the_beginning_to_flushed() {
    // Taken: the beginning, one inside, `flushed` with an op after it.
    // RefusedError: the op before the beginning, the op landed above
    // `flushed`, the highest.
    let taken = [3, 4, 6];
    for through in [2, 3, 4, 6, 7, u64::MAX] {
        let (mut rig, log) = trimmed();
        // Op 7 lands; no barrier has run since.
        assert_eq!(rig.append(log, 100, 7), 7);
        rig.land_together();
        assert_eq!(ends(&rig, log), (3, 7, 6), "through {through}");
        if !taken.contains(&through) {
            out_of_range(&mut rig, log, through, |r| {
                r.logs.trim(&mut r.io, &mut r.x, log, through)
            });
            continue;
        }
        let trim = rig.logs.trim(&mut rig.io, &mut rig.x, log, through);
        assert_eq!(trim, Ok(()), "through {through}");
        let events = rig.settle();
        let own = [
            Event::Landed { log, op: 7 },
            Event::Flushed { log, op: 7 },
            Event::Trimmed { log },
        ];
        assert_eq!(of_log(&events, log), own, "through {through}");
        assert_eq!(ends(&rig, log), (through + 1, 7, 7), "through {through}");
        let reopened = rig.reopen(Policy::Report);
        let (_, report) = opened(&reopened, log.slot());
        let found = (report.first(), report.prefix(), report.held());
        assert_eq!(found, (through + 1, 7, false), "through {through}");
    }
}

// C10: `reset(log, after, parent)` for `after` at or above the last op,
// with an op left after it: the last op is never the highest number.
#[test]
fn a_reset_takes_the_last_op_and_above() {
    // Taken: the last, one above, the highest that leaves an op after
    // the next. RefusedError: below the last, and the two highest.
    let top = u64::MAX;
    let taken = [6, 7, top - 2];
    for after in [5, 6, 7, top - 2, top - 1, top] {
        let (mut rig, log) = trimmed();
        if !taken.contains(&after) {
            out_of_range(&mut rig, log, after, |r| {
                r.logs.reset(&mut r.io, &mut r.x, log, after, 0)
            });
            continue;
        }
        let reset = rig.logs.reset(&mut rig.io, &mut rig.x, log, after, 0);
        assert_eq!(reset, Ok(()), "after {after}");
        assert_eq!(rig.settle(), [Event::Reset { log }], "after {after}");
        assert_eq!(ends(&rig, log), (after + 1, after, after), "after {after}");
        let events = rig.reopen(Policy::Report);
        let (again, report) = opened(&events, log.slot());
        let found = (report.first(), report.prefix(), report.target());
        assert_eq!(
            found,
            (after + 1, after, after),
            "after {after}: {report:?}"
        );
        assert!(!report.held(), "after {after}: {report:?}");
        assert_eq!(rig.append(again, 100, 9), after + 1, "after {after}");
    }
}
