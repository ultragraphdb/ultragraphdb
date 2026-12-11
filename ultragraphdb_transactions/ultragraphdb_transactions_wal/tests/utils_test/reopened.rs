// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What an opening reports of a log, its pool closed first.

use crate::utils_test::must::must;
use crate::utils_test::probe::{CHUNKS, fill, written};
use longshore_file::check::Kind;
use ultragraphdb_tool_bdd::{Context, TestError, TestResult};
use ultragraphdb_transactions_wal::{Copies, Event, Log, LogClass, Policy, RefusedError, Report, TestRig, WalSizes};

/// What an opening reports of the log in `log`'s slot, the pool closed
/// first.
pub fn reopened(rig: &mut TestRig, log: Log) -> TestResult<(Log, Report)> {
    let events = rig.reopen(Policy::Report)?;
    Ok(TestRig::opened(&events, log.slot())?)
}
