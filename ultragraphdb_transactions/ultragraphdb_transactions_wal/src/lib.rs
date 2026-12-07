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
//! `openspec/changes/archive/2026-12-07-add-wal/design.md` ("The contract").

mod append;
mod area;
mod barrier;
pub mod check;
mod chunks;
mod config;
mod copies;
#[cfg(feature = "sim")]
mod digest;
mod disk;
mod entry;
mod error;
mod event;
mod format;
mod geometry;
mod handle;
mod judge;
mod life;
mod logs;
mod make;
mod open;
mod ops;
mod phase;
#[doc(hidden)]
pub mod raw;
mod read;
mod record;
mod repair;
mod report;
mod route;
mod sizes;
mod state;
mod table;
mod walk;

/// A log's life as data: the machine's graph, for its drawing, and its
/// counters, for a coverage run (`longshore_statechart`).
pub mod machine {
    pub use crate::life::{COVER, GRAPH};
}

pub use config::{ConfigError, WalConfig};
pub use error::{Refused, WalError};
pub use event::Event;
pub use format::{Format, Plain, PlainBody};
pub use handle::Log;
pub use logs::{Logs, Usage};
pub use report::{Copies, Policy, Report};
pub use sizes::{LogClass, WalSizes, CLASSES_MOST};

pub use longshore_common::io;
pub use longshore_common::io::extents::Extents;
pub use longshore_common::io::{Completion, Completions, Io, Limits};
