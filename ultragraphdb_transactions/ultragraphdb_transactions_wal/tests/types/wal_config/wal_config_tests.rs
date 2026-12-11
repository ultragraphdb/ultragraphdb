// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The tests of the plan (`src/types/wal_config/mod.rs`, contract C2): what it adds and what it
//! refuses.

use crate::utils_test::must::must;
use crate::utils_test::plan::{BLOCK, class, refused_with, sizes};
use crate::utils_test::probe::try_append;
use longshore_common::sim::{Faults, SimIo};
use longshore_file::check::Kind;
use ultragraphdb_tool_bdd::{Context, TestResult};
use ultragraphdb_transactions_wal::{
    ConfigError, Event, Limits, LogClass, RefusedError, TestRig, WalConfig, WalSizes,
};

// From `units/plan.rs`:
// The plan: what it adds and what it refuses (contract C2).

const EXTENT: u32 = 16 * BLOCK;

fn limits() -> Limits {
    Limits::BASE
        .with_buffers(1)
        .with_buffer_size(EXTENT)
        .with_small_buffer_size(1024)
        .with_aligned_buffers(8)
        .with_aligned_buffer_size(EXTENT)
        .with_block_size(BLOCK)
}

/// The plan for `sizes`, which must be taken.
fn planned(sizes: WalSizes) -> TestResult<(Limits, WalConfig)> {
    WalConfig::plan(limits(), sizes).context("a plan")
}

/// Why the plan refuses `sizes`; `None` when it takes them.
fn refused(sizes: WalSizes) -> Option<ConfigError> {
    WalConfig::plan(limits(), sizes).err()
}

#[test]
fn the_plan_adds_the_sets_own_buffers_and_file() -> TestResult {
    let (limits_after, config) = planned(sizes())?;
    // Two logs: one table block and two records staged, which fit one
    // extent; a buffer of zeros; one to scan with for each of the four
    // reads planned by default.
    assert_eq!(config.own_extents(), 6);
    assert_eq!(limits_after.aligned_buffers(), 8 + 6);
    let (one_read, one) = planned(sizes().with_reads(1))?;
    assert_eq!(one.own_extents(), 3);
    assert_eq!(one_read.aligned_buffers(), 8 + 3);
    assert_eq!(limits_after.files_max(), limits().files_max() + 2);
    // On either side of the eight chunks of eight blocks: a header block,
    // a copy of the one table block and a record a log.
    assert_eq!(config.pool_bytes(), u64::from(BLOCK) * (2 + 2 + 4 + 64));
    // Tokens from 0 by default; how many is the next test's.
    assert_eq!(config.token_base(), 0);
    Ok(())
}

// C2's table: an operation for each entry write and each read in flight,
// a record write a log, a barrier's table writes and its sync.
#[test]
fn the_plan_adds_an_operation_for_everything_in_flight_at_once() -> TestResult {
    let (after, config) = planned(sizes())?;
    // By default 64 writes and 4 reads; two logs' records, the one table
    // block, and two of the set's own: 73 operations of the pool. The
    // file set under it shares all but one of them, and has a slot of
    // its own for each of its two files and for a path: 75, with a token
    // each and one a file.
    assert_eq!(after.ops_max() - limits().ops_max(), 75);
    assert_eq!(config.tokens(), 77);
    // An entry lies in up to four spans by default; the file set is
    // planned with one more.
    assert_eq!(after.gather_spans(), 5);
    let least = sizes().with_writes(1).with_reads(1).with_spans(1);
    let (small, one) = planned(least)?;
    // 1 + 1 + (2 + 1 + 2) of the pool.
    assert_eq!(small.ops_max() - limits().ops_max(), 9);
    assert_eq!(one.tokens(), 11);
    assert_eq!(small.gather_spans(), 2);
    // A class more: three logs in a table block of their own.
    let wider = WalSizes::new(8 * u64::from(BLOCK), 16)
        .with_class(class())
        .with_class(LogClass::new(3, 4096, 2 * u64::from(BLOCK)));
    let (more, _) = planned(wider)?;
    assert_eq!(more.ops_max() - limits().ops_max(), 75 + 3 + 1);
    Ok(())
}

