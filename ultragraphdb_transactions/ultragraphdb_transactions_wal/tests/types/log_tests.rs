// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The tests of a log's handle (`src/types/log.rs`).

use crate::utils_test::must::must;
use longshore_common::io::{Completion, Io, Token};
use longshore_common::io::extents::Extent;
use longshore_file::{FileError, Span};
use ultragraphdb_tool_bdd::{Context, TestError, TestResult};
use ultragraphdb_transactions_wal::{Event, Format, Log, LogClass, Plain, Policy, RefusedError, TestRig, WalError, WalSizes};

// From `units/surface.rs`:
// What the set's calls refuse at once (contract C12): each refusal
// typed, with nothing submitted and nothing held, and the call taken
// once what was wrong is put right.
// A handle is its slot and the slot's generation: the next log of the
// slot has another.
#[test]
fn a_handle_names_its_slot_and_the_slots_generation() -> TestResult {
    let (mut rig, first) = TestRig::with_log()?;
    assert_eq!((first.slot(), first.generation()), (0, 0));
    let other = rig.add(8)?;
    assert_eq!((other.slot(), other.generation()), (1, 0));
    must(rig.call(|logs, io, x| logs.remove(io, x, first)), "remove")?;
    assert_eq!(rig.settle()?, vec![Event::Removed { log: first }]);
    let second = rig.add(9)?;
    assert_eq!((second.slot(), second.generation()), (0, 1));
    assert_eq!(rig.logs().last(first), Err(RefusedError::stale()));
    assert_eq!(rig.logs().last(second), Ok(0));
    // A close is a generation of every slot.
    let events = rig.reopen(Policy::Report)?;
    let (found, _) = TestRig::opened(&events, 0)?;
    assert_eq!((found.slot(), found.generation()), (0, 2));
    let (kept, _) = TestRig::opened(&events, 1)?;
    assert_eq!((kept.slot(), kept.generation()), (1, 1));
    assert_eq!(rig.logs().last(second), Err(RefusedError::stale()));
    // And so is a loss of power: every handle is stale, for every call
    // that takes one.
    rig.power_loss();
    assert_eq!(rig.logs().flushed(found), Err(RefusedError::stale()));
    assert_eq!(rig.logs().beginning(found), Err(RefusedError::stale()));
    assert_eq!(rig.logs().record(kept).err(), Some(RefusedError::stale()));
    Ok(())
}
