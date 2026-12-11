// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What opening reports of a log (contract C7, C13): its prefix, what its
//! entry in the table shows, why it is held if it is, and from how many
//! copies its table block and its record were read.

/// What a set does at opening with a log whose tail it cannot judge.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Policy {
    /// Report what was found and hold what the table promises beyond it:
    /// for a log with peers to repair from.
    Report,
    /// For a log without peers: a log held only for an unjudged tail is
    /// truncated at its prefix and opened; any other hold stays, for its
    /// user to truncate knowingly.
    Alone,
}
