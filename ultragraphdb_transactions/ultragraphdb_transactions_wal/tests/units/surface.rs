// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What the set's calls refuse at once (contract C12): each refusal
//! typed, with nothing submitted and nothing held, and the call taken
//! once what was wrong is put right.

use super::rig::{BLOCK, Rig, opened, sizes};
use longshore_common::io::extents::Extent;
use longshore_common::io::{Completion, Io, Token};
use longshore_file::check::{fail, must};
use longshore_file::{FileError, Span};
use ultragraphdb_transactions_wal::{
    Event, Format, Log, LogClass, Plain, Policy, RefusedError, WalError, WalSizes,
};

// The state table: `close` is taken of a set that is ready or poisoned,
// and of no other.
#[test]
fn close_is_refused_while_a_pool_is_created_opened_or_closed() {
    let mut rig = Rig::new(sizes());
    let not_open = Err(RefusedError::not_open());
    assert_eq!(rig.logs.close(&mut rig.io, &mut rig.x), not_open, "empty");
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.logs.close(&mut rig.io, &mut rig.x), not_open, "making");
    // Nor once the file is open and the pool half made.
    for _ in 0..4 {
        rig.turn();
        assert_eq!(rig.logs.close(&mut rig.io, &mut rig.x), not_open, "making");
    }
    assert_eq!(rig.settle(), vec![Event::Ready]);
    let before = rig.submitted();
    assert_eq!(rig.logs.close(&mut rig.io, &mut rig.x), Ok(()));
    assert_eq!(rig.logs.close(&mut rig.io, &mut rig.x), not_open, "closing");
    assert_eq!(rig.settle(), vec![Event::Closed]);
    assert_eq!(rig.submitted(), before + 1, "the pool is closed once");
    must(
        rig.logs
            .open(&mut rig.io, &mut rig.x, "/pool", Policy::Report),
        "open",
    );
    assert_eq!(rig.logs.close(&mut rig.io, &mut rig.x), not_open, "opening");
    for _ in 0..2 {
        rig.turn();
        assert_eq!(rig.logs.close(&mut rig.io, &mut rig.x), not_open, "opening");
    }
    assert_eq!(rig.settle(), vec![Event::Ready]);
    assert_eq!(rig.logs.close(&mut rig.io, &mut rig.x), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Closed]);
}

// W7: every accepted operation reports once. An opening's `Ready` waits
// until every log was reported; a close accepted meanwhile waits for it.
#[test]
fn an_opening_is_reported_though_the_set_is_closed_before_it_was_taken() {
    let mut rig = Rig::new(sizes());
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    assert_eq!(rig.settle(), vec![Event::Closed]);
    // A pool with no log is opened; nothing is pulled; it is closed.
    must(
        rig.logs
            .open(&mut rig.io, &mut rig.x, "/pool", Policy::Report),
        "open",
    );
    rig.drive();
    assert_eq!(rig.logs.close(&mut rig.io, &mut rig.x), Ok(()));
    rig.drive();
    assert_eq!(rig.drain(), vec![Event::Ready], "the opening's own event");
    assert_eq!(rig.settle(), vec![Event::Closed]);
    // The same of a creation.
    must(
        rig.logs.create(&mut rig.io, &mut rig.x, "/pool-2"),
        "create",
    );
    rig.drive();
    assert_eq!(rig.logs.close(&mut rig.io, &mut rig.x), Ok(()));
    rig.drive();
    assert_eq!(rig.drain(), vec![Event::Ready]);
    assert_eq!(rig.settle(), vec![Event::Closed]);
}

