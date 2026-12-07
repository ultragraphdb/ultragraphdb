// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The review's findings on a chunk named twice (C7): two logs whose
//! table entries name one chunk, neither claim in doubt, because the
//! drive lost a write of a table block in silence.

use super::super::rig::{opened, Rig, BLOCK};
use super::close;
use longshore_common::sim::PlacedFault;
use longshore_file::check::{must, Kind};
use longshore_wal::raw::{part_at, Part};
use longshore_wal::{Event, Log, LogClass, Policy, WalSizes};

fn two_classes() -> WalSizes {
    let class = LogClass::new(1, 2 * BLOCK, 6 * u64::from(BLOCK)).with_chunks(2);
    WalSizes::new(8 * u64::from(BLOCK), 4)
        .with_class(class)
        .with_class(class)
}

/// The chunks the appends' writes went into since the `from`-th
/// operation, in order.
fn chunks_written(rig: &Rig, from: u64) -> Vec<u32> {
    let mut chunks = Vec::new();
    for s in rig.io.since(from) {
        if let (Kind::WriteSpans, _, Some(off)) = s.describe() {
            if let Some(Part::Chunk(chunk)) = part_at(&rig.config, off / u64::from(BLOCK)) {
                chunks.push(chunk);
            }
        }
    }
    chunks
}

/// R3: a chunk named twice by two logs neither in doubt.
#[test]
fn r3_a_conflict_found_in_the_first_pass_empties_both_chains() {
    let mut rig = Rig::new(two_classes());
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    let a = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 7), "add");
    let _ = rig.settle();
    let b = must(rig.logs.add(&mut rig.io, &mut rig.x, 1, 7 + 1), "add");
    let _ = rig.settle();
    assert_eq!((a.slot(), b.slot()), (0, 1));
    for fill in 1..=5 {
        let _ = rig.append(a, 2 * BLOCK, fill);
        let _ = rig.settle();
    }
    // A: chunks [0, 1]. Its truncation's table write is lost in silence.
    let n = rig.io.submitted();
    rig.io
        .inner_mut()
        .place_disk_fault(n + 1, PlacedFault::LostSilent);
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, a, 4), Ok(()));
    let ev = rig.settle();
    assert_eq!(ev, vec![Event::Truncated { log: a }]);
    eprintln!("R3 lost op: {:?}", rig.io.at(n).map(|s| s.describe()));
    // B: fills chunk 2, goes on in 3, trims 2 away, fills 3, and takes chunk 1.
    // identity 8 entries: Rig::entry seals with the log's identity on append.
    for fill in 1..=5 {
        let _ = rig.append(b, 2 * BLOCK, fill);
        let _ = rig.settle();
    }
    assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, b, 4), Ok(()));
    let _ = rig.settle();
    for fill in 6..=9 {
        let _ = rig.append(b, 2 * BLOCK, fill);
        let _ = rig.settle();
    }
    assert_eq!(rig.logs.last(b), Ok(9));
    let _ = close(&mut rig);
    let events = rig.open(Policy::Report);
    eprintln!("R3 open: {events:?}");
    let (a2, ra) = opened(&events, 0);
    let (b2, rb) = opened(&events, 1);
    assert!(ra.held() && ra.conflict() && rb.held() && rb.conflict());
    eprintln!(
        "R3 A prefix {} (contract: 4), B prefix {} (contract: 8)",
        ra.prefix(),
        rb.prefix()
    );
    assert_eq!((ra.prefix(), rb.prefix()), (4, 8));
    // quota leak: A accepted at its prefix, and what it can append
    // counted. A truncation at or below the prefix ends a hold (C7).
    let t = rig.logs.truncate(&mut rig.io, &mut rig.x, a2, 4);
    eprintln!("R3 truncate(A, 4) = {t:?}");
    assert_eq!(t, Ok(()));
    assert_eq!(rig.settle(), [Event::Truncated { log: a2 }]);
    assert_eq!(rig.logs.remove(&mut rig.io, &mut rig.x, b2), Ok(()));
    let ev = rig.settle();
    eprintln!("R3 remove B: {ev:?}");
    // A's chain is its chunk 0, full with ops 1 to 4; its quota of two
    // takes one chunk more, four entries of two blocks: ops 5 to 8, and
    // then the quota is reached. The chunk named twice is no one's and
    // counts in no quota (C7).
    let mut taken = Vec::new();
    let mut refusal = None;
    for fill in 1..=8u8 {
        let (extent, spans) = rig.entry(2 * BLOCK, fill);
        let r = rig.logs.append(&mut rig.io, &mut rig.x, a2, &spans);
        let _ = rig.x.release(extent);
        let _ = rig.settle();
        match r {
            Ok(op) => taken.push(op),
            Err(e) => {
                refusal = Some(e);
                break;
            }
        }
    }
    eprintln!("R3 A appended {taken:?}, then {refusal:?}");
    assert_eq!(taken, [5, 6, 7, 8]);
    assert_eq!(refusal, Some(longshore_wal::Refused::Full));
}

