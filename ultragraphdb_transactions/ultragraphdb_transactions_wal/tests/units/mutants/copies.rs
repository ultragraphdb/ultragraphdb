// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Which copy of a block an opening takes when both verify with one
//! number, as creating leaves them (`copies.rs`): copy 0, whichever copy
//! was read first. Opening writes the copy it took again, in place, so
//! the place it writes says which it took.

use super::super::probe::{place_of, written};
use super::super::rig::{Rig, sizes};
use longshore_common::sim::PlacedFault;
use longshore_file::check::{Kind, must};
use ultragraphdb_transactions_wal::raw::Part;
use ultragraphdb_transactions_wal::{Event, Policy};

/// A pool just made, with no log and no barrier since: every block
/// beside the chunks has two copies of one number. Opened after a power
/// loss with the `fail`-th operation of the opening failed, if any; the
/// blocks it wrote.
fn fresh_opened(fail: Option<u64>) -> (Rig, Vec<u64>) {
    let mut rig = Rig::new(sizes());
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    rig.power_loss();
    let n = rig.submitted();
    if let Some(at) = fail {
        rig.io
            .inner_mut()
            .place_disk_fault(n + at, PlacedFault::Fail);
    }
    let events = rig.open(Policy::Report);
    assert_eq!(events.last(), Some(&Event::Ready), "{events:?}");
    if let Some(at) = fail {
        assert_eq!(rig.io.inner().disk_fault_counters().placed_fail(), 1);
        let failed = rig.io.at(n + at - 1).map(|s| s.describe());
        let block = failed
            .and_then(|(_, _, off)| off)
            .map(|o| o / u64::from(rig.block));
        let parts = [
            Part::Table(0, 0),
            Part::Table(1, 0),
            Part::Record(0, 0),
            Part::Record(1, 0),
        ]
        .map(|p| place_of(&rig, p));
        assert!(block.is_some_and(|b| parts.contains(&b)), "{failed:?}");
    }
    let wrote = written(&rig, n, Kind::Write);
    (rig, wrote)
}

/// Of a table block, and of a record, whose copies have one number, copy
/// 0 is taken, whichever copy's read was failed and read again after the
/// other's. The opening writes copy 0 again and not copy 1.
#[test]
fn of_two_copies_with_one_number_copy_0_is_taken() {
    // The opening's operations: the file, the header's two copies, the
    // table block's two, then the records' (slot 0's copy 0 first).
    let cases = [
        (None, "in order"),
        (Some(4), "the table's copy 0 read again"),
        (Some(5), "the table's copy 1 read again"),
        (Some(6), "slot 0's record's copy 0 read again"),
        (Some(7), "slot 0's record's copy 1 read again"),
    ];
    for (fail, what) in cases {
        let (rig, wrote) = fresh_opened(fail);
        for part in [Part::Table(0, 0), Part::Record(0, 0)] {
            let at = place_of(&rig, part);
            assert!(wrote.contains(&at), "{what}: {part:?} at {at}: {wrote:?}");
        }
        for part in [Part::Table(1, 0), Part::Record(1, 0)] {
            let at = place_of(&rig, part);
            assert!(!wrote.contains(&at), "{what}: {part:?} at {at}: {wrote:?}");
        }
    }
}
