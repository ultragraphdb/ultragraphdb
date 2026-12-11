// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The tests of the set as a whole (`src/types/logs/mod.rs`): how it is built and what it refuses
//! to be built from, and the set through every call.

use crate::utils_test::full_area::full;
use crate::utils_test::must::must;
use crate::utils_test::plan::{class, refused_with, sizes};
use crate::utils_test::probe::{CHUNKS, fill, written};
use crate::utils_test::read_back::read;
use crate::utils_test::reopened::reopened;
use crate::utils_test::wide::Wide;
use longshore_common::io::Io;
use longshore_common::io::extents::Extent;
use longshore_common::sim::{Faults, SimIo};
use longshore_file::Span;
use longshore_file::check::Kind;
use ultragraphdb_tool_bdd::{Context, TestError, TestResult};
use ultragraphdb_transactions_wal::{ConfigError, Copies, Event, Extents, Format, Limits, Log, LogClass, Logs, Plain, PlainBody, Policy, RefusedError, Report, TestRig, WalConfig, WalSizes};

// From `units/area.rs`:
// The size of a record's area (contract C8): what a block leaves beside
// the record's own 40 bytes and its checksum. A record of exactly that
// is written whole and found again; one byte more is refused.
/// Limits and sizes as the rig's, in blocks of 8,192 bytes.
fn of_8192() -> (Limits, WalSizes) {
    let block = 8192;
    let base = TestRig::limits()
        .with_buffer_size(4 * block)
        .with_aligned_buffer_size(4 * block)
        .with_block_size(block);
    let class = LogClass::new(2, 2 * block, 6 * u64::from(block)).with_chunks(4);
    let sizes = WalSizes::new(8 * u64::from(block), 8).with_class(class);
    (base, sizes)
}

// The pool's block is the backend's, and need not be 4,096 bytes: a set
// in blocks of 8,192, through a pool's creation, a log, a largest record,
// entries of one block and of two, a close and an opening.
#[test]
fn a_set_runs_in_blocks_of_8192_bytes() -> TestResult {
    let (base, sizes) = of_8192();
    let mut rig = TestRig::<Plain>::built(base, sizes, 5, 512)?;
    assert_eq!(rig.block(), 8192);
    // On either side of the eight chunks of eight blocks: a header, the
    // table's one block and two records.
    assert_eq!(rig.config().pool_bytes(), 8192 * (2 + 2 + 4 + 64));
    assert_eq!(rig.logs().record_max(), 8192 - 48);
    must(rig.call(|logs, io, x| logs.create(io, x, "/pool")), "create")?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    let log = rig.add(7)?;
    let area = full(8192 - 48);
    assert_eq!(
        rig.call(|logs, io, x| logs.set_record(io, x, log, &area)),
        Ok(())
    );
    assert_eq!(rig.settle()?, vec![Event::RecordSet { log }]);
    // 3,100 to 15,100 bytes: one block, and two.
    for fill in 1u8..=5 {
        let size = 100 + 3000 * u32::from(fill);
        assert_eq!(rig.append(log, size, fill)?, u64::from(fill));
        let _: Vec<Event> = rig.settle()?;
    }
    // The largest entry there is, and one byte more.
    assert_eq!(rig.append(log, 2 * 8192, 6)?, 6);
    let (extent, spans) = rig.entry(2 * 8192, 7)?;
    let over = 2 * 8192 + 1_u32;
    rig.io_mut().buf(extent.buf())[40..44].copy_from_slice(&over.to_le_bytes());
    assert_eq!(
        rig.call(|logs, io, x| logs.append(io, x, log, &spans)),
        Err(RefusedError::too_large())
    );
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    let _: Vec<Event> = rig.settle()?;
    assert_eq!(rig.logs().flushed(log), Ok(6));
    let events = rig.reopen(Policy::Report)?;
    let (again, report) = TestRig::opened(&events, log.slot())?;
    assert_eq!((report.prefix(), report.held()), (6, false), "{report:?}");
    assert_eq!(rig.logs().record(again), Ok(&area[..]));
    // Each entry reads back verified, the one of two blocks too.
    let (into, _) = rig.entry(100, 0)?;
    for (op, size) in [(1, 3100), (5, 15_100), (6, 2 * 8192)] {
        let range = (into, 0, 2 * 8192);
        must(
            rig.call(|logs, io, x| logs.read(io, x, again, op, range)),
            "read",
        )?;
        let read = Event::Read {
            log: again,
            op,
            result: Ok(size),
        };
        assert_eq!(rig.settle()?, vec![read]);
    }
    let _: bool = must(rig.x_mut().release(into), "release")?;
    Ok(())
}

