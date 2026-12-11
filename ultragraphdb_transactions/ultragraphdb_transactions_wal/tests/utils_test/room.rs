// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A set with one log, before the backend is short of room.

use crate::utils_test::must::must;
use crate::utils_test::probe::try_append;
use longshore_file::check::Kind;
use ultragraphdb_tool_bdd::{Context, TestError, TestResult};
use ultragraphdb_transactions_wal::{Event, Log, LogClass, Policy, RefusedError, TestRig, WalSizes};

/// A set with one log, and how many operations it has submitted.
pub fn ready() -> TestResult<(TestRig, Log, u64)> {
    let (rig, log) = TestRig::with_log()?;
    let from = rig.submitted();
    Ok((rig, log, from))
}
