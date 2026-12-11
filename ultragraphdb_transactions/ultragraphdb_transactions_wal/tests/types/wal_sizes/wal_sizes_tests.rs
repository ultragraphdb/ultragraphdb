// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The tests of a set's sizes and its classes of logs (`src/types/wal_sizes/mod.rs`).

use crate::utils_test::must::must;
use crate::utils_test::plan::{BLOCK, class, sizes};
use ultragraphdb_tool_bdd::{Context, TestError, TestResult};
use ultragraphdb_transactions_wal::{ConfigError, Limits, LogClass, WalConfig, WalSizes};

// From `units/plan.rs`:
// The plan: what it adds and what it refuses (contract C2).
#[test]
fn a_class_and_the_sizes_give_what_they_were_made_with() -> TestResult {
    let made = LogClass::new(3, 8192, 5 * u64::from(BLOCK));
    assert_eq!(
        (made.logs(), made.entry_max(), made.window_bytes()),
        (3, 8192, 5 * u64::from(BLOCK))
    );
    // The defaults: two chunks and 1,024 entries a log.
    assert_eq!((made.chunks(), made.entries()), (2, 1024));
    let other = made.with_chunks(7).with_entries(9);
    assert_eq!((other.chunks(), other.entries()), (7, 9));
    let two = sizes().with_class(made);
    assert_eq!(two.classes(), [class(), made]);
    assert_eq!(two.logs(), 2 + 3);
    assert_eq!(WalSizes::new(4096, 1).logs(), 0);
    Ok(())
}
