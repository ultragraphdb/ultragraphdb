/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

mod check_error_display;
mod check_error_error;

/// How a backend failed the log's self-check ([`crate::check_all`]).
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum CheckErrorEnum {
    /// What the check expected and did not find, with the line of the check that found it.
    Failed {
        /// What was expected, and what was found in its place.
        what: String,
    },
}

/// How a backend failed the log's self-check ([`crate::check_all`]).
///
/// The classification is the public field `.0`; branch on it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct CheckError(pub CheckErrorEnum);

impl CheckError {
    /// [`CheckErrorEnum::Failed`].
    #[must_use]
    pub const fn failed(what: String) -> Self {
        Self(CheckErrorEnum::Failed { what })
    }
}
