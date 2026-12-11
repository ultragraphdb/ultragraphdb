// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What the independent review of the opening and repair code found, each
//! as the test that reproduced it: a transient read failure at opening,
//! the write-again pass, a hold resolved above its entry's `flushed`, a
//! close under a repair, barrier numbers against a record's `born`, a
//! chunk named twice, an unreadable block next to an intact entry, and
//! the rest. Most are named for the defect they reproduced and assert
//! that it is gone; those renamed since are named for what they assert.
//! They are kept close to how the reviewer wrote them, prints included,
//! which is why the module is excused from the lints of style. By topic:
//! the opening's reads, syncs and events (`opening`); records
//! (`records`); a chunk named twice (`conflicts`); holds resolved by
//! their user (`holds`); repairs (`repairs`).

mod conflicts;
mod holds;
mod opening;
mod records;
mod repairs;
mod unread;

use super::rig::Rig;
use longshore_file::check::must;
use ultragraphdb_transactions_wal::{Event, Log};

fn close(rig: &mut Rig) -> Vec<Event> {
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    rig.settle()
}

/// A log whose op 1 a barrier made durable, with the confirming barrier
/// not yet started: its newest table entry shows op 1 as its target
/// alone.
fn unconfirmed() -> (Rig, Log) {
    unconfirmed_of(100)
}

fn unconfirmed_of(size: u32) -> (Rig, Log) {
    let (mut rig, log) = Rig::with_log();
    let _: u64 = rig.append(log, size, 1);
    rig.land_together();
    rig.logs.poll(&mut rig.io, &mut rig.x);
    rig.land_together();
    rig.land_together();
    assert_eq!(rig.logs.flushed(log), Ok(1));
    (rig, log)
}
