// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A write-ahead log over `longshore_file`: logs of entries in op order,
//! in a format their user declares, kept in chunks of one pool file so
//! that one sync makes every log of a set durable.
//!
//! The set does no I/O itself and never waits; it is driven from the
//! caller's loop like `longshore_file`'s `Files`. It knows an entry only as
//! a header and a body: what entries mean, and any store built from them,
//! are its user's. The contract it keeps is in
//! the crate's `docs/add-wal/design.md` ("The contract").

mod errors;
mod traits;
mod types;
mod utils;
#[cfg(feature = "test-utils")]
mod utils_test;

pub use crate::errors::check_error::{CheckError, CheckErrorEnum};
pub use crate::errors::config_error::{ConfigError, ConfigErrorEnum};
pub use crate::errors::refused_error::{RefusedError, RefusedErrorEnum};
pub use crate::errors::wal_error::{WalError, WalErrorEnum};
pub use crate::traits::format::Format;
pub use crate::types::copies::Copies;
pub use crate::types::event::Event;
/// A log's life as data: the machine's graph, for its drawing, and its counters, for a coverage run
/// (`ultrastate_graph`).
pub use crate::types::life::{COVER as LIFE_COVER, GRAPH as LIFE_GRAPH};
pub use crate::types::log::Log;
pub use crate::types::log_class::LogClass;
pub use crate::types::logs::Logs;
pub use crate::types::part::Part;
pub use crate::types::plain::Plain;
pub use crate::types::plain_body::PlainBody;
pub use crate::types::policy::Policy;
pub use crate::types::report::Report;
pub use crate::types::usage::Usage;
pub use crate::types::wal_config::WalConfig;
pub use crate::types::wal_sizes::{CLASSES_MOST, WalSizes};
/// The self-check of a backend (`wal_uring`, the contract tests).
pub use crate::utils::check::run_all as check_all;
/// The blocks' parsers and writers, for the fuzz targets and the property tests.
#[doc(hidden)]
pub use crate::utils::raw::{
    EntryBounds, EntryFields, TABLE_EDGES, entry_get, entry_len, entry_link, entry_put, part_at,
    pool_check, pool_put, record_area, record_get, record_put, reseal, table_get, table_seal,
    table_start,
};
#[cfg(feature = "test-utils")]
pub use crate::utils_test::test_rig::TestRig;

pub use longshore_common::io;
pub use longshore_common::io::extents::Extents;
pub use longshore_common::io::{Completion, Completions, Io, Limits};