#[test]
fn sizes_off_a_block_are_refused() -> TestResult {
    let chunk = WalSizes::new(8 * u64::from(BLOCK) + 1, 8).with_class(class());
    assert_eq!(refused(chunk), Some(ConfigError::blocks()));
    let odd = limits().with_block_size(3000);
    assert_eq!(
        WalConfig::plan(odd, sizes())
            .err()
            .context("a block of 3000")?,
        ConfigError::blocks()
    );
    Ok(())
}

// C2: a buffer of one block is refused, whatever the block: here the
// largest power of two a `u32` holds, of which two do not fit one.
#[test]
fn a_buffer_of_one_block_is_refused_at_the_largest_block() -> TestResult {
    let block = 1u32 << 31;
    let large = limits()
        .with_block_size(block)
        .with_aligned_buffer_size(block);
    let wide = LogClass::new(2, 8192, 2 * u64::from(block));
    let sizes = WalSizes::new(2 * u64::from(block), 8).with_class(wide);
    assert_eq!(
        WalConfig::plan(large, sizes)
            .err()
            .context("one block a buffer")?,
        ConfigError::blocks()
    );
    Ok(())
}

#[test]
fn an_entry_must_fit_a_buffer_and_a_chunk() -> TestResult {
    let none = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(LogClass::new(1, 0, 1 << 20));
    assert_eq!(refused(none), Some(ConfigError::entry_max()));
    let wide = LogClass::new(1, EXTENT + 1, 1 << 30);
    let over_buffer = WalSizes::new(64 * u64::from(BLOCK), 8).with_class(wide);
    assert_eq!(refused(over_buffer), Some(ConfigError::entry_max()));
    // The largest entry a buffer of sixteen blocks holds, in chunks of as
    // many.
    let most = LogClass::new(1, EXTENT, 2 * u64::from(EXTENT));
    let roomy = WalSizes::new(u64::from(EXTENT), 8).with_class(most);
    assert_eq!(refused(roomy), None);
    // The least entry the plan takes; a format's header is `Logs::new`'s.
    let least = LogClass::new(1, 1, 2 * u64::from(BLOCK));
    assert_eq!(
        refused(WalSizes::new(8 * u64::from(BLOCK), 8).with_class(least)),
        None
    );
    // A chunk of two blocks holds an entry of two, and none of three, nor
    // of two blocks and a byte, which fills three.
    let tight = LogClass::new(1, 2 * BLOCK, 6 * u64::from(BLOCK));
    let fits = WalSizes::new(2 * u64::from(BLOCK), 8).with_class(tight);
    assert_eq!(refused(fits), None);
    let byte = LogClass::new(1, 2 * BLOCK + 1, 6 * u64::from(BLOCK));
    let over_by_one = WalSizes::new(2 * u64::from(BLOCK), 8).with_class(byte);
    assert_eq!(refused(over_by_one), Some(ConfigError::entry_max()));
    let wider = LogClass::new(1, 3 * BLOCK, 6 * u64::from(BLOCK));
    let over_chunk = WalSizes::new(2 * u64::from(BLOCK), 8).with_class(wider);
    assert_eq!(refused(over_chunk), Some(ConfigError::entry_max()));
    Ok(())
}

#[test]
fn a_window_holds_dead_space_and_an_entry() -> TestResult {
    let least = 2 * 8192;
    let ok = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(LogClass::new(2, 8192, least));
    assert_eq!(refused(ok), None);
    let short = LogClass::new(2, 8192, least - u64::from(BLOCK));
    let below = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(short);
    assert_eq!(refused(below), Some(ConfigError::window()));
    let off = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(LogClass::new(2, 8192, least + 1));
    assert_eq!(refused(off), Some(ConfigError::window()));
    Ok(())
}

