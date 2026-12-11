// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Marks and repairs (contract C7): the mark a repair of an open log is
//! written under, the prefix a mark keeps when its log is found held
//! again, the room the table gives a held log's repair, and the hold a
//! last repair does not end.

use super::probe::{
    TABLE_AT, block_of, close, closed, fill, flip, mark_written, repair_with, rewritten, sum_of,
    try_append, with_wide_log, written,
};
use super::rig::{BLOCK, Rig, opened};
use longshore_file::check::Kind;
use ultragraphdb_transactions_wal::{Copies, Event, Policy, RefusedError};

/// The mark `repairing` of an entry of the table.
const REPAIRING: u32 = 8;
/// The mark of a log held for ops missing or unjudged.
const SHORT: u32 = 1;

// C7: an open log's repair is written under the mark `repairing`.
#[test]
fn an_opening_writes_again_what_a_repair_of_an_open_log_was_writing() {
    let (mut rig, log) = Rig::with_log();
    fill(&mut rig, log, 3);
    let parent = sum_of(&mut rig, log, 1);
    let from = rig.submitted();
    assert_eq!(repair_with(&mut rig, log, (100, 2), 2, parent), Ok(()));
    // The mark's barrier completes, and the entry's write is submitted.
    for _ in 0..20 {
        if written(&rig, from, Kind::WriteSpans).is_empty() {
            rig.turn();
        }
    }
    assert_eq!(written(&rig, from, Kind::WriteSpans), vec![block_of(2)]);
    assert_eq!(rig.count(from, Kind::Sync), 1);
    assert_eq!(mark_written(&mut rig, from, log.slot()), (REPAIRING, 1));
    rig.power_loss();
    let opening = rig.submitted();
    let events = rig.open(Policy::Report);
    let (_, report) = opened(&events, log.slot());
    assert_eq!((report.held(), report.prefix()), (false, 3), "{report:?}");
    // Its table shows op 3 flushed, and ops 2 and 3 are written all the
    // same: the sync that would have covered the repair never ran.
    assert_eq!(rewritten(&rig, opening), vec![block_of(2), block_of(3)]);
    assert_eq!(mark_written(&mut rig, opening, log.slot()), (0, 0));
    let next = rig.submitted();
    let _: Vec<Event> = rig.reopen(Policy::Report);
    assert_eq!(rewritten(&rig, next), Vec::<u64>::new());
}

// C7: an opening that finds a mark keeps the lower prefix.
#[test]
fn a_log_found_held_again_keeps_the_lower_prefix_of_its_mark() {
    let (mut rig, log) = closed(5);
    flip(&mut rig, block_of(4), 90, 2);
    let first = rig.submitted();
    let events = rig.open(Policy::Report);
    let (_, report) = opened(&events, log.slot());
    assert_eq!((report.held(), report.prefix()), (true, 3), "{report:?}");
    assert_eq!(mark_written(&mut rig, first, log.slot()), (SHORT, 3));
    close(&mut rig);
    // The disk loses an op below the prefix that was marked.
    flip(&mut rig, block_of(2), 90, 2);
    let second = rig.submitted();
    let again = rig.open(Policy::Report);
    let (held, lower) = opened(&again, log.slot());
    assert_eq!((lower.held(), lower.prefix()), (true, 1), "{lower:?}");
    assert_eq!(mark_written(&mut rig, second, log.slot()), (SHORT, 1));
    // Op 2 is repaired, and the walk goes on over op 3 to the lost op 4.
    let parent = sum_of(&mut rig, held, 1);
    assert_eq!(repair_with(&mut rig, held, (100, 2), 2, parent), Ok(()));
    let repaired = Event::Repaired {
        log: held,
        prefix: 3,
    };
    assert_eq!(rig.settle(), vec![repaired]);
    close(&mut rig);
    // The next opening finds the prefix it first found, and writes again
    // what lies above the lower one.
    let third = rig.submitted();
    let last = rig.open(Policy::Report);
    let (_, found) = opened(&last, log.slot());
    assert_eq!((found.held(), found.prefix()), (true, 3), "{found:?}");
    assert_eq!(rewritten(&rig, third), vec![block_of(2), block_of(3)]);
}

