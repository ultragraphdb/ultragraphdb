/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

use std::fmt;

use crate::errors::config_error::{ConfigError, ConfigErrorEnum};

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            ConfigErrorEnum::Blocks => f.write_str("the block size, the block-aligned buffers or the chunks do not fit the pool"),
            ConfigErrorEnum::EntryMax => f.write_str("a class's largest entry is 0, or larger than a block-aligned buffer or a chunk"),
            ConfigErrorEnum::Window => f.write_str("a class's window is not whole blocks or is less than twice its largest entry"),
            ConfigErrorEnum::Quota => f.write_str("a class's chunk quota is below 2, more than a table entry holds, or more than the pool has"),
            ConfigErrorEnum::Classes => f.write_str("no class, more than four, or a class of no logs or no entries"),
            ConfigErrorEnum::Counts => f.write_str("no writes, reads or spans"),
            ConfigErrorEnum::DurableWrites => f.write_str("durable writes asked for on macOS, where they do not flush the drive's cache"),
            ConfigErrorEnum::Tokens => f.write_str("a count of the set's own overflows a u32"),
            ConfigErrorEnum::Files(e) => write!(f, "the file set under the logs could not be planned: {e:?}"),
            ConfigErrorEnum::Format => f.write_str("the format's header or checksum does not fit the plan"),
            ConfigErrorEnum::Extents => f.write_str("the caller's extents have fewer free buffers than the plan adds"),
        }
    }
}
