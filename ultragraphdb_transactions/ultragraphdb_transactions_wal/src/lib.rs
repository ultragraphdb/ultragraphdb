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
//! `openspec/changes/add-wal/design.md` ("The contract").

mod config;
mod format;
#[expect(
    dead_code,
    reason = "the pool's layout is used by the set itself, which task group 2 of add-wal adds"
)]
mod geometry;
mod sizes;

pub use config::{ConfigError, WalConfig};
pub use format::{Format, Plain, PlainBody};
pub use sizes::{LogClass, WalSizes, CLASSES_MOST};

pub use longshore_common::io;
pub use longshore_common::io::extents::Extents;
pub use longshore_common::io::{Completion, Completions, Io, Limits};