// C7, W6: a repair that would end beyond its chunk's `used` is refused.
#[test]
fn a_repair_that_would_end_beyond_its_chunks_used_blocks_is_refused() {
    // Eight entries of a block fill the first chunk; op 9 opens the next.
    let (mut rig, log) = closed(9);
    flip(&mut rig, block_of(8), 90, 2);
    let events = rig.open(Policy::Report);
    let (held, report) = opened(&events, log.slot());
    assert_eq!((report.prefix(), report.missing()), (7, Some((8, 9))));
    let parent = sum_of(&mut rig, held, 7);
    // An op 8 of two blocks chains to op 7, and its chunk has one left.
    let from = rig.submitted();
    let wide = (BLOCK + 100, 8);
    assert_eq!(
        repair_with(&mut rig, held, wide, 8, parent),
        Err(RefusedError::chain())
    );
    assert_eq!(rig.submitted(), from, "nothing is written of it");
    assert_eq!(repair_with(&mut rig, held, (100, 8), 8, parent), Ok(()));
    let repaired = Event::Repaired {
        log: held,
        prefix: 9,
    };
    assert_eq!(rig.settle(), vec![repaired]);
}

// C7, W6: a repair that would end beyond `t`'s place is refused.
#[test]
fn a_repair_that_would_end_beyond_the_targets_place_is_refused() {
    // An entry of three blocks is too large for the two before the
    // target's place, and is not op `t`.
    let (mut rig, log) = with_wide_log();
    fill(&mut rig, log, 5);
    close(&mut rig);
    flip(&mut rig, block_of(4), 90, 2);
    let events = rig.open(Policy::Report);
    let (held, report) = opened(&events, log.slot());
    assert_eq!((report.prefix(), report.missing()), (3, Some((4, 5))));
    let parent = sum_of(&mut rig, held, 3);
    let from = rig.submitted();
    let wide = (2 * BLOCK + 100, 4);
    assert_eq!(
        repair_with(&mut rig, held, wide, 4, parent),
        Err(RefusedError::chain())
    );
    assert_eq!(rig.submitted(), from, "nothing is written of it");
    assert_eq!(repair_with(&mut rig, held, (100, 4), 4, parent), Ok(()));
    let repaired = Event::Repaired {
        log: held,
        prefix: 5,
    };
    assert_eq!(rig.settle(), vec![repaired]);
}

// C7, W12: its last repair does not open a log held for its table block.
#[test]
fn the_last_repair_of_a_log_held_for_its_table_block_too_leaves_it_held() {
    for copy in TABLE_AT {
        let (mut rig, log) = closed(5);
        flip(&mut rig, block_of(3), 90, 2);
        flip(&mut rig, copy, 200, 5);
        let events = rig.open(Policy::Report);
        let (held, report) = opened(&events, log.slot());
        assert!(report.held() && report.table() == Copies::One, "{report:?}");
        assert_eq!((report.prefix(), report.target()), (2, 5), "{report:?}");
        let parent = sum_of(&mut rig, held, 2);
        assert_eq!(repair_with(&mut rig, held, (100, 3), 3, parent), Ok(()));
        let repaired = Event::Repaired {
            log: held,
            prefix: 5,
        };
        assert_eq!(rig.settle(), vec![repaired]);
        // Whole to its target, and held: the copy of its table block that
        // was read may be the older.
        assert_eq!(try_append(&mut rig, held, 6), Err(RefusedError::held()));
        let next = rig.reopen(Policy::Report);
        let (still, whole) = opened(&next, log.slot());
        assert!(whole.held(), "{whole:?}");
        assert_eq!((whole.prefix(), whole.table()), (5, Copies::Two));
        assert_eq!((whole.missing(), whole.unjudged()), (None, None));
        // Its user ends the hold.
        assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, still, 5), Ok(()));
        let ended = rig.settle();
        assert!(
            ended.contains(&Event::Truncated { log: still }),
            "{ended:?}"
        );
        assert_eq!(try_append(&mut rig, still, 6), Ok(6));
    }
}