#[test]
fn quotas_fit_the_pool() -> TestResult {
    let none = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(class().with_chunks(0));
    assert_eq!(refused(none), Some(ConfigError::quota()));
    let one = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(class().with_chunks(1));
    assert_eq!(refused(one), Some(ConfigError::quota()));
    // Two, the least, for each of the two logs.
    let two = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(class().with_chunks(2));
    assert_eq!(refused(two), None);
    // Two logs of five chunks each in a pool of eight.
    let over = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(class().with_chunks(5));
    assert_eq!(refused(over), Some(ConfigError::quota()));
    let exact = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(class().with_chunks(4));
    assert_eq!(refused(exact), None);
    // Every class's logs together: two of four and one of three are nine.
    let other = LogClass::new(1, 4096, 2 * u64::from(BLOCK)).with_chunks(3);
    let classes = |chunks| {
        WalSizes::new(8 * u64::from(BLOCK), chunks)
            .with_class(class().with_chunks(4))
            .with_class(other)
    };
    assert_eq!(refused(classes(8)), Some(ConfigError::quota()));
    assert_eq!(refused(classes(11)), None);
    Ok(())
}

#[test]
fn a_logs_entry_in_the_table_fits_one_block() -> TestResult {
    // An entry is 128 bytes and 8 a chunk of the quota; a block of 4,096
    // leaves it 4,056 beside the block's head and checksum: (4,056 − 128)
    // / 8 = 491 chunks, the most (C2, *Risks*).
    let one = LogClass::new(1, 8192, 5 * u64::from(BLOCK));
    let most = WalSizes::new(8 * u64::from(BLOCK), 2000).with_class(one.with_chunks(491));
    assert_eq!(refused(most), None);
    let over = WalSizes::new(8 * u64::from(BLOCK), 2000).with_class(one.with_chunks(492));
    assert_eq!(refused(over), Some(ConfigError::quota()));
    Ok(())
}

#[test]
fn classes_are_one_to_four_and_not_empty() -> TestResult {
    assert_eq!(
        refused(WalSizes::new(8 * u64::from(BLOCK), 8)),
        Some(ConfigError::classes())
    );
    let small = LogClass::new(1, 4096, 3 * u64::from(BLOCK));
    let mut four = WalSizes::new(8 * u64::from(BLOCK), 16);
    for _ in 0..4 {
        four = four.with_class(small);
    }
    assert_eq!(four.classes().len(), 4);
    assert_eq!(refused(four), None, "four, the most");
    let five = four.with_class(small);
    assert_eq!(refused(five), Some(ConfigError::classes()));
    // A class of one log and one entry is the least.
    let single = WalSizes::new(8 * u64::from(BLOCK), 8).with_class(small.with_entries(1));
    assert_eq!(refused(single), None);
    let no_logs =
        WalSizes::new(8 * u64::from(BLOCK), 8).with_class(LogClass::new(0, 4096, 1 << 20));
    assert_eq!(refused(no_logs), Some(ConfigError::classes()));
    let no_entries = sizes().with_class(class().with_entries(0));
    assert_eq!(refused(no_entries), Some(ConfigError::classes()));
    Ok(())
}

#[test]
fn counts_are_not_zero() -> TestResult {
    assert_eq!(refused(sizes().with_writes(0)), Some(ConfigError::counts()));
    assert_eq!(refused(sizes().with_reads(0)), Some(ConfigError::counts()));
    assert_eq!(refused(sizes().with_spans(0)), Some(ConfigError::counts()));
    // One of each is the least.
    for one in [
        sizes().with_writes(1),
        sizes().with_reads(1),
        sizes().with_spans(1),
    ] {
        assert_eq!(refused(one), None);
    }
    Ok(())
}

// From `units/refuse.rs`:
// Each refusal of the plan and of `Logs::new` by its `ConfigError`
// (contract C2), alone as the reason wherever it can be: sizes that pass
// every other check, and are taken once the one thing is put right.
//
// `plan.rs` has `EntryMax`, `Quota`, `Classes`, `Counts` and a chunk off
// a block; `formats.rs` has `Format`. `DurableWrites` cannot be reached
// here: the plan refuses durable writes on macOS only without the
// crate's `sim` feature, which these tests are built with, and takes
// them everywhere else.