// And with logs: each is reported, then `Ready`, then `Closed`.
#[test]
fn a_close_before_an_openings_events_were_taken_loses_none() {
    let (mut rig, a) = Rig::with_log();
    let b = rig.add(8);
    let _: u64 = rig.append(a, 100, 1);
    let _: Vec<Event> = rig.settle();
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    assert_eq!(rig.settle(), vec![Event::Closed]);
    must(
        rig.logs
            .open(&mut rig.io, &mut rig.x, "/pool", Policy::Report),
        "open",
    );
    rig.drive();
    assert_eq!(rig.logs.close(&mut rig.io, &mut rig.x), Ok(()));
    rig.drive();
    let events = rig.drain();
    let (again_a, _) = opened(&events, a.slot());
    let (again_b, _) = opened(&events, b.slot());
    assert!(
        matches!(
            events[..],
            [Event::Opened { log: first, .. }, Event::Opened { log: second, .. }, Event::Ready]
                if first == again_a && second == again_b
        ),
        "{events:?}"
    );
    assert_eq!(rig.settle(), vec![Event::Closed]);
}

// One event of the set itself waits at a time: a `Failed` or a `Closed`
// is taken before the set makes or opens a pool again.
#[test]
fn create_and_open_are_refused_while_an_event_of_the_set_waits() {
    let mut rig = Rig::new(sizes());
    must(
        rig.logs
            .open(&mut rig.io, &mut rig.x, "/nothing", Policy::Report),
        "open",
    );
    rig.drive();
    let busy = Err(RefusedError::busy());
    assert_eq!(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), busy);
    let opening = rig
        .logs
        .open(&mut rig.io, &mut rig.x, "/pool", Policy::Report);
    assert_eq!(opening, busy);
    let failed = Event::Failed(WalError::file(FileError::NotFound));
    assert_eq!(rig.drain(), vec![failed]);
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    // A `Closed` not taken, likewise.
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    rig.drive();
    assert_eq!(rig.logs.create(&mut rig.io, &mut rig.x, "/pool-2"), busy);
    assert_eq!(rig.drain(), vec![Event::Closed]);
    must(
        rig.logs.create(&mut rig.io, &mut rig.x, "/pool-2"),
        "create",
    );
    assert_eq!(rig.settle(), vec![Event::Ready]);
}

#[test]
fn a_path_is_neither_empty_nor_longer_than_the_set_keeps() {
    let mut rig = Rig::new(sizes());
    let bad = Err(RefusedError::bad_path());
    assert_eq!(rig.logs.create(&mut rig.io, &mut rig.x, ""), bad);
    let opening = rig.logs.open(&mut rig.io, &mut rig.x, "", Policy::Report);
    assert_eq!(opening, bad);
    // A small buffer of 1,024 bytes keeps a path of 383.
    let long = "/".repeat(384);
    assert_eq!(rig.logs.create(&mut rig.io, &mut rig.x, &long), bad);
    let too_long = rig
        .logs
        .open(&mut rig.io, &mut rig.x, &long, Policy::Report);
    assert_eq!(too_long, bad);
    // A path ends where its first NUL is: one within it names another.
    assert_eq!(rig.logs.create(&mut rig.io, &mut rig.x, "/po\0ol"), bad);
    assert_eq!(rig.submitted(), 0, "nothing was submitted");
    // The set is as it was: it takes a pool.
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
}

/// Append an entry whose header gives `size`, in one span of `blocks`
/// blocks; what the set said to it.
fn append_of(rig: &mut Rig, log: Log, size: u32, blocks: u32) -> Result<u64, RefusedError> {
    let (extent, _) = rig.entry(64, 0);
    let len = blocks * BLOCK;
    rig.io.buf(extent.buf())[40..44].copy_from_slice(&size.to_le_bytes());
    let spans = [Span::Extent { extent, at: 0, len }];
    let taken = rig.logs.append(&mut rig.io, &mut rig.x, log, &spans);
    let _: bool = must(rig.x.release(extent), "release");
    taken
}

// The size is its user's, set before the entry is appended: one below
// the header's own is no entry.
#[test]
fn a_size_below_the_header_is_refused() {
    let (mut rig, log) = Rig::with_log();
    let before = rig.submitted();
    for size in [0, 1, 63] {
        assert_eq!(
            append_of(&mut rig, log, size, 1),
            Err(RefusedError::too_large()),
            "{size}"
        );
    }
    assert_eq!(rig.submitted(), before);
    // A header and no body is the least entry there is.
    assert_eq!(append_of(&mut rig, log, 64, 1), Ok(1));
    // One byte more than the class takes, and far more.
    let over = Err(RefusedError::too_large());
    assert_eq!(append_of(&mut rig, log, 2 * BLOCK + 1, 3), over);
    assert_eq!(append_of(&mut rig, log, u32::MAX, 1), over);
    assert_eq!(append_of(&mut rig, log, 2 * BLOCK, 2), Ok(2));
    let events = rig.settle();
    assert_eq!(events.last(), Some(&Event::Flushed { log, op: 2 }));
}

