// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A log's walk over disks made at random (contract C7, W3, W4, W10,
//! W11): a history of appends, truncations and trims is drawn, the pool
//! closed, bits of it flipped anywhere, and the pool opened. What the
//! opening reports is held to the history: with no bit flipped the log
//! is whole; otherwise it is whole, or held with a prefix every entry of
//! which reads back as an entry that was appended with its op; and
//! truncated at that prefix it is whole again.

use crate::utils_test::must::must;
use hegel::TestCase;
use hegel::generators as gs;
use longshore_common::io::{Io, Op};
use longshore_file::check::Kind;
use ultragraphdb_tool_bdd::{TestError, TestResult};
use ultragraphdb_transactions_wal::{Event, Log, Policy, Report, TestRig, WalError};
use ultragraphdb_transactions_wal::{Part, part_at};

/// Bytes of a block of the pool.
const BLOCK: u32 = TestRig::BLOCK;

/// An entry appended: its op, its size and the byte its body is filled
/// with.
type Appended = (u64, u32, u8);

fn below(tc: &TestCase, n: u64) -> u64 {
    tc.draw(gs::integers::<u64>().min_value(0).max_value(n - 1))
}

/// A history drawn, the set and the model taken through it together.
struct History {
    rig: TestRig,
    log: Log,
    /// Every entry ever appended.
    archive: Vec<Appended>,
    /// The log as it stands: its first op, and its entries.
    first: u64,
    entries: Vec<Appended>,
}

impl History {
    fn new(seed: u64) -> TestResult<History> {
        let mut rig = TestRig::on_disk(TestRig::sizes(), seed, BLOCK)?;
        must(
            rig.call(|logs, io, x| logs.create(io, x, "/pool")),
            "create",
        )?;
        assert_eq!(rig.settle()?, vec![Event::Ready]);
        let log = rig.add(7)?;
        Ok(History {
            rig,
            log,
            archive: Vec::new(),
            first: 1,
            entries: Vec::new(),
        })
    }

    fn last(&self) -> u64 {
        self.first + self.entries.len() as u64 - 1
    }

    /// One step of the history: an append, of one block or of two, more
    /// often than a truncation or a trim.
    fn step(&mut self, tc: &TestCase) -> TestResult {
        match below(tc, 10) {
            0..=6 => {
                let size = if below(tc, 3) == 0 { BLOCK + 100 } else { 100 };
                let fill = u8::try_from(self.archive.len() % 250).unwrap_or(0) + 1;
                let (extent, spans) = self.rig.entry(size, fill)?;
                let log = self.log;
                let taken = self.rig.call(|logs, io, x| logs.append(io, x, log, &spans));
                let _: bool = must(self.rig.x_mut().release(extent), "release")?;
                if let Ok(op) = taken {
                    assert_eq!(op, self.last() + 1, "ops without gaps");
                    self.archive.push((op, size, fill));
                    self.entries.push((op, size, fill));
                }
            }
            7 => {
                let _: Vec<Event> = self.rig.settle()?;
                let after = self.first - 1 + below(tc, self.entries.len() as u64 + 1);
                let log = self.log;
                if self
                    .rig
                    .call(|logs, io, x| logs.truncate(io, x, log, after))
                    .is_ok()
                {
                    let cut = self.rig.settle()?;
                    assert!(cut.contains(&Event::Truncated { log: self.log }), "{cut:?}");
                    self.entries
                        .truncate(usize::try_from(after + 1 - self.first).unwrap_or(0));
                }
            }
            8 if !self.entries.is_empty() => {
                let _: Vec<Event> = self.rig.settle()?;
                let through = self.first + below(tc, self.entries.len() as u64);
                let log = self.log;
                if self
                    .rig
                    .call(|logs, io, x| logs.trim(io, x, log, through))
                    .is_ok()
                {
                    let trimmed = self.rig.settle()?;
                    assert!(
                        trimmed.contains(&Event::Trimmed { log: self.log }),
                        "{trimmed:?}"
                    );
                    let gone = usize::try_from(through + 1 - self.first).unwrap_or(0);
                    drop(self.entries.drain(..gone));
                    self.first = through + 1;
                }
            }
            _ => {
                let _: Vec<Event> = self.rig.settle()?;
            }
        }
        Ok(())
    }