/// Limits as the rig's with blocks of `block` bytes, and sizes as the
/// rig's in those blocks: eight chunks of eight blocks, two logs of
/// entries up to two blocks.
fn in_blocks_of(block: u32) -> (Limits, WalSizes) {
    let limits = Limits::BASE
        .with_buffers(1)
        .with_buffer_size(4 * block)
        .with_small_buffer_size(1024)
        .with_aligned_buffers(8)
        .with_aligned_buffer_size(4 * block)
        .with_block_size(block);
    let class = LogClass::new(2, 2 * block, 6 * u64::from(block)).with_chunks(4);
    let sizes = WalSizes::new(8 * u64::from(block), 8).with_class(class);
    (limits, sizes)
}

#[test]
fn a_block_is_a_power_of_two() -> TestResult {
    // Three times 4,096: whole in everything, and no power of two.
    let (odd, in_odd) = in_blocks_of(3 * 4096);
    assert_eq!(refused_with(odd, in_odd), Some(ConfigError::blocks()));
    let (even, in_even) = in_blocks_of(4 * 4096);
    assert_eq!(refused_with(even, in_even), None);
    Ok(())
}

// No backend takes a block below 4,096 bytes, so the plan takes none: it
// returns no `Limits` a backend cannot be built from.
#[test]
fn a_block_is_at_least_4096_bytes() -> TestResult {
    for block in [512, 1024, 2048] {
        let (limits, sizes) = in_blocks_of(block);
        assert_eq!(
            refused_with(limits, sizes),
            Some(ConfigError::blocks()),
            "{block}"
        );
    }
    for block in [4096, 8192, 65536] {
        let (limits, sizes) = in_blocks_of(block);
        let (planned, _) = must(WalConfig::plan(limits, sizes), "a block a backend takes")?;
        // The backend's own check of what it is built from.
        planned.validate();
        let _: SimIo = SimIo::new(planned, 1, Faults::NONE);
    }
    Ok(())
}

#[test]
fn a_block_aligned_buffer_holds_two_blocks() -> TestResult {
    // Entries of one block, so that nothing else is too large for it.
    let class = LogClass::new(2, TestRig::BLOCK, 2 * u64::from(TestRig::BLOCK));
    let sizes = WalSizes::new(8 * u64::from(TestRig::BLOCK), 8).with_class(class);
    let one = TestRig::limits().with_aligned_buffer_size(TestRig::BLOCK);
    assert_eq!(refused_with(one, sizes), Some(ConfigError::blocks()));
    let two = TestRig::limits().with_aligned_buffer_size(2 * TestRig::BLOCK);
    assert_eq!(refused_with(two, sizes), None);
    // Not whole blocks.
    let off = TestRig::limits().with_aligned_buffer_size(2 * TestRig::BLOCK + 512);
    assert_eq!(refused_with(off, sizes), Some(ConfigError::blocks()));
    Ok(())
}

#[test]
fn the_chunks_together_have_blocks_a_u32_counts() -> TestResult {
    let class = LogClass::new(2, 2 * TestRig::BLOCK, 6 * u64::from(TestRig::BLOCK));
    // Chunks of 2^20 blocks: 4,096 of them are 2^32 blocks.
    let chunk = u64::from(TestRig::BLOCK) << 20;
    let over = WalSizes::new(chunk, 4096).with_class(class);
    assert_eq!(
        refused_with(TestRig::limits(), over),
        Some(ConfigError::blocks())
    );
    let most = WalSizes::new(chunk, 4095).with_class(class);
    assert_eq!(refused_with(TestRig::limits(), most), None);
    // Exactly 2^32 − 1 blocks, the most C2 takes: 65,535 chunks of 65,537
    // blocks, since 2^32 − 1 = (2^16 − 1)(2^16 + 1).
    let exact = WalSizes::new(u64::from(TestRig::BLOCK) * 65_537, 65_535).with_class(class);
    assert_eq!(refused_with(TestRig::limits(), exact), None);
    // One chunk of 2^32 blocks, and of 2^32 − 1 in a pool of two.
    let huge = WalSizes::new(u64::from(TestRig::BLOCK) << 32, 8).with_class(class);
    assert_eq!(
        refused_with(TestRig::limits(), huge),
        Some(ConfigError::blocks())
    );
    let one = WalSizes::new(u64::from(TestRig::BLOCK) * u64::from(u32::MAX), 2).with_class(
        LogClass::new(1, 2 * TestRig::BLOCK, 6 * u64::from(TestRig::BLOCK)),
    );
    assert_eq!(
        refused_with(TestRig::limits(), one),
        Some(ConfigError::blocks())
    );
    Ok(())
}