/// The pool of R3 with the conflict made and found by one opening, and
/// closed: log A in slot 0 names chunks 0 and 1 with ops 1 to 5, log B in
/// slot 1 chunks 3 and 1 with ops 5 to 9.
fn conflicted() -> (Rig, Log, Log) {
    let mut rig = Rig::new(two_classes());
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    let a = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 7), "add");
    let _ = rig.settle();
    let b = must(rig.logs.add(&mut rig.io, &mut rig.x, 1, 7 + 1), "add");
    let _ = rig.settle();
    for fill in 1..=5 {
        let _ = rig.append(a, 2 * BLOCK, fill);
        let _ = rig.settle();
    }
    let n = rig.io.submitted();
    rig.io
        .inner_mut()
        .place_disk_fault(n + 1, PlacedFault::LostSilent);
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, a, 4), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Truncated { log: a }]);
    for fill in 1..=5 {
        let _ = rig.append(b, 2 * BLOCK, fill);
        let _ = rig.settle();
    }
    assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, b, 4), Ok(()));
    let _ = rig.settle();
    for fill in 6..=9 {
        let _ = rig.append(b, 2 * BLOCK, fill);
        let _ = rig.settle();
    }
    assert_eq!(rig.logs.last(b), Ok(9));
    let _ = close(&mut rig);
    let events = rig.open(Policy::Report);
    let (_, ra) = opened(&events, 0);
    let (_, rb) = opened(&events, 1);
    assert!(ra.held() && ra.conflict() && rb.held() && rb.conflict());
    let _ = close(&mut rig);
    (rig, a, b)
}

/// R3b: a chunk named twice by two logs neither in doubt: the next
/// opening finds both held again; truncated at their prefixes, both are
/// open at the opening after, and each appends into a chunk the other
/// does not own, as the opening after that finds them.
#[test]
fn r3b_the_next_opening_after_a_conflict() {
    let (mut rig, _, _) = conflicted();
    let events = rig.open(Policy::Report);
    let (a3, ra) = opened(&events, 0);
    let (b3, rb) = opened(&events, 1);
    assert!(ra.held() && ra.conflict() && rb.held() && rb.conflict());
    assert_eq!((ra.prefix(), rb.prefix()), (4, 8));
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, a3, 4), Ok(()));
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, b3, 8), Ok(()));
    let ev = rig.settle();
    assert!(ev.contains(&Event::Truncated { log: a3 }), "{ev:?}");
    assert!(ev.contains(&Event::Truncated { log: b3 }), "{ev:?}");
    // The chunk both named is kept until the set is opened again.
    let events = rig.reopen(Policy::Report);
    let (a3, ra) = opened(&events, 0);
    let (b3, rb) = opened(&events, 1);
    assert!(!ra.held() && !rb.held(), "{ra:?} {rb:?}");
    // A's chunk 0 holds its four entries, B's chunk 3 its four: each
    // next entry opens a chunk.
    let n = rig.io.submitted();
    assert_eq!(rig.append(a3, 2 * BLOCK, 9), 5);
    let _ = rig.settle();
    let m = rig.io.submitted();
    assert_eq!(rig.append(b3, 2 * BLOCK, 9), 9);
    let _ = rig.settle();
    let mut into_a = chunks_written(&rig, n);
    let into_b = chunks_written(&rig, m);
    into_a.truncate(into_a.len().saturating_sub(into_b.len()));
    assert_eq!(
        (into_a.len(), into_b.len()),
        (1, 1),
        "{into_a:?} {into_b:?}"
    );
    assert!(into_a[0] != into_b[0], "{into_a:?} {into_b:?}");
    assert!(![0, 3].contains(&into_a[0]) && ![0, 3].contains(&into_b[0]));
    let events = rig.reopen(Policy::Report);
    let (_, ra) = opened(&events, 0);
    let (_, rb) = opened(&events, 1);
    assert!(!ra.held() && !rb.held(), "{ra:?} {rb:?}");
    assert_eq!((ra.first(), ra.prefix(), ra.flushed()), (1, 5, 5));
    assert_eq!((rb.first(), rb.prefix(), rb.flushed()), (5, 9, 9));
}

fn three() -> WalSizes {
    let class = LogClass::new(1, 2 * BLOCK, 6 * u64::from(BLOCK)).with_chunks(3);
    WalSizes::new(8 * u64::from(BLOCK), 6)
        .with_class(class)
        .with_class(class)
}