/// An entry of `spans` blocks in as many spans of one extent, its body
/// filled with `fill`.
fn in_spans(rig: &mut Rig, spans: u32, fill: u8) -> (Extent, Vec<Span>) {
    let (extent, _) = rig.entry(spans * BLOCK, fill);
    let list = (0..spans)
        .map(|k| Span::Extent {
            extent,
            at: k * BLOCK,
            len: BLOCK,
        })
        .collect();
    (extent, list)
}

// An entry lies in at most the spans planned: four by default.
#[test]
fn an_entry_in_more_spans_than_planned_is_refused() {
    let class = LogClass::new(2, 5 * BLOCK, 10 * u64::from(BLOCK)).with_chunks(4);
    let mut rig = Rig::new(WalSizes::new(8 * u64::from(BLOCK), 8).with_class(class));
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    let log = rig.add(7);
    let (extent, five) = in_spans(&mut rig, 5, 1);
    let before = rig.submitted();
    assert_eq!(
        rig.logs.append(&mut rig.io, &mut rig.x, log, &five),
        Err(RefusedError::too_large())
    );
    assert_eq!(rig.submitted(), before);
    assert_eq!(rig.x.holds(extent), Some(1), "no hold is kept");
    let _: bool = must(rig.x.release(extent), "release");
    let (whole, four) = in_spans(&mut rig, 4, 2);
    assert_eq!(rig.logs.append(&mut rig.io, &mut rig.x, log, &four), Ok(1));
    let _: bool = must(rig.x.release(whole), "release");
    rig.drive();
    let flushed = [Event::Landed { log, op: 1 }, Event::Flushed { log, op: 1 }];
    assert_eq!(rig.drain(), flushed);
    // The body was fed span by span: the entry reads back and verifies.
    let Some(into) = rig.x.take() else {
        fail(format_args!("no extent left to read into"))
    };
    let range = (into, 0, 4 * BLOCK);
    must(
        rig.logs.read(&mut rig.io, &mut rig.x, log, 1, range),
        "read",
    );
    let result = Ok(4 * BLOCK);
    assert_eq!(rig.settle(), vec![Event::Read { log, op: 1, result }]);
    let _: bool = must(rig.x.release(into), "release");
}

// A buffer its caller no longer holds is not sealed into, written from
// or read into.
#[test]
fn a_buffer_given_back_is_refused_as_an_extent() {
    let (mut rig, log) = Rig::with_log();
    let _: u64 = rig.append(log, 100, 1);
    let _: Vec<Event> = rig.settle();
    let (extent, spans) = rig.entry(100, 2);
    let _: bool = must(rig.x.release(extent), "release");
    let before = rig.submitted();
    let stale = Err(RefusedError::extent());
    assert_eq!(rig.logs.append(&mut rig.io, &mut rig.x, log, &spans), stale);
    assert_eq!(
        rig.logs.append_sealed(&mut rig.io, &mut rig.x, log, &spans),
        stale
    );
    assert_eq!(
        Plain::op(&rig.io.buf(extent.buf())[..64]),
        0,
        "nothing was sealed into it"
    );
    let into = (extent, 0, BLOCK);
    assert_eq!(
        rig.logs.read(&mut rig.io, &mut rig.x, log, 1, into),
        Err(RefusedError::extent())
    );
    assert_eq!(rig.submitted(), before);
    assert_eq!(rig.logs.usage().reads(), 0);
    assert_eq!(rig.logs.last(log), Ok(1));
}

