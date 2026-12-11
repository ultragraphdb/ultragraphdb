// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! What a test sees of the pool beside the set, and does to it: the blocks
//! the set read and wrote, an entry of the table as a barrier wrote it, a
//! bit flipped in a block, a block made unreadable, and a table block
//! changed so that it still verifies. The places are those of a pool of
//! [`super::rig::sizes`], or of any with one table block and two logs.

use crate::utils_test::must::must;
use crate::utils_test::plan::class;
use crate::utils_test::read_back::read;
use longshore_common::io::{BufId, Io, Op};
use longshore_common::sim::DiskFaults;
use longshore_crc::crc64_nvme;
use longshore_file::FileError;
use longshore_file::check::Kind;
use ultragraphdb_tool_bdd::{Context, TestError, TestResult};
use ultragraphdb_transactions_wal::{Copies, Event, Format, Log, LogClass, Part, Plain, Policy, RefusedError, TestRig, WalError, WalSizes, part_at};

/// The first block of the chunks, and the block after their last: the
/// header, the table's one block and two records lie on either side
/// (C4): 1 + 1 + 2 = 4 blocks before eight chunks of eight blocks, 64.
pub const CHUNKS: (u64, u64) = (4, 68);

/// The table's one block, in copy 0 and in copy 1: after the header, on
/// either side of the chunks (C4). Two entries of 160 bytes fit one
/// block's 4,056.
pub const TABLE_AT: [u64; 2] = [1, 69];

/// Where the entry of slot 0 begins in a table block: after its 32 bytes
/// of head (*Layouts*).
pub const ENTRY_AT: usize = 32;

/// Bytes of an entry of a class of four chunks: 128, and 8 a chunk of the
/// quota (C8).
pub const ENTRY_BYTES: usize = 160;

/// The block of op `op`, of the eight one-block entries that fill the
/// first chunk of the pool's first log.
pub fn block_of(op: u64) -> u64 {
    CHUNKS.0 + op - 1
}

/// Close the set.
pub fn close(rig: &mut TestRig) -> TestResult {
    must(rig.call(|logs, io, x| logs.close(io, x)), "close")?;
    let closed = rig.settle()?;
    assert_eq!(closed.last(), Some(&Event::Closed), "{closed:?}");
    Ok(())
}

/// Append `ops` entries of 100 bytes to `log`, each filled with its op
/// and flushed before the next.
pub fn fill(rig: &mut TestRig, log: Log, ops: u8) -> TestResult {
    for op in 1..=ops {
        let _: u64 = rig.append(log, 100, op)?;
        let _: Vec<Event> = rig.settle()?;
    }
    Ok(())
}

/// A pool whose log holds ops 1 to `ops` of 100 bytes, each in a block of
/// its own and filled with its op, closed.
pub fn closed(ops: u8) -> TestResult<(TestRig, Log)> {
    let (mut rig, log) = TestRig::with_log()?;
    fill(&mut rig, log, ops)?;
    close(&mut rig)?;
    Ok((rig, log))
}

/// A pool as [`TestRig::with_log`] makes it, but for its entries, which are of
/// up to three blocks: an entry of two is not the largest a read looks for.
pub fn with_wide_log() -> TestResult<(TestRig, Log)> {
    let window = 6 * u64::from(TestRig::BLOCK);
    let class = LogClass::new(2, 3 * TestRig::BLOCK, window).with_chunks(4);
    let chunk = u64::from(TestRig::CHUNK_BLOCKS) * u64::from(TestRig::BLOCK);
    let mut rig = TestRig::new(WalSizes::new(chunk, 8).with_class(class))?;
    must(rig.call(|logs, io, x| logs.create(io, x, "/pool")), "create")?;
    assert_eq!(rig.settle()?, vec![Event::Ready]);
    let log = rig.add(7)?;
    Ok((rig, log))
}

/// A log whose ops 1 to `sure` are flushed and confirmed, and whose next
/// `tail` ops a barrier made durable, with the confirming barrier not yet
/// started: the newest version of its table entry shows them as its
/// target alone.
pub fn unconfirmed(sure: u8, tail: u8) -> TestResult<(TestRig, Log)> {
    let (mut rig, log) = TestRig::with_log()?;
    for op in 1..=sure {
        let _: u64 = rig.append(log, 100, op)?;
    }
    let _: Vec<Event> = rig.settle()?;
    for op in sure + 1..=sure + tail {
        let _: u64 = rig.append(log, 100, op)?;
    }
    rig.land_together()?;
    rig.call(|logs, io, x| logs.poll(io, x));
    // The table block lands, then the sync; the set is not polled again.
    rig.land_together()?;
    rig.land_together()?;
    assert_eq!(rig.logs().flushed(log), Ok(u64::from(sure + tail)));
    Ok((rig, log))
}

