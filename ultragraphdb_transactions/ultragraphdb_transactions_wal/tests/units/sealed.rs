// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! `append_sealed` (contract C5): an entry already sealed is taken only if
//! its op is the next, its parent the last `sum`, its identity the log's
//! and both its checksums hold; anything else is `Chain`, with nothing
//! submitted and nothing held. One that is taken is written as it is,
//! flushed, read back and found again.

use super::probe::sum_of;
use super::rig::{Rig, opened};
use longshore_common::io::Io;
use longshore_common::io::extents::Extent;
use longshore_file::Span;
use longshore_file::check::must;
use ultragraphdb_transactions_wal::{Event, Format, Log, Plain, PlainBody, Policy, RefusedError};

/// An entry of 300 bytes filled with `fill`, sealed with `op`, `parent`
/// and `identity`; then `spoil`ed, a byte of it flipped, if given.
fn sealed_as(
    rig: &mut Rig,
    (op, parent, identity): (u64, u128, u64),
    spoil: Option<usize>,
) -> (Extent, [Span; 1]) {
    let (extent, spans) = rig.entry(300, 5);
    let bytes = &mut rig.io.buf(extent.buf())[..300];
    let (header, body) = bytes.split_at_mut(Plain::HEADER);
    let mut fed = PlainBody::default();
    Plain::body_add(&mut fed, body);
    Plain::seal(header, &fed, op, parent, identity);
    if let Some(at) = spoil {
        bytes[at] ^= 0x10;
    }
    (extent, spans)
}

/// A log of identity 7 with ops 1 and 2, flushed; the `sum` of op 2.
fn two_ops() -> (Rig, Log, u128) {
    let (mut rig, log) = Rig::with_log();
    for fill in 1..=2 {
        let _: u64 = rig.append(log, 100, fill);
        let _: Vec<Event> = rig.settle();
    }
    let last = sum_of(&mut rig, log, 2);
    (rig, log, last)
}

#[test]
fn a_sealed_entry_that_does_not_chain_is_refused() {
    let (mut rig, log, last) = two_ops();
    // (what, op, parent, identity, the byte spoiled): each but one thing
    // right.
    let cases = [
        ("an op already the log's", 2, last, 7, None),
        ("an op after a gap", 4, last, 7, None),
        ("the highest op", u64::MAX, last, 7, None),
        ("another parent", 3, last ^ 1, 7, None),
        ("the parent of the first entry", 3, 0, 7, None),
        ("another identity", 3, last, 8, None),
        ("its header's checksum", 3, last, 7, Some(50)),
        ("its body's checksum", 3, last, 7, Some(200)),
    ];
    for (what, op, parent, identity, spoil) in cases {
        let (extent, spans) = sealed_as(&mut rig, (op, parent, identity), spoil);
        let before = rig.submitted();
        let refused = rig.logs.append_sealed(&mut rig.io, &mut rig.x, log, &spans);
        assert_eq!(refused, Err(RefusedError::chain()), "{what}");
        assert_eq!(rig.submitted(), before, "{what}: nothing submitted");
        assert_eq!(rig.x.holds(extent), Some(1), "{what}: no hold kept");
        assert_eq!(rig.logs.last(log), Ok(2), "{what}");
        let _: bool = must(rig.x.release(extent), "release");
    }
    assert_eq!(rig.settle(), [], "nothing reported");
}

#[test]
fn a_sealed_entry_that_chains_is_appended_as_it_is() {
    let (mut rig, log, last) = two_ops();
    let (extent, spans) = sealed_as(&mut rig, (3, last, 7), None);
    let sealed = rig.io.buf(extent.buf())[..300].to_vec();
    let taken = rig.logs.append_sealed(&mut rig.io, &mut rig.x, log, &spans);
    assert_eq!(taken, Ok(3));
    let _: bool = must(rig.x.release(extent), "release");
    rig.land_together();
    let flushed = [Event::Landed { log, op: 3 }, Event::Flushed { log, op: 3 }];
    assert_eq!(rig.settle(), flushed);
    // Its `sum` is the next entry's parent: the chain goes on from it.
    let sum = Plain::sum(&sealed[..Plain::HEADER]);
    assert_eq!(sum_of(&mut rig, log, 3), sum);
    let (next, more) = sealed_as(&mut rig, (4, sum, 7), None);
    let after = rig.logs.append_sealed(&mut rig.io, &mut rig.x, log, &more);
    assert_eq!(after, Ok(4));
    let _: bool = must(rig.x.release(next), "release");
    let _: Vec<Event> = rig.settle();
    let events = rig.reopen(Policy::Report);
    let (again, report) = opened(&events, log.slot());
    assert_eq!((report.prefix(), report.held()), (4, false), "{report:?}");
    // Read back byte for byte: the set wrote it unchanged.
    let (into, _) = rig.entry(100, 0);
    let range = (into, 0, 4096);
    must(
        rig.logs.read(&mut rig.io, &mut rig.x, again, 3, range),
        "read",
    );
    let read = Event::Read {
        log: again,
        op: 3,
        result: Ok(300),
    };
    assert_eq!(rig.settle(), [read]);
    assert_eq!(rig.io.buf(into.buf())[..300], sealed[..]);
    let _: bool = must(rig.x.release(into), "release");
}

// C5: the parent of a new log's first entry is 0, its op 1.
#[test]
fn a_new_logs_first_sealed_entry_is_op_1_with_parent_0() {
    let (mut rig, log) = Rig::with_log();
    for (op, parent) in [(0, 0), (2, 0), (1, 1)] {
        let (extent, spans) = sealed_as(&mut rig, (op, parent, 7), None);
        let refused = rig.logs.append_sealed(&mut rig.io, &mut rig.x, log, &spans);
        assert_eq!(
            refused,
            Err(RefusedError::chain()),
            "op {op}, parent {parent}"
        );
        let _: bool = must(rig.x.release(extent), "release");
    }
    let (extent, spans) = sealed_as(&mut rig, (1, 0, 7), None);
    let taken = rig.logs.append_sealed(&mut rig.io, &mut rig.x, log, &spans);
    assert_eq!(taken, Ok(1));
    let _: bool = must(rig.x.release(extent), "release");
    let _: Vec<Event> = rig.settle();
    assert_eq!(rig.logs.flushed(log), Ok(1));
}
