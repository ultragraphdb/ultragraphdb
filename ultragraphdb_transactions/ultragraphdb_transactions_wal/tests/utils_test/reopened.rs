// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What an opening reports of a log, its pool closed first.

use ultragraphdb_tool_bdd::TestResult;
use ultragraphdb_transactions_wal::{Log, Policy, Report, TestRig};

/// What an opening reports of the log in `log`'s slot, the pool closed
/// first.
pub fn reopened(rig: &mut TestRig, log: Log) -> TestResult<(Log, Report)> {
    let events = rig.reopen(Policy::Report)?;
    Ok(TestRig::opened(&events, log.slot())?)
}
