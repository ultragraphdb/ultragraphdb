/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! A failed result whose error is only `Debug`, as the failure of a test.

use core::fmt;
use core::panic::Location;
use ultragraphdb_tool_bdd::{TestError, TestResult};

/// The value, or a [`TestError`] naming `what` failed, its error, and the caller's line.
#[track_caller]
pub fn must<V, E: fmt::Debug>(value: Result<V, E>, what: &str) -> TestResult<V> {
    let at = Location::caller();
    value.map_err(|e| TestError::new(format!("{what}: {e:?} (at {at})")))
}
