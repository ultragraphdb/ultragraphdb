/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

use std::fmt;

use crate::errors::check_error::{CheckError, CheckErrorEnum};

impl fmt::Display for CheckError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            CheckErrorEnum::Failed { what } => write!(f, "the log's self-check failed: {what}"),
        }
    }
}
