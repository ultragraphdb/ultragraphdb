// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! An entry read back, with what the read reported.

use crate::utils_test::must::must;
use longshore_common::io::Io;
use longshore_common::sim::DiskFaults;
use longshore_file::FileError;
use ultragraphdb_tool_bdd::{Context, TestError, TestResult};
use ultragraphdb_transactions_wal::{Event, Extents, Log, RefusedError, TestRig, WalError, WalErrorEnum};

/// Read op `op` of `log` and give what the read reports, and the bytes.
pub fn read(rig: &mut TestRig, log: Log, op: u64) -> TestResult<(Result<u32, WalError>, Vec<u8>)> {
    let extent = match Extents::take(rig.x_mut()) {
        Some(e) => e,
        None => return Err(TestError::new(format!("no extent left to read into"))),
    };
    let into = (extent, 0, 2 * TestRig::BLOCK);
    must(
        rig.call(|logs, io, x| logs.read(io, x, log, op, into)),
        "read",
    )?;
    let events = rig.settle()?;
    let result = events.iter().find_map(|e| {
        if let Event::Read {
            log: l,
            op: o,
            result,
        } = *e
        {
            (l == log && o == op).then_some(result)
        } else {
            None
        }
    });
    let bytes = rig.io_mut().buf(extent.buf())[..(2 * TestRig::BLOCK) as usize].to_vec();
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    Ok(match result {
        Some(result) => (result, bytes),
        None => return Err(TestError::new(format!("no read reported in {events:?}"))),
    })
}