/// R12: the chunks after a claimer's cut are not kept: a held log reset
/// gives up every chunk it owns, and its next append goes into one no
/// other log's entry names.
#[test]
fn r12_chunks_after_a_claimers_cut_are_free() {
    let mut rig = Rig::new(three());
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    let b = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 7), "add");
    let _ = rig.settle();
    let a = must(rig.logs.add(&mut rig.io, &mut rig.x, 1, 8), "add");
    let _ = rig.settle();
    let put = |rig: &mut Rig, log: Log, n: u8| {
        for fill in 1..=n {
            let _ = rig.append(log, 2 * BLOCK, fill);
            let _ = rig.settle();
        }
    };
    put(&mut rig, b, 1); // B: chunk 0
    put(&mut rig, a, 9); // A: chunks 1, 2, 3
    let n = rig.io.submitted();
    rig.io
        .inner_mut()
        .place_disk_fault(n + 1, PlacedFault::LostSilent);
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, a, 4), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Truncated { log: a }]);
    put(&mut rig, b, 8); // B: 0 full (4), 4 (4 more), 9th entry in 5
    assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, b, 4), Ok(())); // drops chunk 0
    let _ = rig.settle();
    put(&mut rig, b, 4); // fills 5 (entries 9..12); 13th takes chunk 0
    assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, b, 8), Ok(())); // drops chunk 4
    let _ = rig.settle();
    put(&mut rig, b, 4); // fills 0 (13..16); 17th takes the next free from cursor 1: chunk 2
    assert_eq!(rig.logs.last(b), Ok(17));
    let _ = close(&mut rig);
    let events = rig.open(Policy::Report);
    let (b2, rb) = opened(&events, 0);
    let (_a2, ra) = opened(&events, 1);
    assert!(ra.held() && rb.held() && ra.conflict() && rb.conflict());
    // A stays held, unresolved: its entry on disk names chunks 1, 2, 3,
    // and B's names 5, 0, 2. A's chain is cut before chunk 2, B's too;
    // chunk 2 is no one's and 3, after A's cut, is kept. Chunk 4 is free.
    assert_eq!(rig.logs.usage().chunks_free(), 1);
    assert_eq!(
        rig.logs.reset(&mut rig.io, &mut rig.x, b2, rb.target(), 0),
        Ok(())
    );
    let _ = rig.settle();
    // B gave up 5 and 0, which are free once the reset's barrier is
    // done; 2 and 3 stay kept until the set is opened again.
    assert_eq!(rig.logs.usage().chunks_free(), 3);
    let n = rig.io.submitted();
    let _ = rig.append(b2, 2 * BLOCK, 1);
    let _ = rig.settle();
    let into = chunks_written(&rig, n);
    assert_eq!(into.len(), 1, "{into:?}");
    assert!([0, 4, 5].contains(&into[0]), "a chunk not free: {into:?}");
    assert_eq!(rig.logs.usage().chunks_free(), 2);
}

/// A chunk named twice found after a claimer's first conflict (C7): log B
/// in slot 2 names chunks 0 and 1 in an entry a lost table write left on
/// disk; log A in slot 1 has since taken chunk 0, log C in slot 0 chunk
/// 1, none in doubt. Judged in slot order C, A, B, chunk 1 is named by B
/// and C as chunk 0 is by B and A: all three logs are held for a
/// conflict, whatever the order their slots give.
#[test]
fn a_chunk_named_twice_after_a_claimers_conflict_holds_its_owner() {
    let class = LogClass::new(1, 2 * BLOCK, 6 * u64::from(BLOCK)).with_chunks(2);
    let sizes = WalSizes::new(8 * u64::from(BLOCK), 6)
        .with_class(class)
        .with_class(class)
        .with_class(class);
    let mut rig = Rig::new(sizes);
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    let add = |rig: &mut Rig, class: u32| {
        let log = must(
            rig.logs
                .add(&mut rig.io, &mut rig.x, class, 7 + u64::from(class)),
            "add",
        );
        let _ = rig.settle();
        log
    };
    let (c, a, b) = (add(&mut rig, 0), add(&mut rig, 1), add(&mut rig, 2));
    assert_eq!((c.slot(), a.slot(), b.slot()), (0, 1, 2));
    let put = |rig: &mut Rig, log: Log, fills: core::ops::RangeInclusive<u8>| {
        for fill in fills {
            let _ = rig.append(log, 2 * BLOCK, fill);
            let _ = rig.settle();
        }
    };
    put(&mut rig, b, 1..=5); // B: chunks 0 and 1
    let n = rig.io.submitted();
    rig.io
        .inner_mut()
        .place_disk_fault(n + 1, PlacedFault::LostSilent);
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, b, 0), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Truncated { log: b }]);
    put(&mut rig, a, 1..=5); // A: chunks 2 and 3
    put(&mut rig, c, 1..=5); // C: chunks 4 and 5
    put(&mut rig, a, 6..=8); // A fills chunk 3
    assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, a, 4), Ok(())); // drops chunk 2
    let _ = rig.settle();
    let n = rig.io.submitted();
    put(&mut rig, a, 9..=9); // A takes chunk 0
    assert_eq!(chunks_written(&rig, n), vec![0]);
    put(&mut rig, c, 6..=8); // C fills chunk 5
    assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, c, 4), Ok(())); // drops chunk 4
    let _ = rig.settle();
    let n = rig.io.submitted();
    put(&mut rig, c, 9..=9); // C takes chunk 1
    assert_eq!(chunks_written(&rig, n), vec![1]);
    let _ = close(&mut rig);
    let events = rig.open(Policy::Report);
    let (_, rc) = opened(&events, 0);
    let (_, ra) = opened(&events, 1);
    let (_, rb) = opened(&events, 2);
    assert!(ra.held() && ra.conflict(), "{ra:?}");
    assert!(rb.held() && rb.conflict(), "{rb:?}");
    assert!(rc.held() && rc.conflict(), "{rc:?}");
}
