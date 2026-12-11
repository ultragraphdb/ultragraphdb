// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A poisoned set (contract C11, C12, the set's state table): every call
//! but `close` and `read` is refused with `Poisoned`, nothing submitted;
//! `create` and `open` with `NotOpen`, since the set has a pool; a read of
//! an entry whose write had completed is taken and reports as ever; and a
//! loss of power returns the set to empty, from which the pool opens with
//! what was durable.

use super::probe::{fill, repair_with, sum_of};

use super::rig::{BLOCK, Rig, opened};
use longshore_common::sim::DiskFaults;
use longshore_file::FileError;
use longshore_file::check::must;
use ultragraphdb_transactions_wal::WalErrorEnum;
use ultragraphdb_transactions_wal::{Event, Log, Policy, RefusedError, WalError};

/// A set of two logs, the first with op 1 flushed, poisoned by the failed
/// sync of the barrier for its op 2; every event taken.
fn poisoned() -> (Rig, Log, Log) {
    let (mut rig, log) = Rig::with_log();
    let other = rig.add(8);
    fill(&mut rig, log, 1);
    let always = DiskFaults::NONE.with_sync_fail(1_000_000);
    rig.io.inner_mut().set_disk_faults(always);
    assert_eq!(rig.append(log, 100, 2), 2);
    let events = rig.settle();
    assert!(
        matches!(
            events[..],
            [
                Event::Landed { op: 2, .. },
                Event::Poisoned(WalError(WalErrorEnum::File(FileError::SyncFailed { .. }))),
                Event::Dropped { log: dropped },
            ] if dropped == log
        ),
        "{events:?}"
    );
    rig.io.inner_mut().set_disk_faults(DiskFaults::NONE);
    (rig, log, other)
}

/// A call to the set, by name.
type Call = fn(&mut Rig, Log) -> Result<(), RefusedError>;

#[test]
fn a_poisoned_set_refuses_every_call_but_close_and_read() {
    let (mut rig, log, other) = poisoned();
    let parent = sum_of(&mut rig, log, 1);
    let calls: [(&str, Call); 8] = [
        ("append", |r, l| r.append_ok(l)),
        ("append_sealed", |r, l| r.sealed_ok(l)),
        ("set_record", |r, l| {
            r.logs.set_record(&mut r.io, &mut r.x, l, b"x")
        }),
        ("truncate", |r, l| {
            r.logs.truncate(&mut r.io, &mut r.x, l, 1)
        }),
        ("trim", |r, l| r.logs.trim(&mut r.io, &mut r.x, l, 1)),
        ("reset", |r, l| r.logs.reset(&mut r.io, &mut r.x, l, 5, 0)),
        ("remove", |r, l| r.logs.remove(&mut r.io, &mut r.x, l)),
        ("add", |r, _| {
            r.logs.add(&mut r.io, &mut r.x, 0, 9).map(|_| ())
        }),
    ];
    for (what, call) in calls {
        for each in [log, other] {
            let before = rig.submitted();
            assert_eq!(
                call(&mut rig, each),
                Err(RefusedError::poisoned()),
                "{what}"
            );
            assert_eq!(rig.submitted(), before, "{what}: nothing submitted");
        }
    }
    let repair = repair_with(&mut rig, log, (100, 2), 2, parent);
    assert_eq!(repair, Err(RefusedError::poisoned()), "repair");
    let busy = Err(RefusedError::not_open());
    assert_eq!(rig.logs.create(&mut rig.io, &mut rig.x, "/other"), busy);
    let open = rig
        .logs
        .open(&mut rig.io, &mut rig.x, "/pool", Policy::Report);
    assert_eq!(open, busy);
    // A read of op 2, whose write completed, is taken.
    let (into, _) = rig.entry(100, 0);
    let range = (into, 0, BLOCK);
    assert_eq!(
        rig.logs.read(&mut rig.io, &mut rig.x, log, 2, range),
        Ok(())
    );
    let read = Event::Read {
        log,
        op: 2,
        result: Ok(100),
    };
    assert_eq!(rig.settle(), [read]);
    let _: bool = must(rig.x.release(into), "release");
    assert_eq!(rig.settle(), [], "nothing more is reported");
    assert_eq!(rig.logs.flushed(log), Ok(1), "nothing flushed (W8)");
    assert_eq!(rig.logs.close(&mut rig.io, &mut rig.x), Ok(()));
    assert_eq!(rig.settle(), [Event::Closed]);
    // Closed, the set opens the pool again. The barrier wrote the table
    // block with op 2 as its target and op 1 flushed before its sync
    // failed; op 2 is read whole, written again and synced: the log is
    // open through it (C7, C11).
    found_whole(&mut rig, log, other);
}

/// The pool of [`poisoned`] opened again: the first log with op 1 shown
/// flushed and op 2 its target, found whole; the second empty.
fn found_whole(rig: &mut Rig, log: Log, other: Log) {
    let events = rig.open(Policy::Report);
    assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
    let (again, report) = opened(&events, log.slot());
    let ends = (report.flushed(), report.target(), report.prefix());
    assert_eq!(ends, (1, 2, 2), "{report:?}");
    assert!(!report.held(), "{report:?}");
    let (_, beside) = opened(&events, other.slot());
    assert_eq!((beside.prefix(), beside.held()), (0, false), "{beside:?}");
    assert_eq!(rig.append(again, 100, 9), 3);
}

// The state table: `lost` returns any state to empty, a poisoned one too,
// reporting nothing; the pool then opens. The process ends: what it
// wrote stays, synced or not.
#[test]
fn a_poisoned_set_whose_process_ends_is_empty_and_opens_again() {
    let (mut rig, log, other) = poisoned();
    rig.io.inner_mut().process_exit();
    rig.io.lost();
    rig.logs.lost(&mut rig.x);
    assert_eq!(rig.settle(), []);
    let not_open = Err(RefusedError::not_open());
    assert_eq!(rig.logs.close(&mut rig.io, &mut rig.x), not_open);
    assert_eq!(rig.logs.flushed(log), Err(RefusedError::stale()));
    found_whole(&mut rig, log, other);
}

impl Rig {
    /// Append an entry of 100 bytes to `log`, giving back its extent.
    fn append_ok(&mut self, log: Log) -> Result<(), RefusedError> {
        let (extent, spans) = self.entry(100, 3);
        let taken = self.logs.append(&mut self.io, &mut self.x, log, &spans);
        let _: bool = must(self.x.release(extent), "release");
        taken.map(|_| ())
    }

    /// Append an entry sealed as op 3 of the log of identity 7.
    fn sealed_ok(&mut self, log: Log) -> Result<(), RefusedError> {
        let (extent, spans) = self.sealed(100, 3, 3, 0);
        let taken = self
            .logs
            .append_sealed(&mut self.io, &mut self.x, log, &spans);
        let _: bool = must(self.x.release(extent), "release");
        taken.map(|_| ())
    }
}