// The window is measured against the largest entry as it lies on disk, in
// whole blocks: an entry of 4,097 bytes fills two.
#[test]
fn a_window_is_twice_the_largest_entry_rounded_to_blocks() -> TestResult {
    let short = LogClass::new(2, 4097, 12_288);
    let below = WalSizes::new(8 * u64::from(TestRig::BLOCK), 8).with_class(short);
    assert_eq!(
        refused_with(TestRig::limits(), below),
        Some(ConfigError::window())
    );
    let least = LogClass::new(2, 4097, 16_384);
    let fits = WalSizes::new(8 * u64::from(TestRig::BLOCK), 8).with_class(least);
    assert_eq!(refused_with(TestRig::limits(), fits), None);
    Ok(())
}

#[test]
fn counts_of_the_sets_own_that_overflow_are_refused() -> TestResult {
    let tokens = Some(ConfigError::tokens());
    // Operations: the writes, the reads and the set's own.
    assert_eq!(
        refused_with(TestRig::limits(), TestRig::sizes().with_writes(u32::MAX)),
        tokens
    );
    assert_eq!(
        refused_with(TestRig::limits(), TestRig::sizes().with_reads(u32::MAX)),
        tokens
    );
    // Log slots. The quotas of so many are beyond any pool as well, which
    // the plan would say next.
    let many = LogClass::new(u32::MAX, 2 * TestRig::BLOCK, 6 * u64::from(TestRig::BLOCK));
    let few = LogClass::new(2, 2 * TestRig::BLOCK, 6 * u64::from(TestRig::BLOCK));
    let slots = WalSizes::new(8 * u64::from(TestRig::BLOCK), 8)
        .with_class(many)
        .with_class(few);
    assert_eq!(refused_with(TestRig::limits(), slots), tokens);
    // The chunks the logs may own together, beyond a `u64`: refused, and
    // not a panic.
    let greedy = many.with_chunks(u32::MAX);
    let quotas = WalSizes::new(8 * u64::from(TestRig::BLOCK), 8)
        .with_class(greedy)
        .with_class(greedy);
    assert_eq!(refused_with(TestRig::limits(), quotas), tokens);
    Ok(())
}

// The file set's plan counts the backend's buffers before the set's own
// are added: with them, a `u32` no longer names every buffer, and no
// backend could be built from the `Limits` returned.
#[test]
fn buffers_a_u32_cannot_name_are_refused() -> TestResult {
    let reads = u32::MAX - 100;
    assert_eq!(
        refused_with(TestRig::limits(), TestRig::sizes().with_reads(reads)),
        Some(ConfigError::tokens())
    );
    // As many as fit are planned, and a backend takes what is returned.
    let most = u32::MAX / 4;
    let (planned, config) = must(
        WalConfig::plan(TestRig::limits(), TestRig::sizes().with_reads(most)),
        "a plan with many reads",
    )?;
    planned.validate();
    // C2: staging for the one table block and the two records, three
    // blocks of an extent of sixteen; a buffer of zeros; one to scan with
    // a read.
    assert_eq!(config.own_extents(), 1 + 1 + most);
    assert_eq!(planned.aligned_buffers(), 8 + 2 + most);
    Ok(())
}

