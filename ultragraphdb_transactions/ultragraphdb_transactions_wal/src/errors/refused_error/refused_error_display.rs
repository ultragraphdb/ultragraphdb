/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

use std::fmt;

use crate::errors::refused_error::{RefusedError, RefusedErrorEnum};

impl fmt::Display for RefusedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            RefusedErrorEnum::Full => f.write_str("the log, the pool or the class is full, or op numbers are used up"),
            RefusedErrorEnum::Window => f.write_str("the append would put more of the log beyond what is flushed than its window"),
            RefusedErrorEnum::Chain => f.write_str("the entry is not the one the log expects next, or not one it lost or holds"),
            RefusedErrorEnum::TooLarge => f.write_str("the entry, the record area or the spans are larger than the set takes, or the memory smaller than the entry"),
            RefusedErrorEnum::Unaligned => f.write_str("the entry is not whole blocks of block-aligned memory with its header in its first span"),
            RefusedErrorEnum::Stale => f.write_str("the handle is of a log that is no longer there"),
            RefusedErrorEnum::Busy => f.write_str("no room now, or not yet: retry once an operation completes or an event is taken"),
            RefusedErrorEnum::Held => f.write_str("the log is held: repair, truncate, reset or remove it"),
            RefusedErrorEnum::NotOpen => f.write_str("the set is not in a state that takes the call"),
            RefusedErrorEnum::Poisoned => f.write_str("the set is poisoned: close it and open it again"),
            RefusedErrorEnum::BadPath => f.write_str("the path is empty, holds a NUL byte or is longer than the file set keeps"),
            RefusedErrorEnum::Extent => f.write_str("the buffer cannot be held: freed since it was taken, held too many times, or a page of the receive area"),
            RefusedErrorEnum::Range => f.write_str("a number the call does not take"),
        }
    }
}
