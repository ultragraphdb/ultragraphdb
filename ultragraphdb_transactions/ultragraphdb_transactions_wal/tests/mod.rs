/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! The unit tests of `ultragraphdb_transactions_wal`, mirroring `src/`: focused cases of the set's parts, on the
//! simulator, turned by hand through `TestRig`, with a spy on what the set submits; and the contract suite on the
//! simulator and on the portable backend.

#[cfg(test)]
mod traits;
#[cfg(test)]
mod types;
#[cfg(test)]
mod utils;
#[cfg(test)]
mod utils_test;