    /// The chunks the log's entries lie in, as the set reads them.
    fn chunks(&mut self) -> TestResult<Vec<u32>> {
        let _: Vec<Event> = self.rig.settle()?;
        let block = u64::from(BLOCK);
        let mut chunks = Vec::new();
        for (op, _, _) in self.entries.clone() {
            let from = self.rig.submitted();
            assert!(self.read(self.log, op)?.is_ok(), "op {op} reads back");
            let reads = self.rig.io().since(from).filter_map(|sent| {
                if let Op::FileRead { len, file_off, .. } = sent.op() {
                    Some((file_off, u64::from(len)))
                } else {
                    None
                }
            });
            for (off, len) in reads.collect::<Vec<_>>() {
                for b in off / block..(off + len).div_ceil(block) {
                    if let Some(Part::Chunk(chunk)) = part_at(self.rig.config(), b) {
                        chunks.push(chunk);
                    }
                }
            }
        }
        Ok(chunks)
    }

    /// Close the pool, with everything flushed.
    fn close(&mut self) -> TestResult {
        let _: Vec<Event> = self.rig.settle()?;
        must(self.rig.call(|logs, io, x| logs.close(io, x)), "close")?;
        let closed = self.rig.settle()?;
        assert_eq!(closed.last(), Some(&Event::Closed), "{closed:?}");
        Ok(())
    }

    /// The entry with `op` as the set reads it: its size and its fill.
    fn read(&mut self, log: Log, op: u64) -> TestResult<Result<(u32, u8), WalError>> {
        let (extent, _) = self.rig.entry(2 * BLOCK, 0)?;
        let into = (extent, 0, 2 * BLOCK);
        must(
            self.rig.call(|logs, io, x| logs.read(io, x, log, op, into)),
            "read",
        )?;
        let read = self.rig.settle()?;
        let [Event::Read { result, .. }] = read[..] else {
            return Err(TestError::new(format!("a read reports once: {read:?}")));
        };
        let fill = self.rig.io_mut().buf(extent.buf())[64];
        let _: bool = must(self.rig.x_mut().release(extent), "release")?;
        Ok(result.map(|size| (size, fill)))
    }
}

#[hegel::test(test_cases = 400)]
fn a_log_walked_on_a_damaged_disk_is_whole_or_held_at_what_reads(tc: TestCase) {
    assert_eq!(walked(&tc), Ok(()));
}

/// The case of [`a_log_walked_on_a_damaged_disk_is_whole_or_held_at_what_reads`]:
/// what cannot go on fails it.
fn walked(tc: &TestCase) -> TestResult {
    let mut h = History::new(1 + below(tc, 1 << 20))?;
    for _ in 0..below(tc, 40) {
        h.step(tc)?;
    }
    let chunks = h.chunks()?;
    h.close()?;
    let hit = damage(tc, &mut h)?;
    let both = |copy: fn(u32) -> Part| hit.contains(&Some(copy(0))) && hit.contains(&Some(copy(1)));
    let events = h.rig.open(Policy::Report)?;
    if both(Part::Header) {
        // Two flips of one bit of one copy undo each other: then it opens.
        let refused = events == [Event::Failed(WalError::not_a_pool())];
        assert!(
            refused || events.last() == Some(&Event::Ready),
            "{events:?}"
        );
        return Ok(());
    }
    assert_eq!(events.last(), Some(&Event::Ready), "{hit:?}: {events:?}");
    let slot = h.log.slot();
    if !events
        .iter()
        .any(|e| matches!(e, Event::Opened { log, .. } if log.slot() == slot))
    {
        // The log is gone only with its block of the table, and reported.
        assert!(
            events.contains(&Event::Unreadable { slot }),
            "{hit:?}: {events:?}"
        );
        assert!(
            hit.iter().any(|p| matches!(p, Some(Part::Table(..)))),
            "{hit:?}"
        );
        return Ok(());
    }
    let (log, report) = TestRig::opened(&events, slot)?;
    if hit.is_empty() {
        assert!(!report.held(), "no bit was flipped (W10): {report:?}");
    }
    if !report.held() {
        // Whole: exactly the history's entries.
        assert_eq!(
            (report.first(), report.prefix()),
            (h.first, h.last()),
            "{hit:?}"
        );
        for (op, size, fill) in h.entries.clone() {
            assert_eq!(h.read(log, op)?, Ok((size, fill)), "op {op}, {hit:?}");
        }
        return Ok(());
    }
    held_at_what_reads(&mut h, log, report, &hit, &chunks)
}

