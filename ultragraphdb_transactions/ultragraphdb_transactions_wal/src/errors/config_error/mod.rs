// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

use longshore_file::ConfigError as FilesConfigError;

mod config_error_display;
mod config_error_error;

/// Why a plan was refused.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConfigErrorEnum {
    /// The pool's block size is not a power of two of at least 4,096
    /// bytes, which is the least a backend takes; the block-aligned
    /// buffers are not whole blocks or hold fewer than two; `chunk_bytes`
    /// is not whole blocks; or the chunks together have more blocks than
    /// a `u32` counts.
    Blocks,
    /// A class's `entry_max` is 0, larger than a block-aligned buffer, or
    /// larger than a chunk.
    EntryMax,
    /// A class's window is not whole blocks, or is less than twice its
    /// largest entry, rounded to blocks.
    Window,
    /// A class's chunk quota is below 2, or more than a log's entry in the
    /// table holds in one block, or the quotas of every log together are
    /// more than the pool's chunks.
    Quota,
    /// No class, more than four, or a class of no logs or no entries.
    Classes,
    /// No writes, reads or spans.
    Counts,
    /// Durable writes asked for on macOS, where they do not flush the
    /// drive's cache.
    DurableWrites,
    /// A count of the set's own overflows: its log slots, the chunks its
    /// logs may own together, its operations, the blocks it stages, its
    /// buffers, or the backend's buffers of every class once the set's
    /// are added, which a `u32` must name. The set's tokens are those of
    /// the file set under it: a range of them that overflows is
    /// `Files(Tokens)`.
    Tokens,
    /// The file set under the logs could not be planned: more spans an
    /// entry than it takes (`Spans`: `with_spans` above 1,023), tokens or
    /// a count of its own that overflow (`Tokens`), or small buffers that
    /// hold no path or no list of that many spans, or more buffers than a
    /// `u32` names (`ClassSize`).
    Files(FilesConfigError),
    /// From [`crate::Logs::new`]: the format's header is empty, larger
    /// than a block, or larger than a class's largest entry, so that no
    /// entry of that class could be appended; or its
    /// [`crate::Format::SUM_BITS`] is 0 or above 128.
    Format,
    /// The caller's `Extents` had fewer free buffers than the plan added
    /// for the set.
    Extents,
}

/// Why a plan was refused.
///
/// The classification is the public field `.0`; branch on it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ConfigError(pub ConfigErrorEnum);

impl ConfigError {
    /// [`ConfigErrorEnum::Blocks`].
    #[must_use]
    pub const fn blocks() -> Self {
        Self(ConfigErrorEnum::Blocks)
    }

    /// [`ConfigErrorEnum::EntryMax`].
    #[must_use]
    pub const fn entry_max() -> Self {
        Self(ConfigErrorEnum::EntryMax)
    }

    /// [`ConfigErrorEnum::Window`].
    #[must_use]
    pub const fn window() -> Self {
        Self(ConfigErrorEnum::Window)
    }

    /// [`ConfigErrorEnum::Quota`].
    #[must_use]
    pub const fn quota() -> Self {
        Self(ConfigErrorEnum::Quota)
    }

    /// [`ConfigErrorEnum::Classes`].
    #[must_use]
    pub const fn classes() -> Self {
        Self(ConfigErrorEnum::Classes)
    }

    /// [`ConfigErrorEnum::Counts`].
    #[must_use]
    pub const fn counts() -> Self {
        Self(ConfigErrorEnum::Counts)
    }

    /// [`ConfigErrorEnum::DurableWrites`].
    #[must_use]
    pub const fn durable_writes() -> Self {
        Self(ConfigErrorEnum::DurableWrites)
    }

    /// [`ConfigErrorEnum::Tokens`].
    #[must_use]
    pub const fn tokens() -> Self {
        Self(ConfigErrorEnum::Tokens)
    }

    /// [`ConfigErrorEnum::Files`].
    #[must_use]
    pub const fn files(e: FilesConfigError) -> Self {
        Self(ConfigErrorEnum::Files(e))
    }

    /// [`ConfigErrorEnum::Format`].
    #[must_use]
    pub const fn format() -> Self {
        Self(ConfigErrorEnum::Format)
    }

    /// [`ConfigErrorEnum::Extents`].
    #[must_use]
    pub const fn extents() -> Self {
        Self(ConfigErrorEnum::Extents)
    }
}
