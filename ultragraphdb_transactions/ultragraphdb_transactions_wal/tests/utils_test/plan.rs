// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Sizes and limits the plan is asked about, and why it refuses them.

use crate::utils_test::must::must;
use longshore_common::sim::{Faults, SimIo};
use ultragraphdb_tool_bdd::{Context, TestError, TestResult};
use ultragraphdb_transactions_wal::{ConfigError, Extents, Limits, LogClass, Logs, Plain, TestRig, WalConfig, WalSizes};

pub const BLOCK: u32 = 4096;

pub fn class() -> LogClass {
    LogClass::new(2, 8192, 5 * u64::from(BLOCK))
}

pub fn sizes() -> WalSizes {
    WalSizes::new(8 * u64::from(BLOCK), 8).with_class(class())
}

/// Why the plan refuses `sizes` on `limits`; `None` when it takes them.
pub fn refused_with(limits: Limits, sizes: WalSizes) -> Option<ConfigError> {
    WalConfig::plan(limits, sizes).err()
}