// From `units/empty.rs`:
// The corners of a log (contract C4, C10): a log with no entry through
// every call and an opening; a log of one entry trimmed to none; an
// entry that fills its chunk exactly, and one that ends a block short of
// it.
// C4: a log that holds no entry owns no chunk, its places are nil. Its
// beginning is op 1, its last and its `flushed` op 0. It is opened as it
// is, and takes what the contract has it take.
#[test]
fn an_empty_log_through_every_call_and_an_opening() -> TestResult {
    let (mut rig, log) = TestRig::with_log()?;
    assert_eq!(rig.logs().usage().chunks_free(), 8, "it owns no chunk");
    let ends = |set: &TestRig| {
        (
            set.logs().beginning(log),
            set.logs().last(log),
            set.logs().flushed(log),
        )
    };
    assert_eq!(ends(&rig), (Ok(1), Ok(0), Ok(0)));
    let before = rig.submitted();
    // No op to trim or read: a trim names one from the beginning to
    // `flushed`, which is below it.
    for through in [0, 1] {
        let trim = rig.call(|logs, io, x| logs.trim(io, x, log, through));
        assert_eq!(trim, Err(RefusedError::range()), "trim {through}");
    }
    let (into, _) = rig.entry(100, 0)?;
    for op in [0, 1] {
        let read = rig.call(|logs, io, x| logs.read(io, x, log, op, (into, 0, TestRig::BLOCK)));
        assert_eq!(read, Err(RefusedError::range()), "read {op}");
    }
    let _: bool = must(rig.x_mut().release(into), "release")?;
    // A truncation to nothing: the op before the beginning is the last.
    assert_eq!(
        rig.call(|logs, io, x| logs.truncate(io, x, log, 1)),
        Err(RefusedError::range())
    );
    assert_eq!(rig.submitted(), before, "nothing submitted");
    assert_eq!(rig.call(|logs, io, x| logs.truncate(io, x, log, 0)), Ok(()));
    assert_eq!(rig.settle()?, [Event::Truncated { log }]);
    assert_eq!(ends(&rig), (Ok(1), Ok(0), Ok(0)));
    // Closed and opened: every number as it was, both copies of all.
    let (again, report) = reopened(&mut rig, log)?;
    let numbers = (
        report.first(),
        report.prefix(),
        report.flushed(),
        report.target(),
    );
    assert_eq!(numbers, (1, 0, 0, 0), "{report:?}");
    assert!(!report.held(), "{report:?}");
    assert_eq!((report.missing(), report.unjudged()), (None, None));
    assert_eq!(
        (report.table(), report.record()),
        (Copies::Two, Copies::Two)
    );
    assert_eq!(rig.logs().usage().chunks_free(), 8);
    // A reset of it, from its last op, and its removal.
    assert_eq!(rig.call(|logs, io, x| logs.reset(io, x, again, 0, 0)), Ok(()));
    assert_eq!(rig.settle()?, [Event::Reset { log: again }]);
    assert_eq!(rig.call(|logs, io, x| logs.remove(io, x, again)), Ok(()));
    assert_eq!(rig.settle()?, [Event::Removed { log: again }]);
    let events = rig.reopen(Policy::Report)?;
    assert_eq!(events, [Event::Ready], "no log is left");
    Ok(())
}

// From `units/formats.rs`:
// A format of the user's (contract C3, the spec's scenario of that name):
// a 256-byte header whose fields lie at offsets of its own, with
// checksums of 128 bits, through appends, a close and an opening; and
// what `Logs::new` refuses of a format, each with `ConfigError::format()`.
/// `Plain`, but for a header of `HEADER` bytes and a checksum said to be
/// of `BITS` bits: a format a set is built with and never used, to see
/// what `Logs::new` takes.
enum Odd<const HEADER: usize, const BITS: u32> {}

impl<const HEADER: usize, const BITS: u32> Format for Odd<HEADER, BITS> {
    const TAG: u64 = 0x004F_4444;
    const HEADER: usize = HEADER;
    const SUM_BITS: u32 = BITS;
    type Body = PlainBody;

    fn size(h: &[u8]) -> u32 {
        Plain::size(h)
    }
    fn op(h: &[u8]) -> u64 {
        Plain::op(h)
    }
    fn parent(h: &[u8]) -> u128 {
        Plain::parent(h)
    }
    fn log(h: &[u8]) -> u64 {
        Plain::log(h)
    }
    fn sum(h: &[u8]) -> u128 {
        Plain::sum(h)
    }
    fn header_holds(h: &[u8]) -> bool {
        Plain::header_holds(h)
    }
    fn body_add(body: &mut PlainBody, bytes: &[u8]) {
        Plain::body_add(body, bytes);
    }
    fn body_holds(h: &[u8], body: &PlainBody) -> bool {
        Plain::body_holds(h, body)
    }
    fn seal(h: &mut [u8], body: &PlainBody, op: u64, parent: u128, log: u64) {
        Plain::seal(h, body, op, parent, log);
    }
}