/// The `sum` of op `op` of `log`, read from the pool.
pub fn sum_of(rig: &mut TestRig, log: Log, op: u64) -> TestResult<u128> {
    let Some(extent) = rig.x_mut().take() else {
        return Err(TestError::new(format!("no extent left to read into")))
    };
    let into = (extent, 0, 2 * TestRig::BLOCK);
    must(
        rig.call(|logs, io, x| logs.read(io, x, log, op, into)),
        "read",
    )?;
    let events = rig.settle()?;
    assert!(
        matches!(events[..], [Event::Read { result: Ok(_), .. }]),
        "{events:?}"
    );
    let sum = Plain::sum(&rig.io_mut().buf(extent.buf())[..64]);
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    Ok(sum)
}

/// Repair `log` with an entry of `size` bytes filled with `fill`, sealed
/// with `op` and `parent`; what the set said to it.
pub fn repair_with(
    rig: &mut TestRig,
    log: Log,
    (size, fill): (u32, u8),
    op: u64,
    parent: u128,
) -> TestResult<Result<(), RefusedError>> {
    let (extent, spans) = rig.sealed(size, fill, op, parent)?;
    let taken = rig.call(|logs, io, x| logs.repair(io, x, log, &spans));
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    Ok(taken)
}

/// Append an entry of 100 bytes to `log`; what the set said to it.
pub fn try_append(rig: &mut TestRig, log: Log, fill: u8) -> TestResult<Result<u64, RefusedError>> {
    let (extent, spans) = rig.entry(100, fill)?;
    let taken = rig.call(|logs, io, x| logs.append(io, x, log, &spans));
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    Ok(taken)
}

/// The first block of every operation of `kind` submitted since the
/// `from`-th, in order.
pub fn written(rig: &TestRig, from: u64, kind: Kind) -> Vec<u64> {
    let block = u64::from(TestRig::BLOCK);
    rig.io()
        .since(from)
        .filter_map(|s| {
            let (k, _, off) = s.describe();
            off.filter(|_| k == kind).map(|off| off / block)
        })
        .collect()
}

/// The blocks of the chunks written in place since the `from`-th
/// operation, by the walk that read them, in order.
pub fn rewritten(rig: &TestRig, from: u64) -> Vec<u64> {
    let mut blocks = written(rig, from, Kind::Write);
    blocks.retain(|b| (CHUNKS.0..CHUNKS.1).contains(b));
    blocks
}

/// Every read of the chunks since the `from`-th operation: its first
/// block, and the block after its last.
pub fn chunk_reads(rig: &TestRig, from: u64) -> Vec<(u64, u64)> {
    let block = u64::from(TestRig::BLOCK);
    rig.io()
        .since(from)
        .filter_map(|s| {
            if let Op::FileRead { len, file_off, .. } = s.op() {
                let first = file_off / block;
                let end = (file_off + u64::from(len)).div_ceil(block);
                (CHUNKS.0..CHUNKS.1)
                    .contains(&first)
                    .then_some((first, end))
            } else {
                None
            }
        })
        .collect()
}

/// The block and the buffer of the last write of a table block since the
/// `from`-th operation.
pub fn table_write(rig: &TestRig, from: u64) -> TestResult<(u64, BufId, u32)> {
    let block = u64::from(TestRig::BLOCK);
    let last = rig
        .io()
        .since(from)
        .filter_map(|s| {
            if let Op::FileWrite {
                buf, off, file_off, ..
            } = s.op()
            {
                TABLE_AT
                    .contains(&(file_off / block))
                    .then_some((file_off / block, buf, off))
            } else {
                None
            }
        })
        .last();
    Ok(match last {
        Some(last) => last,
        None => return Err(TestError::new(format!("no table block was written since {from}"))),
    })
}

/// The block of the copy of the table the set wrote last: its newest.
pub fn newest_table(rig: &TestRig) -> TestResult<u64> {
    Ok(table_write(rig, 0)?.0)
}

