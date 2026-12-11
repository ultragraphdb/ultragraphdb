// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

use crate::types::walk::Walk;

/// What a scan buffer is doing for opening.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Job {
    Free,
    /// Reading copy `copy` of table block `index`, or of the header;
    /// `again` if it did not verify the first time.
    Table {
        index: u32,
        copy: u32,
        again: bool,
    },
    /// Reading copy `copy` of the record of the log in `slot`.
    Record {
        slot: u32,
        copy: u32,
        again: bool,
    },
    /// Walking a log.
    Walk(Walk),
    /// A copy read once more that waits for room: of table block `index`
    /// (`table`), or of the record of the log in slot `index`.
    Again {
        table: bool,
        index: u32,
        copy: u32,
    },
}
