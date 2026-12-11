// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A write of an opening's walk, and of a repair's walk, that fails: the
//! opening fails, and the ready set is poisoned.

use super::super::probe::{CHUNKS, repair_with, rewritten, sum_of, unconfirmed};

use super::super::rig::{Rig, opened};
use super::held_at_two;
use longshore_common::sim::PlacedFault;
use longshore_file::FileError;
use longshore_file::check::{Kind, fail, must};
use ultragraphdb_transactions_wal::WalErrorEnum;
use ultragraphdb_transactions_wal::{Event, Log, Policy, WalError};

/// The operations of an opening, after a power loss, of a log
/// [`unconfirmed`] left, counted from the opening's first: of the first
/// write in place of an entry its walk took (`walk.rs`).
fn walks_first_write() -> u64 {
    let (mut twin, _) = unconfirmed(1, 1);
    twin.power_loss();
    let n = twin.submitted();
    let events = twin.open(Policy::Report);
    assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
    let first = rewritten(&twin, n);
    if first.is_empty() {
        fail(format_args!("the opening wrote no entry again"));
    }
    let at = twin.io.since(n).position(|s| {
        let (kind, _, off) = s.describe();
        kind == Kind::Write && off.is_some_and(|o| o / u64::from(twin.block) == first[0])
    });
    match at {
        Some(at) => at as u64 + 1,
        None => fail(format_args!("no write of block {}", first[0])),
    }
}

/// A write in place of an entry an opening's walk took that fails fails
/// the opening, with the error, and poisons nothing (`open.rs`'s `broke`:
/// done nothing, or poisoning while opening, it would leave the opening
/// waiting for ever or poison a set that is not open). The next opening
/// finds the log as the power loss left it.
#[test]
fn a_failed_write_of_a_walk_fails_the_opening() {
    let at = walks_first_write();
    let (mut rig, log) = unconfirmed(1, 1);
    rig.power_loss();
    let n = rig.submitted();
    rig.io
        .inner_mut()
        .place_disk_fault(n + at, PlacedFault::Fail);
    let failed = rig.open(Policy::Report);
    assert!(
        matches!(
            failed[..],
            [Event::Failed(WalError(WalErrorEnum::File(
                FileError::Io { .. }
            )))]
        ),
        "{failed:?}"
    );
    let events = rig.open(Policy::Report);
    assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
    let (again, report) = opened(&events, log.slot());
    assert_eq!((report.prefix(), report.held()), (2, false), "{report:?}");
    assert_eq!(must(rig.logs.flushed(again), "flushed"), 2);
}

/// Repair op 3 of the log [`held_at_two`] left, as it was sealed.
fn repair_three(rig: &mut Rig, held: Log) {
    let parent = sum_of(rig, held, 2);
    let taken = repair_with(rig, held, (100, 3), 3, parent);
    assert_eq!(taken, Ok(()));
}

/// The operations, after the call that takes the repair [`repair_three`]
/// makes, to the first write in place of the walk that goes on from it.
fn repairs_walk_write() -> u64 {
    let (mut twin, held) = held_at_two();
    repair_three(&mut twin, held);
    let n = twin.submitted();
    let events = twin.settle();
    let repaired = Event::Repaired {
        log: held,
        prefix: 5,
    };
    assert_eq!(events, vec![repaired]);
    // The repair's own write was submitted by the call; the walk's
    // writes of ops 4 and 5 again follow.
    let first = twin.io.since(n).position(|s| {
        let (kind, _, off) = s.describe();
        let block = off.map_or(0, |o| o / u64::from(twin.block));
        kind == Kind::Write && (CHUNKS.0..CHUNKS.1).contains(&block)
    });
    match first {
        Some(k) => k as u64 + 1,
        None => fail(format_args!("the walk wrote nothing again")),
    }
}

/// A write in place of the walk that goes on from a repair on a ready
/// set poisons the set, as any failed write of a ready set does
/// (`open.rs`'s `broke`): it does not fail it as an opening fails.
#[test]
fn a_failed_write_of_a_repairs_walk_poisons_the_set() {
    let walks = repairs_walk_write();
    let (mut rig, held) = held_at_two();
    repair_three(&mut rig, held);
    let n = rig.submitted();
    rig.io
        .inner_mut()
        .place_disk_fault(n + walks, PlacedFault::Fail);
    let events = rig.settle();
    assert!(
        matches!(
            events[..],
            [
                Event::Poisoned(WalError(WalErrorEnum::File(FileError::Io { .. }))),
                ..
            ]
        ),
        "{events:?}"
    );
    assert!(
        !events.iter().any(|e| matches!(e, Event::Failed(_))),
        "{events:?}"
    );
}