// A parent is a checksum of the log's format: `Plain`'s has 64 bits, and
// an entry sealed after a wider one could not hold it. Taken, the log
// would flush that entry and be found without it.
#[test]
fn a_reset_refuses_a_parent_wider_than_the_formats_sum() {
    let (mut rig, log) = Rig::with_log();
    let wide = (1u128 << 64) | 5;
    assert_eq!(
        rig.logs.reset(&mut rig.io, &mut rig.x, log, 10, wide),
        Err(RefusedError::range())
    );
    assert_eq!(rig.settle(), vec![]);
    assert_eq!(
        (rig.logs.beginning(log), rig.logs.last(log)),
        (Ok(1), Ok(0))
    );
    // The widest that fits.
    let widest = u128::from(u64::MAX);
    assert_eq!(
        rig.logs.reset(&mut rig.io, &mut rig.x, log, 10, widest),
        Ok(())
    );
    assert_eq!(rig.settle(), vec![Event::Reset { log }]);
    assert_eq!(rig.append(log, 100, 1), 11);
    rig.drive();
    let flushed = [
        Event::Landed { log, op: 11 },
        Event::Flushed { log, op: 11 },
    ];
    assert_eq!(rig.drain(), flushed);
    let events = rig.reopen(Policy::Report);
    let (_, report) = opened(&events, log.slot());
    assert_eq!(
        (report.first(), report.prefix(), report.held()),
        (11, 11, false),
        "{report:?}"
    );
}

// A handle is its slot and the slot's generation: the next log of the
// slot has another.
#[test]
fn a_handle_names_its_slot_and_the_slots_generation() {
    let (mut rig, first) = Rig::with_log();
    assert_eq!((first.slot(), first.generation()), (0, 0));
    let other = rig.add(8);
    assert_eq!((other.slot(), other.generation()), (1, 0));
    must(rig.logs.remove(&mut rig.io, &mut rig.x, first), "remove");
    assert_eq!(rig.settle(), vec![Event::Removed { log: first }]);
    let second = rig.add(9);
    assert_eq!((second.slot(), second.generation()), (0, 1));
    assert_eq!(rig.logs.last(first), Err(RefusedError::stale()));
    assert_eq!(rig.logs.last(second), Ok(0));
    // A close is a generation of every slot.
    let events = rig.reopen(Policy::Report);
    let (found, _) = opened(&events, 0);
    assert_eq!((found.slot(), found.generation()), (0, 2));
    let (kept, _) = opened(&events, 1);
    assert_eq!((kept.slot(), kept.generation()), (1, 1));
    assert_eq!(rig.logs.last(second), Err(RefusedError::stale()));
    // And so is a loss of power: every handle is stale, for every call
    // that takes one.
    rig.power_loss();
    assert_eq!(rig.logs.flushed(found), Err(RefusedError::stale()));
    assert_eq!(rig.logs.beginning(found), Err(RefusedError::stale()));
    assert_eq!(rig.logs.record(kept).err(), Some(RefusedError::stale()));
}

// The set's tokens are a range from the base its user gave: a completion
// with a token outside it is not the set's, and is left for its owner.
#[test]
fn a_completion_outside_the_sets_range_of_tokens_is_not_its_own() {
    let mut rig = Rig::new(sizes().with_token_base(5000));
    let (base, tokens) = (rig.config.token_base(), rig.config.tokens());
    assert_eq!((base, tokens), (5000, 77));
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    let log = rig.add(7);
    let _: u64 = rig.append(log, 100, 1);
    for token in [0, base - 1, base + tokens, u64::MAX] {
        let foreign = Completion::new(Token::new(token), 0);
        let taken = rig.logs.on_completion(&mut rig.io, &mut rig.x, foreign);
        assert!(!taken, "{token}");
    }
    // Every operation of the set bears a token of its range.
    let within = rig
        .io
        .since(0)
        .all(|s| (base..base + tokens).contains(&s.token().get()));
    assert!(within);
    rig.drive();
    let flushed = [Event::Landed { log, op: 1 }, Event::Flushed { log, op: 1 }];
    assert_eq!(rig.drain(), flushed);
}
