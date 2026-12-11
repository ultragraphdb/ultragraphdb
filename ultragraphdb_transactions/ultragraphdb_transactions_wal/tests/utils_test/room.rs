// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A set with one log, before the backend is short of room.

use ultragraphdb_tool_bdd::TestResult;
use ultragraphdb_transactions_wal::{Log, TestRig};

/// A set with one log, and how many operations it has submitted.
pub fn ready() -> TestResult<(TestRig, Log, u64)> {
    let (rig, log) = TestRig::with_log()?;
    let from = rig.submitted();
    Ok((rig, log, from))
}