/// Bits flipped in the closed pool of `h`; the part of the pool each fell
/// in.
fn damage(tc: &TestCase, h: &mut History) -> TestResult<Vec<Option<Part>>> {
    // Bits flipped in the closed pool: none, one, or a few; each anywhere,
    // or in the first hundred bytes of an entry the history wrote, since
    // a bit anywhere seldom falls in an entry.
    let block = u64::from(BLOCK);
    let entries: Vec<u64> = (h.rig.io().since(0))
        .filter_map(|op| match op.describe() {
            (Kind::WriteSpans, _, at) => at,
            _ => None,
        })
        .collect();
    let mut hit = Vec::new();
    for _ in 0..below(tc, 4) {
        let at = if entries.is_empty() || below(tc, 2) == 0 {
            below(tc, h.rig.config().pool_bytes())
        } else {
            entries[below(tc, entries.len() as u64) as usize] + below(tc, 100)
        };
        let bit = u8::try_from(below(tc, 8)).unwrap_or(0);
        must(
            h.rig
                .io_mut()
                .inner_mut()
                .corrupt_medium_bit("/pool", at, bit),
            "a bit",
        )?;
        hit.push(part_at(h.rig.config(), at / block));
    }
    Ok(hit)
}

/// The log `log` of `h`, opened held as `report` says, `hit` where bits
/// were flipped and `chunks` the chunks its entries lay in: it is held
/// for a reason, at what reads, and whole again once truncated there.
fn held_at_what_reads(
    h: &mut History,
    log: Log,
    report: Report,
    hit: &[Option<Part>],
    chunks: &[u32],
) -> TestResult {
    // Held: for a bit flipped in its block of the table, or in a chunk
    // its entries lie in; nothing else may hold it.
    let holds = |p: &Option<Part>| {
        matches!(p, Some(Part::Table(..)))
            || matches!(*p, Some(Part::Chunk(chunk)) if chunks.contains(&chunk))
    };
    assert!(
        hit.iter().any(holds),
        "{hit:?}, chunks {chunks:?}: {report:?}"
    );
    // Every op through the log's last is in the prefix, or among those
    // the report names missing or unjudged (W3).
    let within =
        |range: Option<(u64, u64)>, op: u64| range.is_some_and(|(a, b)| (a..=b).contains(&op));
    for op in report.first()..=h.last() {
        assert!(
            op <= report.prefix() || within(report.missing(), op) || within(report.unjudged(), op),
            "op {op} of {} is neither in the prefix nor reported: {report:?}, {hit:?}",
            h.last()
        );
    }
    // Every entry of its prefix reads back as one appended with its op,
    // through whichever copy of the table it was found (W4, W11).
    for op in report.first()..=report.prefix() {
        let read = h.read(log, op)?;
        let appended = h
            .archive
            .iter()
            .any(|&(o, size, fill)| Ok((size, fill)) == read && o == op);
        assert!(appended, "op {op} of a held log reads as {read:?}, {hit:?}");
    }
    // Its user ends the hold at the prefix, and the log is whole again.
    let prefix = report.prefix();
    must(
        h.rig.call(|logs, io, x| logs.truncate(io, x, log, prefix)),
        "truncate a held log",
    )?;
    let resolved = h.rig.settle()?;
    assert!(resolved.contains(&Event::Truncated { log }), "{resolved:?}");
    let again = h.rig.reopen(Policy::Report)?;
    let (_, whole) = TestRig::opened(&again, h.log.slot())?;
    assert!(!whole.held(), "resolved, and held again: {whole:?}");
    assert_eq!(whole.prefix(), report.prefix());
    Ok(())
}