#[test]
fn what_the_file_set_refuses_is_passed_on() -> TestResult {
    let files = |e| Some(ConfigError::files(e));
    // A token range that overflows.
    let base = TestRig::sizes().with_token_base(u64::MAX - 3);
    assert_eq!(
        refused_with(TestRig::limits(), base),
        files(longshore_file::ConfigError::Tokens)
    );
    // Spans: the file set is planned with one more than an entry's, and
    // takes at most 1,024.
    let roomy = TestRig::limits().with_small_buffer_size(16 * 1024);
    assert_eq!(refused_with(roomy, TestRig::sizes().with_spans(1023)), None);
    assert_eq!(
        refused_with(roomy, TestRig::sizes().with_spans(1024)),
        files(longshore_file::ConfigError::Spans)
    );
    // A small buffer of 1,024 bytes holds a list of 85 spans, at 12 bytes
    // each.
    assert_eq!(
        refused_with(TestRig::limits(), TestRig::sizes().with_spans(84)),
        None
    );
    assert_eq!(
        refused_with(TestRig::limits(), TestRig::sizes().with_spans(85)),
        files(longshore_file::ConfigError::ClassSize)
    );
    Ok(())
}

// From `units/room.rs`:
// The backend short of room (the outcome table's row "`Full` … tries
// again"): an operation the set has taken and the backend has no room
// for now is kept, tried again from the next `poll`, and completes. No
// call of its user's is needed, and none is refused for it.

// The plan gives the pool an operation for each entry write and each
// read in flight, a record write a log and a barrier's table writes
// (C2). With all of those in flight at once none finds the file set
// full: each bound its user meets is its own, `with_writes` and
// `with_reads`, and never another's.
#[test]
fn everything_the_plan_names_is_in_flight_at_once() -> TestResult {
    let class = LogClass::new(4, 2 * TestRig::BLOCK, 6 * u64::from(TestRig::BLOCK));
    let planned = WalSizes::new(8 * u64::from(TestRig::BLOCK), 8)
        .with_class(class)
        .with_writes(2)
        .with_reads(4);
    let mut rig = TestRig::new(planned)?;
    must(rig.call(|set, io, x| set.create(io, x, "/pool")), "create")?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    let logs = [rig.add(7)?, rig.add(8)?, rig.add(9)?, rig.add(10)?];
    let _: u64 = rig.append(logs[0], 100, 1)?;
    let _: Vec<Event> = rig.settle()?;
    let from = rig.submitted();
    // A barrier's table write, for a change of the last log.
    must(
        rig.call(|set, io, x| set.truncate(io, x, logs[3], 0)),
        "truncate",
    )?;
    rig.call(|set, io, x| set.poll(io, x));
    assert_eq!(rig.count(from, Kind::Write), 1, "the table block");
    // Two entry writes, which are all the writes planned.
    let _: u64 = rig.append(logs[0], 100, 2)?;
    let _: u64 = rig.append(logs[1], 100, 3)?;
    assert_eq!(try_append(&mut rig, logs[2], 4)?, Err(RefusedError::busy()));
    // Four reads, which are all the reads planned.
    let (into, _) = rig.entry(100, 0)?;
    let range = (into, 0, TestRig::BLOCK);
    for _ in 0..4 {
        must(
            rig.call(|set, io, x| set.read(io, x, logs[0], 1, range)),
            "read",
        )?;
    }
    let fifth = rig.call(|set, io, x| set.read(io, x, logs[0], 1, range));
    assert_eq!(fifth, Err(RefusedError::busy()));
    // A record of every log.
    for log in logs {
        must(
            rig.call(|set, io, x| set.set_record(io, x, log, b"a word")),
            "record",
        )?;
    }
    assert_eq!(rig.io().outstanding(), 1 + 2 + 4 + 4);
    let events = rig.settle()?;
    let count = |wanted: fn(&Event) -> bool| events.iter().filter(|e| wanted(e)).count();
    assert_eq!(
        count(|e| matches!(
            e,
            Event::Read {
                result: Ok(100),
                ..
            }
        )),
        4
    );
    assert_eq!(count(|e| matches!(e, Event::RecordSet { .. })), 4);
    assert_eq!(count(|e| matches!(e, Event::Truncated { .. })), 1);
    assert_eq!(
        (rig.logs().flushed(logs[0]), rig.logs().flushed(logs[1])),
        (Ok(2), Ok(1))
    );
    let _: bool = must(rig.x_mut().release(into), "release")?;
    Ok(())
}