/// The entry of log slot `slot` in the table block the set last wrote
/// since the `from`-th operation, as it staged it.
pub fn entry_written(rig: &mut TestRig, from: u64, slot: u32) -> TestResult<Vec<u8>> {
    let (_, buf, off) = table_write(rig, from)?;
    let at = off as usize + ENTRY_AT + slot as usize * ENTRY_BYTES;
    Ok(rig.io_mut().buf(buf)[at..at + ENTRY_BYTES].to_vec())
}

/// The mark of the entry [`entry_written`] gives: why its log is held,
/// and the prefix found.
pub fn mark_written(rig: &mut TestRig, from: u64, slot: u32) -> TestResult<(u32, u64)> {
    let entry = entry_written(rig, from, slot)?;
    let mut hold = [0u8; 4];
    hold.copy_from_slice(&entry[116..120]);
    let mut prefix = [0u8; 8];
    prefix.copy_from_slice(&entry[120..128]);
    Ok((u32::from_le_bytes(hold), u64::from_le_bytes(prefix)))
}

/// Flip bit `bit` of byte `at` of block `block` on the medium.
pub fn flip(rig: &mut TestRig, block: u64, at: usize, bit: u8) -> TestResult {
    let off = block * u64::from(TestRig::BLOCK) + at as u64;
    must(
        rig.io_mut().inner_mut().corrupt_medium_bit("/pool", off, bit),
        "a bit",
    )?;
    Ok(())
}

/// The block of the pool `rig` plans that is `part`.
pub fn place_of(rig: &TestRig, part: Part) -> TestResult<u64> {
    let blocks = rig.config().pool_bytes() / u64::from(TestRig::BLOCK);
    let found = (0..blocks).find(|&b| part_at(&rig.config(), b) == Some(part));
    Ok(match found {
        Some(block) => block,
        None => return Err(TestError::new(format!("no block of the pool is {part:?}"))),
    })
}

/// Make the block of op `op` of `log` unreadable: a read of it fails, and
/// its sector stays bad until it is written.
pub fn unreadable(rig: &mut TestRig, log: Log, op: u64) -> TestResult {
    let Some(extent) = rig.x_mut().take() else {
        return Err(TestError::new(format!("no extent left to read into")))
    };
    let always = DiskFaults::NONE.with_read_error(1_000_000);
    rig.io_mut().inner_mut().set_disk_faults(always);
    let into = (extent, 0, 2 * TestRig::BLOCK);
    must(
        rig.call(|logs, io, x| logs.read(io, x, log, op, into)),
        "read",
    )?;
    let events = rig.settle()?;
    rig.io_mut().inner_mut().set_disk_faults(DiskFaults::NONE);
    assert!(
        matches!(events[..], [Event::Read { result: Err(_), .. }]),
        "{events:?}"
    );
    let _: bool = must(rig.x_mut().release(extent), "release")?;
    Ok(())
}

/// Flip the bits `changes` names, each a byte of block `block` and the
/// bits of it, and with them the bits of the block's checksum that make
/// it hold again: the block a set would have written with other numbers.
/// No set writes such a block; it is how a test gives the walk a table
/// that disagrees with the entries it names.
pub fn forge(rig: &mut TestRig, block: u64, changes: &[(usize, u8)]) -> TestResult {
    let covered = TestRig::BLOCK as usize - 8;
    let mut delta = vec![0u8; covered];
    for &(at, bits) in changes {
        delta[at] ^= bits;
    }
    // A CRC is affine over blocks of one length: the checksum of a block
    // changed by `delta` differs by that of `delta` and that of zeros.
    let sum = crc64_nvme(&delta) ^ crc64_nvme(&vec![0u8; covered]);
    let tail = sum.to_le_bytes();
    let sums = tail
        .iter()
        .enumerate()
        .map(|(i, bits)| (covered + i, *bits));
    for (at, bits) in changes.iter().copied().chain(sums) {
        for bit in 0..8u8 {
            if bits & (1 << bit) != 0 {
                flip(rig, block, at, bit)?;
            }
        }
    }
    Ok(())
}

/// A log whose one entry a barrier made durable, with the confirming
/// barrier not yet started: its table entry shows the op as target only.
pub fn one_unconfirmed() -> TestResult<(TestRig, ultragraphdb_transactions_wal::Log)> {
    let (mut rig, log) = TestRig::with_log()?;
    let _: u64 = rig.append(log, 100, 1)?;
    rig.land_together()?;
    rig.call(|logs, io, x| logs.poll(io, x));
    // The table block lands, then the sync; the set is not polled again.
    rig.land_together()?;
    rig.land_together()?;
    assert_eq!(rig.logs().flushed(log), Ok(1));
    Ok((rig, log))
}
