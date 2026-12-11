// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

/// How far a log's walk is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Leg {
    /// Entry by entry up to `F`.
    ToFlushed,
    /// From `F` to `t`: taken together, or not at all.
    ToTarget,
    /// Writing an entry that was taken again where it was read.
    Writing,
}
