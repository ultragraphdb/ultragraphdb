// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The plan of a set of logs: what it adds to `Limits`, and what it
//! refuses (contract C2).

use crate::geometry::Geometry;
use crate::{WalSizes, CLASSES_MOST};
use longshore_common::io::Limits;
use longshore_file::{FileConfig, FileSizes};

/// Why a plan was refused.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConfigError {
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
    Files(longshore_file::ConfigError),
    /// From [`crate::Logs::new`]: the format's header is empty, larger
    /// than a block, or larger than a class's largest entry, so that no
    /// entry of that class could be appended; or its
    /// [`crate::Format::SUM_BITS`] is 0 or above 128.
    Format,
    /// The caller's `Extents` had fewer free buffers than the plan added
    /// for the set.
    Extents,
}

/// A set of logs' share of a backend, made by [`WalConfig::plan`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct WalConfig {
    pub(crate) sizes: WalSizes,
    pub(crate) geometry: Geometry,
    pub(crate) files: FileConfig,
    pub(crate) aligned_size: u32,
    pub(crate) staging_blocks: u32,
    pub(crate) own_extents: u32,
}

/// Entry writes a creation keeps in flight while it writes the pool
/// through, and the least the plan gives the set's file.
const OWN_OPS: u32 = 2;

/// The least block of a pool, in bytes: the least a backend takes
/// (`Limits::validate`).
const BLOCK_LEAST: u32 = 4096;

impl WalConfig {
    /// `limits` with room for a set of `sizes`, and the set's share: the
    /// files, the operations and the buffers it needs are added, and the
    /// set uses [`WalConfig::tokens`] tokens from `sizes`' base. What is
    /// refused is refused here, each with its own [`ConfigError`], so
    /// that a backend can be built from the `Limits` returned.
    pub fn plan(limits: Limits, sizes: WalSizes) -> Result<(Limits, WalConfig), ConfigError> {
        let block = limits.block_size();
        let aligned = limits.aligned_buffer_size();
        let chunk_blocks = check_blocks(block, aligned, &sizes)?;
        let logs = check_classes(block, aligned, &sizes)?;
        if sizes.writes == 0 || sizes.reads == 0 || sizes.spans == 0 {
            return Err(ConfigError::Counts);
        }
        if sizes.durable_writes && cfg!(target_os = "macos") && !cfg!(feature = "sim") {
            return Err(ConfigError::DurableWrites);
        }
        if aligned / block < 2 {
            return Err(ConfigError::Blocks);
        }
        // A log's entry in the table lies in one block.
        let geometry = Geometry::new(block, chunk_blocks, &sizes).ok_or(ConfigError::Quota)?;
        let table_blocks = geometry.table_blocks;
        let area = u64::from(sizes.chunks) * u64::from(chunk_blocks);
        if u32::try_from(area).is_err() || geometry.bytes() > i64::MAX as u64 {
            return Err(ConfigError::Blocks);
        }
        if logs.checked_mul(2).is_none() || table_blocks.checked_mul(2).is_none() {
            return Err(ConfigError::Tokens);
        }
        let (limits, files) = plan_files(limits, &sizes, logs, table_blocks)?;
        let staging_blocks = staging_blocks(table_blocks, logs).ok_or(ConfigError::Tokens)?;
        let per_extent = aligned / block;
        // A buffer of zeros, and one to scan with for each read planned:
        // opening walks that many logs at once.
        let own_extents = staging_blocks
            .div_ceil(per_extent)
            .checked_add(1)
            .and_then(|n| n.checked_add(sizes.reads))
            .ok_or(ConfigError::Tokens)?;
        let buffers = limits
            .aligned_buffers()
            .checked_add(own_extents)
            .ok_or(ConfigError::Tokens)?;
        let limits = limits.with_aligned_buffers(buffers);
        // The file set's plan counted the backend's buffers before the
        // set's own were added: they are counted again, or no backend
        // could be built from what is returned.
        if !buffers_fit(&limits) {
            return Err(ConfigError::Tokens);
        }
        let config = WalConfig {
            sizes,
            geometry,
            files,
            aligned_size: aligned,
            staging_blocks,
            own_extents,
        };
        Ok((limits, config))
    }

    /// The sizes the set was planned with.
    pub const fn sizes(&self) -> &WalSizes {
        &self.sizes
    }

    /// The first backend token of the set.
    pub const fn token_base(&self) -> u64 {
        self.files.token_base()
    }

