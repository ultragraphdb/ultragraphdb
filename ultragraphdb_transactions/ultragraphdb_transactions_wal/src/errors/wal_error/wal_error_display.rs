/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

use std::fmt;

use crate::errors::wal_error::{WalError, WalErrorEnum};

impl fmt::Display for WalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            WalErrorEnum::Corrupt { op } => write!(
                f,
                "the entry of op {op} does not verify against its checksum"
            ),
            WalErrorEnum::NotAPool => {
                f.write_str("the file holds no pool: neither copy of its header is there")
            }
            WalErrorEnum::Mismatch => {
                f.write_str("the file holds a pool of another plan or another format")
            }
            WalErrorEnum::Short => f.write_str(
                "a read ended, or a write was done, short of the entry, record or table block",
            ),
            WalErrorEnum::Gone => {
                f.write_str("the entry's log dropped it while the read was in flight")
            }
            WalErrorEnum::File(e) => write!(f, "a file operation failed: {e:?}"),
        }
    }
}
