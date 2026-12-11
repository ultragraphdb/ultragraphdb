// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The count of the set's operations in flight, which a close waits on:
//! a repair's walk, whose reads and writes in place go out beside the
//! entry writes of the other logs, counts each of its own, so that its
//! completions do not take the count of another's.

use super::super::probe::{repair_with, sum_of};
use super::super::rig::{Rig, of_log, opened};
use super::held_at_two;
use longshore_common::io::{Completion, Io, Token};
use longshore_file::check::{Kind, fail, must, some};
use ultragraphdb_transactions_wal::{Event, Policy};

/// Turn the set until nothing is in flight in the backend, taking its
/// events as it reports them, but keep back from it the completion of
/// the operation under `token`: to the set it is still in flight. The
/// events, and the completion kept back.
fn settle_without(rig: &mut Rig, token: Token) -> (Vec<Event>, Option<Completion>) {
    let mut kept = None;
    let mut events = Vec::new();
    for _ in 0..10_000 {
        let wait = rig.io.outstanding() > 0;
        must(rig.io.tick(wait, &mut rig.out), "tick");
        while let Some(c) = rig.out.pop() {
            if c.token() == token {
                kept = Some(c);
            } else {
                let _: bool = rig.logs.on_completion(&mut rig.io, &mut rig.x, c);
            }
        }
        rig.logs.poll(&mut rig.io, &mut rig.x);
        events.append(&mut rig.drain());
        rig.logs.poll(&mut rig.io, &mut rig.x);
        if rig.io.outstanding() == 0 {
            return (events, kept);
        }
    }
    fail(format_args!("the set did not settle"))
}

/// A close asked while another log's entry write is in flight, as a
/// repair's walk reads on and writes in place: the set closes only once
/// that write has landed and a barrier has made it durable (`open.rs`'s
/// `scan_read` and `walk.rs`'s `walk_write`, each counting its operation
/// in `busy`: uncounted, the walk's completions bring the count to 0
/// while the entry write is out, and the close goes ahead of it).
#[test]
fn a_close_waits_for_an_entry_written_beside_a_repairs_walk() {
    let (mut rig, held) = held_at_two();
    let other = rig.add(8);
    let parent = sum_of(&mut rig, held, 2);
    let _: u64 = rig.append(other, 100, 1);
    let entry = some(rig.io.at(rig.submitted() - 1), "the entry write");
    assert_eq!(entry.describe().0, Kind::WriteSpans, "{entry:?}");
    assert_eq!(repair_with(&mut rig, held, (100, 3), 3, parent), Ok(()));
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    let (mut events, kept) = settle_without(&mut rig, entry.token());
    let kept = some(kept, "the entry write's completion");
    assert!(!events.contains(&Event::Closed), "{events:?}");
    let _: bool = rig.logs.on_completion(&mut rig.io, &mut rig.x, kept);
    events.append(&mut rig.settle());
    assert_eq!(events.last(), Some(&Event::Closed), "{events:?}");
    let flushed = Event::Flushed { log: other, op: 1 };
    assert!(of_log(&events, other).contains(&flushed), "{events:?}");
    let opening = rig.open(Policy::Report);
    let (_, report) = opened(&opening, other.slot());
    assert_eq!((report.prefix(), report.held()), (1, false), "{report:?}");
}
