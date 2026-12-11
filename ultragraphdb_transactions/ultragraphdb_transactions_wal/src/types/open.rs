// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

/// The step opening a pool is at (contract C7).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Open {
    /// Not opening.
    Idle,
    /// The file is being opened.
    File,
    /// A copy of the header is being read.
    Header(u32),
    /// Both copies of every table block are being read.
    Tables,
    /// Both copies of every record are being read.
    Records,
    /// The logs are being walked.
    Walks,
    /// What was read is being written again.
    Settle,
    /// A copy of the header or of a record that did not verify is being
    /// written from the one that did.
    Heal,
    /// And synced.
    Sync,
    /// The barrier that marks the holds and confirms what is reported.
    Marks,
}