/// What `Logs::new` says to the format `F` for `sizes`, and whether it
/// kept any of its caller's buffers.
fn built<F: Format>(sizes: WalSizes) -> TestResult<(Option<ConfigError>, bool)> {
    let (limits, config) = must(WalConfig::plan(TestRig::limits(), sizes), "the plan")?;
    let mut x = Extents::new(limits.aligned(0), limits.aligned_buffers());
    let before = x.free_count();
    let refused = Logs::<F>::new(config, &limits, &mut x).err();
    let taken = before - x.free_count();
    Ok((refused, taken != 0))
}

/// Sizes as the rig's, with entries of at most `entry_max` bytes.
fn with_entries_of(entry_max: u32) -> WalSizes {
    let class = LogClass::new(2, entry_max, 6 * u64::from(TestRig::BLOCK)).with_chunks(4);
    WalSizes::new(8 * u64::from(TestRig::BLOCK), 8).with_class(class)
}

#[test]
fn a_header_is_at_least_a_byte_and_at_most_a_block() -> TestResult {
    let refused = (Some(ConfigError::format()), false);
    assert_eq!(built::<Odd<0, 64>>(TestRig::sizes()), refused, "an empty header");
    assert_eq!(built::<Odd<4097, 64>>(TestRig::sizes()), refused, "over a block");
    assert_eq!(built::<Odd<8192, 64>>(TestRig::sizes()), refused, "two blocks");
    // A header of a whole block is the largest there is.
    let class = LogClass::new(2, 2 * TestRig::BLOCK, 6 * u64::from(TestRig::BLOCK)).with_chunks(4);
    let roomy = WalSizes::new(8 * u64::from(TestRig::BLOCK), 8).with_class(class);
    assert_eq!(built::<Odd<4096, 64>>(roomy), (None, true));
    Ok(())
}

// A class whose largest entry is smaller than the format's header takes
// no entry at all: the set is not built.
#[test]
fn a_header_fits_the_largest_entry_of_every_class() -> TestResult {
    let refused = (Some(ConfigError::format()), false);
    assert_eq!(built::<Plain>(with_entries_of(10)), refused);
    assert_eq!(built::<Plain>(with_entries_of(63)), refused);
    // An entry that is a header and no body is the least.
    assert_eq!(built::<Plain>(with_entries_of(64)), (None, true));
    assert_eq!(built::<Wide>(with_entries_of(255)), refused);
    assert_eq!(built::<Wide>(with_entries_of(256)), (None, true));
    // Every class, not the first alone.
    let wide = LogClass::new(2, 2 * TestRig::BLOCK, 6 * u64::from(TestRig::BLOCK));
    let small = LogClass::new(1, 100, 2 * u64::from(TestRig::BLOCK));
    let both = WalSizes::new(8 * u64::from(TestRig::BLOCK), 8)
        .with_class(wide)
        .with_class(small);
    assert_eq!(built::<Plain>(both), (None, true));
    assert_eq!(built::<Wide>(both), refused);
    Ok(())
}

#[test]
fn a_checksum_is_of_one_to_128_bits() -> TestResult {
    let refused = (Some(ConfigError::format()), false);
    assert_eq!(built::<Odd<64, 0>>(TestRig::sizes()), refused);
    assert_eq!(built::<Odd<64, 129>>(TestRig::sizes()), refused);
    assert_eq!(built::<Odd<64, 1>>(TestRig::sizes()), (None, true));
    assert_eq!(built::<Odd<64, 128>>(TestRig::sizes()), (None, true));
    assert_eq!(Wide::SUM_BITS, 128, "the default");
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
// A build that fails keeps none of its caller's buffers.
#[test]
fn a_set_is_not_built_from_fewer_buffers_than_it_takes() -> TestResult {
    let (planned, config) = must(WalConfig::plan(TestRig::limits(), TestRig::sizes()), "the plan")?;
    let own = config.own_extents();
    let mut short = Extents::new(planned.aligned(0), own - 1);
    let before = short.free_count();
    let refused_with = Logs::<Plain>::new(config, &planned, &mut short).err();
    assert_eq!(refused_with, Some(ConfigError::extents()));
    assert_eq!(short.free_count(), before, "what it took is given back");
    // With exactly its own it is built, and takes them all.
    let mut exact = Extents::new(planned.aligned(0), own);
    let _: Logs<Plain> = must(Logs::new(config, &planned, &mut exact), "the set")?;
    assert_eq!(exact.free_count(), 0);
    Ok(())
}
