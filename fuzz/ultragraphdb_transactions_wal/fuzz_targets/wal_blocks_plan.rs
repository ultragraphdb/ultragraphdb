// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The plan `wal_blocks` checks a header against, and its format's tag;
//! a module of the target and of the seeds' generator, not a target.

use ultragraphdb_transactions_wal::{Limits, LogClass, WalConfig, WalSizes};

/// The format's tag the header is checked for.
pub const TAG: u64 = 7;

/// A plan to check a header against.
pub fn config() -> WalConfig {
    let class = LogClass::new(2, 8192, 5 * 4096).with_chunks(4);
    let sizes = WalSizes::new(8 * 4096, 8).with_class(class);
    let limits = Limits::BASE
        .with_small_buffer_size(1024)
        .with_aligned_buffers(2)
        .with_aligned_buffer_size(16 * 4096)
        .with_block_size(4096);
    match WalConfig::plan(limits, sizes) {
        Ok((_, config)) => config,
        Err(e) => panic!("the plan: {e:?}"),
    }
}
