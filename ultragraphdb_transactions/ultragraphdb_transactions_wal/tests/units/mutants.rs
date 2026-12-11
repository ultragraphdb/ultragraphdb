// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Cases written for mutants of cargo-mutants that every other test let
//! live (`scripts/mutants.sh ultragraphdb_transactions_wal --diff <base>`): each names the
//! code it holds, and what a change to it would have let through.

mod busy;
mod copies;
mod failures;
mod opening;

use super::probe::{closed, flip, place_of};
use super::rig::{Rig, opened};
use ultragraphdb_transactions_wal::raw::Part;
use ultragraphdb_transactions_wal::{Log, Policy};

/// A pool whose log holds ops 1 to 5, each a block, with op 3 damaged on
/// the disk, opened: the log is held at prefix 2. Its handle.
pub fn held_at_two() -> (Rig, Log) {
    let (mut rig, log) = closed(5);
    let at = place_of(&rig, Part::Chunk(0)) + 2;
    flip(&mut rig, at, 90, 2);
    let events = rig.open(Policy::Report);
    let (held, report) = opened(&events, log.slot());
    assert_eq!((report.prefix(), report.held()), (2, true), "{report:?}");
    (rig, held)
}
