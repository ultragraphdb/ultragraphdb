/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! The property tests of `ultragraphdb_transactions_wal`, Hegel's, mirroring `src/`: properties of the set's parts
//! (the blocks it writes under `utils`, its plan, its default format and the formats of its user's own), and of the
//! whole set on the simulated disk (`types::logs`), over generated inputs. The helpers they share are under
//! `utils_test`.

#[cfg(test)]
mod traits;
#[cfg(test)]
mod types;
#[cfg(test)]
mod utils;
#[cfg(test)]
mod utils_test;
