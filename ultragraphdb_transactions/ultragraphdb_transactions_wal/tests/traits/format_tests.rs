// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The tests of `Format` (`src/traits/format.rs`, contract C3): a format of the user's.

use crate::utils_test::must::must;
use crate::utils_test::probe::fill;
use crate::utils_test::read_back::read;
use crate::utils_test::wide::{Wide, wide_append};
use longshore_common::io::Io;
use longshore_common::io::extents::Extent;
use longshore_file::Span;
use ultragraphdb_tool_bdd::{Context, TestError, TestResult};
use ultragraphdb_transactions_wal::{ConfigError, Event, Extents, Format, Log, LogClass, Logs, Plain, PlainBody, Policy, TestRig, WalConfig, WalSizes};

// From `units/formats.rs`:
// A format of the user's (contract C3, the spec's scenario of that name):
// a 256-byte header whose fields lie at offsets of its own, with
// checksums of 128 bits, through appends, a close and an opening; and
// what `Logs::new` refuses of a format, each with `ConfigError::format()`.
/// Read op `op` of `log`: the bytes of the entry.
fn wide_read(rig: &mut TestRig<Wide>, log: Log, op: u64, size: u32) -> TestResult<Vec<u8>> {
    let Some(extent) = rig.x_mut().take() else {
        return Err(TestError::new(format!("no extent left to read into")))
    };
    let into = (extent, 0, 2 * TestRig::BLOCK);
    must(
        rig.call(|logs, io, x| logs.read(io, x, log, op, into)),
        "read",
    )?;
    let result = Ok(size);
    assert_eq!(rig.settle()?, vec![Event::Read { log, op, result }]);
    let bytes = rig.io_mut().buf(extent.buf())[..size as usize].to_vec();
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    Ok(bytes)
}

#[test]
fn a_format_of_the_users_is_appended_read_and_found_again() -> TestResult {
    let mut rig = TestRig::<Wide>::built(TestRig::limits(), TestRig::sizes(), 3, 512)?;
    must(rig.call(|logs, io, x| logs.create(io, x, "/pool")), "create")?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    let log = rig.add(77)?;
    let mut entries = Vec::new();
    for fill in 1u8..=3 {
        let size = 256 + 1000 * u32::from(fill);
        let (op, sealed) = wide_append(&mut rig, log, size, fill)?;
        assert_eq!(op, u64::from(fill));
        entries.push(sealed);
    }
    rig.drive()?;
    let flushed = [Event::Landed { log, op: 3 }, Event::Flushed { log, op: 3 }];
    assert_eq!(rig.drain(), flushed);
    // Each entry was sealed where the format says, with the one before as
    // its parent, and with checksums no 64 bits hold.
    let mut parent = 0u128;
    for (op, entry) in (1u64..).zip(&entries) {
        assert_eq!((Wide::op(entry), Wide::log(entry)), (op, 77));
        assert_eq!(Wide::parent(entry), parent);
        parent = Wide::sum(entry);
        assert!(parent > u128::from(u64::MAX), "a sum of 128 bits");
    }
    assert_eq!(wide_read(&mut rig, log, 2, 2256)?, entries[1]);
    let events = rig.reopen(Policy::Report)?;
    let (again, report) = TestRig::opened(&events, 0)?;
    assert_eq!((report.prefix(), report.held()), (3, false), "{report:?}");
    for (op, entry) in (1u64..).zip(&entries) {
        let size = u32::try_from(entry.len()).unwrap_or(0);
        assert_eq!(&wide_read(&mut rig, again, op, size)?, entry, "op {op}");
    }
    // The chain goes on from the last sum found.
    let (op, next) = wide_append(&mut rig, again, 300, 4)?;
    assert_eq!((op, Wide::parent(&next)), (4, parent));
    Ok(())
}
