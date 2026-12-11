// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A chunk that two entries of the table name (contract C7): it is the
//! log's whose claim is not in doubt, the other log's chain is cut before
//! it, and the chunks from the cut on that no other log owns are neither
//! that log's nor free while the set is open, since its entry on disk
//! names them still.

use super::rig::{BLOCK, Rig, opened};
use longshore_file::check::must;
use ultragraphdb_transactions_wal::{Event, Log, LogClass, Policy, WalSizes};

/// Three logs of two chunks each in a pool of six, two entries to a
/// chunk; two of the logs in one block of the table, the third, of
/// another class, in another.
fn small() -> WalSizes {
    let block = u64::from(BLOCK);
    let class = |logs: u32| {
        LogClass::new(logs, BLOCK, 2 * block)
            .with_chunks(2)
            .with_entries(8)
    };
    WalSizes::new(2 * block, 6)
        .with_class(class(2))
        .with_class(class(1))
}

/// Append `count` entries of one block to `log`, each flushed.
fn fill(rig: &mut Rig, log: Log, count: u8) {
    for n in 0..count {
        let _: u64 = rig.append(log, 100, n + 1);
        let _: Vec<Event> = rig.settle();
    }
}

/// A pool in which the first log trimmed its first chunk away and the
/// third log then took it, closed, with a bit flipped in copy `copy` of
/// the first log's block of the table; and the three logs.
fn retaken(copy: u64) -> (Rig, [Log; 3]) {
    let mut rig = Rig::new(small());
    must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
    assert_eq!(rig.settle(), vec![Event::Ready]);
    let a = rig.add(7);
    let b = rig.add(8);
    let c = must(rig.logs.add(&mut rig.io, &mut rig.x, 1, 9), "add");
    assert_eq!(rig.settle(), vec![Event::Added { log: c }]);
    // Every chunk is owned: the first log's are the pool's first two.
    for log in [a, b, c] {
        fill(&mut rig, log, 3);
    }
    assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, a, 2), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Trimmed { log: a }]);
    // The third log fills its second chunk, drops its first, and takes
    // the chunk the first log dropped.
    fill(&mut rig, c, 1);
    assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, c, 2), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Trimmed { log: c }]);
    fill(&mut rig, c, 1);
    assert_eq!(rig.logs.usage().chunks_free(), 1);
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
    let _: Vec<Event> = rig.settle();
    // The pool's own blocks lie on either side of its chunks: a header,
    // two blocks of the table and a record a log.
    let chunks = 6 * 2 * u64::from(BLOCK);
    let side = (rig.config.pool_bytes() - chunks) / 2;
    let at = copy * (side + chunks) + u64::from(BLOCK) + 200;
    must(
        rig.io.inner_mut().corrupt_medium_bit("/pool", at, 5),
        "a bit",
    );
    (rig, [a, b, c])
}

#[test]
fn the_chunks_after_a_held_logs_cut_are_no_logs_and_not_free() {
    let mut stale = 0;
    for copy in 0..2 {
        let (mut rig, [a, _, c]) = retaken(copy);
        let events = rig.open(Policy::Report);
        let (_, third) = opened(&events, c.slot());
        assert_eq!((third.held(), third.prefix()), (false, 5), "{third:?}");
        let (_, first) = opened(&events, a.slot());
        assert!(first.held(), "{first:?}");
        if first.first() == 3 {
            // Found through the copy its trim wrote: nothing is named
            // twice, and the one chunk no log holds is free.
            assert!(!first.conflict(), "{first:?}");
            assert_eq!(rig.logs.usage().chunks_free(), 1);
            continue;
        }
        // Found as it was before its trim: its first chunk is the third
        // log's now, and its chain is cut before it.
        stale += 1;
        assert!(first.conflict(), "{first:?}");
        assert_eq!((first.first(), first.prefix()), (1, 0), "{first:?}");
        // Its second chunk, which its entry on disk names still, is not
        // free: only the chunk the third log dropped is.
        assert_eq!(rig.logs.usage().chunks_free(), 1);
    }
    assert_eq!(stale, 1, "one copy of the block is the one before the trim");
}
