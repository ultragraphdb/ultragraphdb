// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The scenarios of the log's explorations. Each is bounded by what its
//! logs hold when it starts, the operations a run asks and which (its
//! palette), the faults it may meet, and the departures from the first
//! order of completions, which also bound how many of the writes no sync
//! covered a power loss keeps. Every run ends with the pool closed,
//! opened and held to the model, the power lost, and the pool opened
//! again as it was.

use super::super::drive::{Act, How, Pre, Target};
use super::super::explore::Bounds;
use super::super::world::table_at;
use super::Wal;
use longshore_common::sim::DiskFaults;
use std::time::Duration;

/// Within `faults` faults and `orders` departures from the first order of
/// completions, for at most a quarter of an hour. The bound on states
/// counts every one generated, those merged away included, and is set
/// out of the way.
pub fn bounds(faults: u32, orders: u32) -> Bounds {
    Bounds::new()
        .faults(faults)
        .orders(orders)
        .timeout(Duration::from_secs(900))
        .states(2_000_000_000)
}

/// One log that holds an entry, appended to and truncated with its
/// writes in flight, on a disk that does nothing wrong, its completions
/// in any order within `orders` departures from the first.
pub fn in_flight(ops: u32, orders: u32) -> Wal {
    static PALETTE: [Act; 2] = [Act::Append, Act::Truncate];
    static BEFORE: [Pre; 2] = [Pre::Add(0), Pre::Append(0, 1)];
    let mut how = How::new(&PALETTE, &[0], ops);
    how.before = &BEFORE;
    Wal::new(how, bounds(0, orders))
}

/// One log that holds two entries, appended to, truncated and trimmed,
/// with the power lost or the process ended before any step, once.
pub fn crashes(ops: u32, orders: u32) -> Wal {
    static PALETTE: [Act; 3] = [Act::Append, Act::Truncate, Act::Trim];
    static BEFORE: [Pre; 2] = [Pre::Add(0), Pre::Append(0, 2)];
    let mut how = How::new(&PALETTE, &[0], ops);
    how.before = &BEFORE;
    how.power = true;
    how.exits = true;
    Wal::new(how, bounds(1, orders))
}

/// One log that holds an entry, appended to, truncated, repaired,
/// removed and added again, with the power lost once, and a hold that a
/// reopening finds left for the run to resolve, or not: it must be found
/// again.
pub fn holds(ops: u32, orders: u32) -> Wal {
    static PALETTE: [Act; 5] = [
        Act::Append,
        Act::Truncate,
        Act::Repair,
        Act::Remove,
        Act::Add,
    ];
    static BEFORE: [Pre; 2] = [Pre::Add(0), Pre::Append(0, 1)];
    let mut how = How::new(&PALETTE, &[0], ops);
    how.before = &BEFORE;
    how.power = true;
    how.keep_holds = true;
    Wal::new(how, bounds(1, orders))
}

/// The third log, alone in its block of the table, with three entries
/// flushed, held when the exploration starts: short, for its second entry
/// was damaged on the medium, and for its table block, a copy of which
/// did not verify. Its user repairs it, truncates it at its prefix or
/// below, and appends to it once it is open again, with the power lost,
/// the process ended or a sync failed once, anywhere: until its user
/// ends the hold it is found held again, for no fewer reasons (W12).
pub fn held(ops: u32, orders: u32) -> Wal {
    static PALETTE: [Act; 3] = [Act::Repair, Act::Truncate, Act::Append];
    static BEFORE: [Pre; 4] = [
        Pre::Add(2),
        Pre::Append(2, 3),
        Pre::Damage(2, 2),
        Pre::Flip(table_at(0, 1) + 9),
    ];
    let mut how = How::new(&PALETTE, &[2], ops);
    how.before = &BEFORE;
    how.power = true;
    how.exits = true;
    how.keep_holds = true;
    how.faults = DiskFaults::NONE.with_sync_fail(1);
    Wal::new(how, bounds(1, orders))
}

/// One log that holds an entry, appended to and truncated, with one sync
/// that fails: the set is poisoned, closed and opened again, and what
/// that opening reports must outlast a power loss.
pub fn failed_syncs(ops: u32, orders: u32) -> Wal {
    static PALETTE: [Act; 2] = [Act::Append, Act::Truncate];
    static BEFORE: [Pre; 2] = [Pre::Add(0), Pre::Append(0, 1)];
    let mut how = How::new(&PALETTE, &[0], ops);
    how.before = &BEFORE;
    how.faults = DiskFaults::NONE.with_sync_fail(1);
    Wal::new(how, bounds(1, orders))
}

/// One log that holds an entry, with entries of two blocks, appended to
/// and truncated, with one write torn and reported, or the power lost
/// once, which may leave the first block of a write and not the second.
pub fn torn(ops: u32, orders: u32) -> Wal {
    static PALETTE: [Act; 2] = [Act::Append, Act::Truncate];
    static BEFORE: [Pre; 2] = [Pre::Add(0), Pre::Append(0, 1)];
    let mut how = How::new(&PALETTE, &[0], ops);
    how.before = &BEFORE;
    how.wide = true;
    how.power = true;
    how.faults = DiskFaults::NONE.with_torn_reported(1);
    Wal::new(how, bounds(1, orders))
}

