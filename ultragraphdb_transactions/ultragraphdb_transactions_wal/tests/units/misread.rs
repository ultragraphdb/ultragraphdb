// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Reads the disk takes from the wrong place and reports done (W11):
//! bytes that were written and that verify by themselves, but are not
//! what lies where the set asked. An entry is known by its op, its
//! parent and its log's identity, and a block of the table by its place,
//! so neither is taken for another.

use super::probe::{close, closed, fill};
use super::rig::{BLOCK, Rig, opened, sizes};
use longshore_common::io::Io;
use longshore_common::sim::PlacedFault;
use longshore_file::check::{Kind, must};
use ultragraphdb_transactions_wal::raw::{Part, part_at};
use ultragraphdb_transactions_wal::{Event, Policy, WalError};

/// A pool on a disk whose sector is the pool's block, so that a read
/// taken from elsewhere often brings exactly another entry; its log
/// holds ops 1 to 6, each in a block of its own.
fn six_entries(seed: u64) -> (Rig, ultragraphdb_transactions_wal::Log) {
    let mut rig = Rig::on_disk(sizes(), seed, BLOCK);
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    let log = rig.add(7);
    fill(&mut rig, log, 6);
    (rig, log)
}

// W11: no entry is returned that is not the one asked for.
#[test]
fn a_read_taken_from_elsewhere_is_never_another_entry() {
    let mut others = 0;
    for seed in 1..=40 {
        let (mut rig, log) = six_entries(seed);
        let (extent, _) = rig.entry(100, 0);
        let into = (extent, 0, BLOCK);
        for op in 1..=6u64 {
            let next = rig.submitted();
            rig.io
                .inner_mut()
                .place_disk_fault(next + 1, PlacedFault::MisdirectedRead);
            let noted = rig.io.inner().misdirected_read_count();
            assert_eq!(
                rig.logs.read(&mut rig.io, &mut rig.x, log, op, into),
                Ok(())
            );
            let corrupt = Event::Read {
                log,
                op,
                result: Err(WalError::Corrupt { op }),
            };
            assert_eq!(rig.settle(), vec![corrupt], "seed {seed}, op {op}");
            // Where it was taken from: a block of the log's chunk holds
            // another of its entries, whole and verifying.
            let (from, _) = rig.io.inner().misdirected_read(noted).unwrap_or((0, 0));
            let block = from / u64::from(BLOCK);
            let chunk = part_at(&rig.config, block) == Some(Part::Chunk(0));
            others += u32::from(chunk && from % u64::from(BLOCK) == 0);
            // The entry itself is unharmed: read again, it is there.
            assert_eq!(
                rig.logs.read(&mut rig.io, &mut rig.x, log, op, into),
                Ok(())
            );
            let read = rig.settle();
            assert!(
                matches!(
                    read[..],
                    [Event::Read {
                        result: Ok(100),
                        ..
                    }]
                ),
                "seed {seed}, op {op}: {read:?}"
            );
            assert_eq!(rig.io.buf(extent.buf())[64], u8::try_from(op).unwrap_or(0));
        }
        let _: bool = must(rig.x.release(extent), "release");
    }
    assert!(others > 20, "another entry was brought {others} times");
}

// C7, W11: a place that does not verify is read again before it is
// judged, so one read taken from elsewhere costs an opening nothing.
#[test]
fn one_read_taken_from_elsewhere_costs_an_opening_nothing() {
    let (mut rig, log) = closed(6);
    let from = rig.submitted();
    let clean = rig.open(Policy::Report);
    let (_, whole) = opened(&clean, log.slot());
    assert!(!whole.held(), "{whole:?}");
    let kinds: Vec<Kind> = rig.io.since(from).map(|op| op.describe().0).collect();
    close(&mut rig);
    let reads = kinds.iter().filter(|&&k| k == Kind::Read).count();
    assert!(reads >= 8, "{kinds:?}");
    for (at, _) in kinds.iter().enumerate().filter(|(_, k)| **k == Kind::Read) {
        let next = rig.submitted();
        let misread = rig.io.inner_mut().disk_fault_counters().misdirected_read();
        rig.io
            .inner_mut()
            .place_disk_fault(next + 1 + at as u64, PlacedFault::MisdirectedRead);
        let events = rig.open(Policy::Report);
        // The fault fell on that read, and took it from elsewhere.
        let faulted = rig.io.at(next + at as u64).map(|s| s.describe().0);
        assert_eq!(faulted, Some(Kind::Read), "read {at}");
        let now = rig.io.inner_mut().disk_fault_counters().misdirected_read();
        assert_eq!(now, misread + 1, "read {at}");
        assert_eq!(events.last(), Some(&Event::Ready), "read {at}: {events:?}");
        let (_, report) = opened(&events, log.slot());
        assert_eq!(
            report, whole,
            "read {at} of the opening taken from elsewhere"
        );
        close(&mut rig);
    }
}
