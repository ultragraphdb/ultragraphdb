// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

use crate::types::link::Link;
use crate::types::note::Note;

/// The tables of a log slot, made once: its chain, its index, its entry as
/// it was read, and the spans of an entry held for a repair.
#[derive(Default)]
pub(crate) struct Tables {
    pub(crate) chain: Box<[Link]>,
    pub(crate) index: Box<[Note]>,
    pub(crate) raw: Box<[u8]>,
    pub(crate) spans: Box<[Option<longshore_file::Span>]>,
}