/// One slot whose log, which has a record, is removed and added again,
/// reset, appended to, and given a record, with the power lost or the
/// process ended before any step, once.
pub fn changes(ops: u32, orders: u32) -> Wal {
    static PALETTE: [Act; 5] = [Act::Add, Act::Remove, Act::Record, Act::Reset, Act::Append];
    static BEFORE: [Pre; 3] = [Pre::Add(0), Pre::Append(0, 1), Pre::Record(0)];
    let mut how = How::new(&PALETTE, &[0], ops);
    how.before = &BEFORE;
    how.power = true;
    how.exits = true;
    Wal::new(how, bounds(1, orders))
}

/// Every chunk of the pool owned, and the first log's two full: that log
/// trimmed and appended to, with the power lost once. A chunk it drops
/// is the only one it can take, once the barrier that wrote its entry
/// without the chunk has completed.
pub fn quota(ops: u32, orders: u32) -> Wal {
    static PALETTE: [Act; 2] = [Act::Trim, Act::Append];
    static BEFORE: [Pre; 6] = [
        Pre::Add(0),
        Pre::Add(1),
        Pre::Add(2),
        Pre::Append(0, 4),
        Pre::Append(1, 3),
        Pre::Append(2, 3),
    ];
    let mut how = How::new(&PALETTE, &[0], ops);
    how.before = &BEFORE;
    how.power = true;
    Wal::new(how, bounds(1, orders))
}

/// Three logs with entries, the pool closed and one bit of it flipped:
/// in a copy of its header, of a block of its table or of a record, or
/// in an entry; then two of the logs truncated, removed and added again,
/// appended to or left as they are, with a hold left for the run to
/// resolve.
pub fn bits(ops: u32) -> Wal {
    static PALETTE: [Act; 5] = [Act::Flip, Act::Truncate, Act::Remove, Act::Add, Act::Append];
    static FLIPS: [Target; 4] = [Target::Header, Target::Table, Target::Record, Target::Entry];
    static BEFORE: [Pre; 6] = [
        Pre::Add(0),
        Pre::Add(1),
        Pre::Add(2),
        Pre::Append(0, 2),
        Pre::Append(1, 1),
        Pre::Append(2, 1),
    ];
    let mut how = How::new(&PALETTE, &[0, 2], ops);
    how.before = &BEFORE;
    how.flips = &FLIPS;
    how.keep_holds = true;
    Wal::new(how, bounds(0, 0))
}

/// A chunk the first log trimmed away and the third then took, and a bit
/// flipped in a copy of a block of the table: where it is the newer copy
/// of the first log's block, that log is found as it was before its
/// trim, naming a chunk that is the third's. Its user then repairs it,
/// truncates it or removes it, and the third log is appended to: no
/// repair reaches that chunk, and nothing frees it.
pub fn stale_table(ops: u32) -> Wal {
    static PALETTE: [Act; 5] = [
        Act::Flip,
        Act::Repair,
        Act::Truncate,
        Act::Remove,
        Act::Append,
    ];
    static FLIPS: [Target; 1] = [Target::Table];
    static BEFORE: [Pre; 10] = [
        Pre::Add(0),
        Pre::Add(1),
        Pre::Add(2),
        Pre::Append(0, 3),
        Pre::Append(1, 3),
        Pre::Append(2, 3),
        Pre::Trim(0, 2),
        Pre::Append(2, 1),
        Pre::Trim(2, 2),
        Pre::Append(2, 1),
    ];
    let mut how = How::new(&PALETTE, &[0, 2], ops);
    how.before = &BEFORE;
    how.flips = &FLIPS;
    how.keep_holds = true;
    Wal::new(how, bounds(0, 0))
}

/// One open log whose one entry has a bit flipped on the medium,
/// appended to and repaired with that entry again, with one sync that
/// fails.
pub fn repair_open(ops: u32, orders: u32) -> Wal {
    static PALETTE: [Act; 2] = [Act::Append, Act::Repair];
    static BEFORE: [Pre; 3] = [Pre::Add(0), Pre::Append(0, 1), Pre::Damage(0, 1)];
    let mut how = How::new(&PALETTE, &[0], ops);
    how.before = &BEFORE;
    how.faults = DiskFaults::NONE.with_sync_fail(1);
    Wal::new(how, bounds(1, orders))
}

/// The three logs of the pool, two in one block of the table and one in
/// another, appended to side by side, with the power lost once: a
/// barrier cut by it leaves each log's entry old or new.
pub fn three_logs(ops: u32, orders: u32) -> Wal {
    static PALETTE: [Act; 1] = [Act::Append];
    static BEFORE: [Pre; 3] = [Pre::Add(0), Pre::Add(1), Pre::Add(2)];
    let mut how = How::new(&PALETTE, &[0, 1, 2], ops);
    how.before = &BEFORE;
    how.power = true;
    Wal::new(how, bounds(1, orders))
}

/// Two logs in one block of the table, found by an opening with a chunk
/// each, the second's full: appended to, trimmed, read, and the pool
/// closed and opened again, on a disk that does nothing wrong.
pub fn reopened(ops: u32, orders: u32) -> Wal {
    static PALETTE: [Act; 4] = [Act::Append, Act::Trim, Act::Read, Act::Restart];
    static BEFORE: [Pre; 5] = [
        Pre::Add(0),
        Pre::Add(1),
        Pre::Append(0, 1),
        Pre::Append(1, 2),
        Pre::Restart,
    ];
    let mut how = How::new(&PALETTE, &[0, 1], ops);
    how.before = &BEFORE;
    Wal::new(how, bounds(0, orders))
}
