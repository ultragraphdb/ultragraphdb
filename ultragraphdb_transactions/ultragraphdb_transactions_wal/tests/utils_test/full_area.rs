// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A record that fills its area, for the tests of a record's area and of a set in larger blocks.

use crate::utils_test::must::must;
use longshore_common::io::Io;
use ultragraphdb_tool_bdd::{Context, TestError, TestResult};
use ultragraphdb_transactions_wal::{Copies, Event, Limits, LogClass, Plain, Policy, RefusedError, TestRig, WalSizes};

/// A record that fills its area, every byte of it telling where it lies.
pub fn full(len: u32) -> Vec<u8> {
    (0..len)
        .map(|i| u8::try_from(i % 251).unwrap_or(0))
        .collect()
}