    /// How many backend tokens the set uses, from
    /// [`WalConfig::token_base`].
    pub const fn tokens(&self) -> u64 {
        self.files.tokens()
    }

    /// Bytes of the pool file.
    pub const fn pool_bytes(&self) -> u64 {
        self.geometry.bytes()
    }

    /// Block-aligned buffers the set takes for itself from the caller's
    /// `Extents` when it is built; the plan added them to `Limits`.
    pub const fn own_extents(&self) -> u32 {
        self.own_extents
    }

    /// Bytes of the user's area of a log's record.
    pub const fn record_area(&self) -> u32 {
        crate::geometry::record_area(self.geometry.block)
    }
}

/// Blocks a chunk takes, once the sizes are whole blocks.
fn check_blocks(block: u32, aligned: u32, sizes: &WalSizes) -> Result<u32, ConfigError> {
    if !block.is_power_of_two() || block < BLOCK_LEAST {
        return Err(ConfigError::Blocks);
    }
    if aligned < block || !aligned.is_multiple_of(block) || aligned > i32::MAX as u32 {
        return Err(ConfigError::Blocks);
    }
    if !sizes.chunk_bytes.is_multiple_of(u64::from(block)) {
        return Err(ConfigError::Blocks);
    }
    u32::try_from(sizes.chunk_bytes / u64::from(block)).map_err(|_| ConfigError::Blocks)
}

/// Every class against the pool; the log slots of them all.
fn check_classes(block: u32, aligned: u32, sizes: &WalSizes) -> Result<u32, ConfigError> {
    let count = sizes.class_count as usize;
    if count == 0 || count > CLASSES_MOST {
        return Err(ConfigError::Classes);
    }
    let mut logs = 0u32;
    let mut quota = 0u64;
    for class in sizes.classes() {
        if class.logs == 0 || class.entries == 0 {
            return Err(ConfigError::Classes);
        }
        let rounded = u64::from(class.entry_max).next_multiple_of(u64::from(block));
        let fits = sizes.chunk_bytes >= rounded;
        if class.entry_max == 0 || rounded > u64::from(aligned) || !fits {
            return Err(ConfigError::EntryMax);
        }
        let window = class.window_bytes;
        if window % u64::from(block) != 0 || window < 2 * rounded {
            return Err(ConfigError::Window);
        }
        if class.chunks < 2 {
            return Err(ConfigError::Quota);
        }
        quota = quota
            .checked_add(u64::from(class.logs) * u64::from(class.chunks))
            .ok_or(ConfigError::Tokens)?;
        logs = logs.checked_add(class.logs).ok_or(ConfigError::Tokens)?;
    }
    if quota > u64::from(sizes.chunks) {
        return Err(ConfigError::Quota);
    }
    Ok(logs)
}

/// The file set under the logs: the pool and, while it is created, its
/// directory.
fn plan_files(
    limits: Limits,
    sizes: &WalSizes,
    logs: u32,
    table_blocks: u32,
) -> Result<(Limits, FileConfig), ConfigError> {
    let add = |a: u32, b: u32| a.checked_add(b).ok_or(ConfigError::Tokens);
    // Entry writes and reads, a record write a log, and the barrier's
    // table writes and sync.
    let meta = add(add(logs, table_blocks)?, OWN_OPS)?;
    let ops = add(add(sizes.writes, sizes.reads)?, meta)?;
    let spans = add(sizes.spans, 1)?;
    // The set submits no ordered sequence of operations: the steps
    // planned for one are never used, and no test can tell their number.
    let file_sizes = FileSizes::new(2, ops)
        .with_shared(ops - 1)
        .with_paths(1)
        .with_sequence_max(2)
        .with_spans_max(spans)
        .with_token_base(sizes.token_base);
    FileConfig::plan(limits, file_sizes).map_err(ConfigError::Files)
}

/// Blocks the set stages its own writes in: one copy of the table and a
/// record a log.
fn staging_blocks(table_blocks: u32, logs: u32) -> Option<u32> {
    logs.checked_add(table_blocks)
}

/// Whether a `u32` names every buffer of `l`, as a backend requires
/// (`Limits::validate`).
fn buffers_fit(l: &Limits) -> bool {
    l.buffers()
        .checked_add(l.small_buffers())
        .and_then(|n| n.checked_add(l.aligned_buffers()))
        .and_then(|n| n.checked_add(l.ring_buffers()))
        .and_then(|n| n.checked_add(l.area_pages()))
        .is_some()
}
