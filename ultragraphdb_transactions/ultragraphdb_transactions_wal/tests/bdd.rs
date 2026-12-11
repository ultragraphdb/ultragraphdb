/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! The scenarios of the pooled write-ahead log (`openspec/changes/adopt-longshore-wal/specs/pooled-log/spec.md`), on
//! the simulator: what a log is given it keeps, what a set cannot take it refuses at once, and two sets share one
//! backend.

use core::fmt;

use cucumber::{World, given, then, when};
use longshore_common::io::extents::Extent;
use longshore_common::io::{Completions, Io};
use longshore_common::sim::{DiskConfig, Faults, SimIo};
use longshore_file::Span;
use longshore_file::check::Spy;
use ultragraphdb_tool_bdd::{Context, TestError, TestResult, features_dir};

use ultragraphdb_transactions_wal::{
    Event, Extents, Format, Log, Logs, Plain, PlainBody, Policy, RefusedError, TestRig, WalConfig,
};

/// Bytes of a block.
const BLOCK: u32 = TestRig::BLOCK;
/// The entries the first scenario appends, by op from 1: their sizes. Their bodies are filled with their op.
const SIZES: [u32; 5] = [100, 5000, BLOCK, 2 * BLOCK, 300];

#[derive(World)]
#[world(init = Self::new)]
struct Steps {
    /// The set of the first two scenarios, with its log.
    rig: Option<(TestRig, Log)>,
    /// The two sets of the third, on one backend.
    shared: Option<Shared>,
    /// What each refused call returned, what it should have, and how many operations it submitted.
    refusals: Vec<(Result<u64, RefusedError>, RefusedError, u64)>,
}

impl Steps {
    const fn new() -> Self {
        Self {
            rig: None,
            shared: None,
            refusals: Vec::new(),
        }
    }

    fn rig(&mut self) -> TestResult<(&mut TestRig, Log)> {
        let (rig, log) = self.rig.as_mut().context("a pool with a log")?;
        Ok((rig, *log))
    }
}

impl fmt::Debug for Steps {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Steps")
            .field("rig", &self.rig.as_ref().map(|r| r.1))
            .field("shared", &self.shared.is_some())
            .field("refusals", &self.refusals)
            .finish()
    }
}

/// A `Result` of the set's whose error has only `Debug` (the file set's and the backend's), as the test's failure.
fn debug<V, E: fmt::Debug>(value: Result<V, E>, what: &str) -> TestResult<V> {
    value.map_err(|e| TestError::new(format!("{what}: {e:?}")))
}

/// The first byte of the body of an entry `fill`ed with it.
fn fill_of(op: u64) -> TestResult<u8> {
    u8::try_from(op).context("an op of one byte")
}

/// Read op `op` of `log` into an extent of its own: its size and the first byte of its body, verified by the set and its
/// header by the format.
fn read(rig: &mut TestRig, log: Log, op: u64) -> TestResult<(u32, u8)> {
    let extent = rig.x_mut().take().context("an extent to read into")?;
    let into = (extent, 0, 2 * BLOCK);
    rig.call(|logs, io, x| logs.read(io, x, log, op, into))
        .context("read")?;
    let size = rig
        .settle()?
        .iter()
        .find_map(|e| read_size(e, op))
        .context("the entry read and verified")?;
    let bytes = rig.io_mut().buf(extent.buf());
    let mut body = PlainBody::default();
    Plain::body_add(&mut body, &bytes[64..size as usize]);
    assert!(
        Plain::header_holds(&bytes[..64]) && Plain::body_holds(&bytes[..64], &body),
        "op {op} does not verify"
    );
    let first = bytes[64];
    let _: bool = debug(rig.x_mut().release(extent), "release")?;
    Ok((size, first))
}

/// The size of op `op` if `event` reports it read and verified.
const fn read_size(event: &Event, op: u64) -> Option<u32> {
    if let Event::Read {
        op: o,
        result: Ok(size),
        ..
    } = *event
        && o == op
    {
        Some(size)
    } else {
        None
    }
}

/// The events of the set since the last call, and that `event` is among them.
fn expect(rig: &mut TestRig, event: Event) -> TestResult<Vec<Event>> {
    let events = rig.settle()?;
    assert!(events.contains(&event), "{event:?} is not among {events:?}");
    Ok(events)
}

/// What `call` returned, any value as 0, and how many operations it submitted.
fn counted<V>(
    rig: &mut TestRig,
    call: impl FnOnce(&mut TestRig) -> Result<V, RefusedError>,
) -> (Result<u64, RefusedError>, u64) {
    let before = rig.submitted();
    let got = call(rig).map(|_| 0);
    (got, rig.submitted() - before)
}

/// A call's outcome and its submissions, beside the refusal it should have met.
const fn refusal(
    (got, submitted): (Result<u64, RefusedError>, u64),
    want: RefusedError,
) -> (Result<u64, RefusedError>, RefusedError, u64) {
    (got, want, submitted)
}

/// An append to `log` refused or taken, with how many operations it submitted.
fn append_counted(
    rig: &mut TestRig,
    log: Log,
    size: u32,
) -> TestResult<(Result<u64, RefusedError>, u64)> {
    let before = rig.submitted();
    let (extent, spans) = rig.entry(size, 1)?;
    let taken = rig.call(|logs, io, x| logs.append(io, x, log, &spans));
    let submitted = rig.submitted() - before;
    if taken.is_err() {
        let _: bool = debug(rig.x_mut().release(extent), "release")?;
    }
    Ok((taken, submitted))
}

#[given("a pool created on the simulator, holding one log")]
fn a_pool(w: &mut Steps) -> TestResult {
    w.rig = Some(TestRig::with_log()?);
    Ok(())
}

#[when(
    "entries are appended, flushed, read back, cut by a truncation and continued, a record is set, the log is trimmed, \
     and the pool is closed and opened again"
)]
fn kept(w: &mut Steps) -> TestResult {
    let (rig, log) = w.rig()?;
    for (op, size) in (1u64..).zip(SIZES) {
        assert_eq!(rig.append(log, size, fill_of(op)?)?, op);
        // Six blocks are the window: the first three entries are flushed before the others are appended.
        if op == 3 {
            let _: Vec<Event> = expect(rig, Event::Flushed { log, op: 3 })?;
        }
    }
    let _: Vec<Event> = expect(rig, Event::Flushed { log, op: 5 })?;
    for (op, size) in (1u64..).zip(SIZES) {
        assert_eq!(read(rig, log, op)?, (size, fill_of(op)?));
    }
    rig.call(|logs, io, x| logs.truncate(io, x, log, 3))
        .context("truncate")?;
    let _: Vec<Event> = expect(rig, Event::Truncated { log })?;
    assert_eq!(rig.append(log, 700, 40)?, 4);
    rig.call(|logs, io, x| logs.set_record(io, x, log, b"view 3"))
        .context("record")?;
    let events = expect(rig, Event::RecordSet { log })?;
    assert!(
        events.contains(&Event::Flushed { log, op: 4 }),
        "{events:?}"
    );
    rig.call(|logs, io, x| logs.trim(io, x, log, 2))
        .context("trim")?;
    let _: Vec<Event> = expect(rig, Event::Trimmed { log })?;
    let reopened = rig.reopen(Policy::Report)?;
    assert!(reopened.contains(&Event::Ready), "{reopened:?}");
    let (again, report) = TestRig::opened(&reopened, log.slot())?;
    assert!(!report.held(), "the log was held: {report:?}");
    w.rig = w.rig.take().map(|(kept, _)| (kept, again));
    Ok(())
}

#[then(
    "the log opens whole with what it held, and its entries and its record read back as they were written"
)]
fn kept_whole(w: &mut Steps) -> TestResult {
    let (rig, log) = w.rig()?;
    let logs = rig.logs();
    assert_eq!(
        (logs.beginning(log), logs.last(log), logs.flushed(log)),
        (Ok(3), Ok(4), Ok(4))
    );
    assert_eq!(logs.record(log).map(<[u8]>::to_vec), Ok(b"view 3".to_vec()));
    assert_eq!(read(rig, log, 3)?, (BLOCK, 3));
    assert_eq!(read(rig, log, 4)?, (700, 40));
    Ok(())
}

#[when(
    "a call names a stale handle, an entry larger than its class, a truncation or a trim past the log, an identity a log \
     of the set already has or a class there is not, an append beyond the window, or an append to a closed set"
)]
fn refused(w: &mut Steps) -> TestResult {
    let mut refusals = Vec::new();
    let (rig, log) = w.rig()?;
    // A handle of a log removed since: the class holds two logs.
    let gone = rig.add(8)?;
    rig.call(|logs, io, x| logs.remove(io, x, gone))
        .context("remove")?;
    let _: Vec<Event> = expect(rig, Event::Removed { log: gone })?;
    refusals.push(refusal(
        append_counted(rig, gone, 100)?,
        RefusedError::stale(),
    ));
    refusals.push(refusal(
        append_counted(rig, log, 3 * BLOCK)?,
        RefusedError::too_large(),
    ));
    refusals.push(refusal(
        counted(rig, |r| r.call(|logs, io, x| logs.truncate(io, x, log, 1))),
        RefusedError::range(),
    ));
    refusals.push(refusal(
        counted(rig, |r| r.call(|logs, io, x| logs.trim(io, x, log, 1))),
        RefusedError::range(),
    ));
    // An identity a log of the set has, and a class there is not.
    refusals.push(refusal(
        counted(rig, |r| r.call(|logs, io, x| logs.add(io, x, 0, 7))),
        RefusedError::range(),
    ));
    refusals.push(refusal(
        counted(rig, |r| r.call(|logs, io, x| logs.add(io, x, 9, 8))),
        RefusedError::range(),
    ));
    // Three entries of two blocks fill the window of six.
    for op in 1..=3 {
        assert_eq!(rig.append(log, 2 * BLOCK, 1)?, op);
    }
    refusals.push(refusal(
        append_counted(rig, log, 100)?,
        RefusedError::window(),
    ));
    let _: Vec<Event> = expect(rig, Event::Flushed { log, op: 3 })?;
    rig.call(|logs, io, x| logs.close(io, x)).context("close")?;
    let _: Vec<Event> = expect(rig, Event::Closed)?;
    refusals.push(refusal(
        append_counted(rig, log, 100)?,
        RefusedError::not_open(),
    ));
    w.refusals = refusals;
    Ok(())
}

#[then("each call is refused with its refusal at once, and nothing is submitted for it")]
fn refused_at_once(w: &mut Steps) -> TestResult {
    assert_eq!(w.refusals.len(), 8);
    for (n, (got, want, submitted)) in w.refusals.iter().enumerate() {
        assert_eq!(*got, Err(*want), "refusal {n}");
        assert_eq!(*submitted, 0, "refusal {n} submitted an operation");
    }
    Ok(())
}

/// Two sets of logs on one simulated backend, each with its own share of the backend's tokens and its own pool.
struct Shared {
    io: Spy<SimIo>,
    x: Extents,
    out: Completions,
    sets: [Logs<Plain>; 2],
    /// The log of each set, by set, once added.
    logs: Vec<Log>,
    /// Completions no set took, or more than one did.
    strays: usize,
}

impl Shared {
    /// Two sets of `TestRig::sizes()` planned one after the other on the rig's limits, on one simulated disk.
    fn new() -> TestResult<Self> {
        let sizes = TestRig::sizes();
        let (limits, first) =
            WalConfig::plan(TestRig::limits(), sizes).context("the first plan")?;
        let base = first.token_base() + first.tokens();
        let (limits, second) =
            WalConfig::plan(limits, sizes.with_token_base(base)).context("the second plan")?;
        let mut sim = SimIo::new(limits, 5, Faults::NONE);
        sim.setup_disk(disk());
        let io = Spy::new(sim, 4096);
        let mut x = Extents::new(limits.aligned(0), limits.aligned_buffers());
        let sets = [
            Logs::new(first, &limits, &mut x).context("the first set")?,
            Logs::new(second, &limits, &mut x).context("the second set")?,
        ];
        Ok(Self {
            io,
            x,
            out: Completions::new(64),
            sets,
            logs: Vec::new(),
            strays: 0,
        })
    }

    /// Turn the backend until nothing is in flight, routing each completion to the set that takes it; the events of
    /// each set, by set.
    fn settle(&mut self) -> TestResult<[Vec<Event>; 2]> {
        let mut events = [Vec::new(), Vec::new()];
        for _ in 0..200_000 {
            let wait = self.io.outstanding() > 0;
            debug(self.io.tick(wait, &mut self.out), "tick")?;
            while let Some(c) = self.out.pop() {
                // Each set is offered every completion: exactly one may take it.
                let mut taken = 0;
                for set in &mut self.sets {
                    if set.on_completion(&mut self.io, &mut self.x, c) {
                        taken += 1;
                    }
                }
                if taken != 1 {
                    self.strays += 1;
                }
            }
            let before = events.iter().map(Vec::len).sum::<usize>();
            for (n, set) in self.sets.iter_mut().enumerate() {
                set.poll(&mut self.io, &mut self.x);
                while let Some(event) = set.next_event() {
                    events[n].push(event);
                }
            }
            if self.io.outstanding() == 0 && events.iter().map(Vec::len).sum::<usize>() == before {
                return Ok(events);
            }
        }
        Err(TestError::new("the sets did not come to rest"))
    }

    /// An entry of `size` bytes whose body is `fill`, in an extent of its own, unsealed.
    fn entry(&mut self, size: u32, fill: u8) -> TestResult<Extent> {
        let extent = self.x.take().context("an extent for an entry")?;
        let len = (size.div_ceil(BLOCK) * BLOCK) as usize;
        let bytes = &mut self.io.buf(extent.buf())[..len];
        bytes.fill(0);
        bytes[64..size as usize].fill(fill);
        bytes[40..44].copy_from_slice(&size.to_le_bytes());
        Ok(extent)
    }

    /// Append an entry of `size` bytes filled with `fill` to the log of set `n`, in as many spans as it has blocks.
    fn append(&mut self, n: usize, size: u32, fill: u8) -> TestResult<u64> {
        let extent = self.entry(size, fill)?;
        let spans: Vec<Span> = (0..size.div_ceil(BLOCK))
            .map(|b| Span::Extent {
                extent,
                at: b * BLOCK,
                len: BLOCK,
            })
            .collect();
        let op = self.sets[n]
            .append(&mut self.io, &mut self.x, self.logs[n], &spans)
            .context("append")?;
        let _: bool = debug(self.x.release(extent), "release")?;
        Ok(op)
    }

    /// Read op `op` of the log of set `n`: its size and the first byte of its body.
    fn read(&mut self, n: usize, op: u64) -> TestResult<(u32, u8)> {
        let extent = self.x.take().context("an extent to read into")?;
        let into = (extent, 0, 2 * BLOCK);
        self.sets[n]
            .read(&mut self.io, &mut self.x, self.logs[n], op, into)
            .context("read")?;
        let size = self.settle()?[n]
            .iter()
            .find_map(|e| read_size(e, op))
            .context("the entry read and verified")?;
        let first = self.io.buf(extent.buf())[64];
        let _: bool = debug(self.x.release(extent), "release")?;
        Ok((size, first))
    }
}

/// A simulated disk that holds both pools.
const fn disk() -> DiskConfig {
    DiskConfig::BASE
        .with_max_files(8)
        .with_max_dirs(4)
        .with_max_bytes_per_file(1 << 20)
        .with_max_name_len(64)
        .with_write_log_entries(256)
        .with_write_log_bytes(2 << 20)
        .with_read_error_sectors(8)
        .with_sector_size(512)
}

#[given("two sets planned on one simulated backend, each with its own pool and one log")]
fn two_sets(w: &mut Steps) -> TestResult {
    let mut shared = Shared::new()?;
    for (n, path) in ["/pool-first", "/pool-second"].into_iter().enumerate() {
        shared.sets[n]
            .create(&mut shared.io, &mut shared.x, path)
            .context("create")?;
        assert!(shared.settle()?[n].contains(&Event::Ready));
        let log = shared.sets[n]
            .add(&mut shared.io, &mut shared.x, 0, 7)
            .context("add")?;
        shared.logs.push(log);
        assert!(shared.settle()?[n].contains(&Event::Added { log }));
    }
    w.shared = Some(shared);
    Ok(())
}

#[when("each appends entries to its log")]
fn both_append(w: &mut Steps) -> TestResult {
    let shared = w.shared.as_mut().context("two sets")?;
    // Three entries of each set's size: within each window.
    for op in 1..=3 {
        let fill = fill_of(op)?;
        assert_eq!(shared.append(0, 100, fill)?, op);
        assert_eq!(shared.append(1, 5000, fill)?, op);
    }
    Ok(())
}

#[then(
    "every completion reaches the set that submitted it, and each set reads back its own entries alone"
)]
fn each_its_own(w: &mut Steps) -> TestResult {
    let shared = w.shared.as_mut().context("two sets")?;
    let events = shared.settle()?;
    for n in 0..2 {
        let log = shared.logs[n];
        assert!(
            events[n].contains(&Event::Flushed { log, op: 3 }),
            "set {n} did not flush: {events:?}"
        );
    }
    assert_eq!(
        shared.strays, 0,
        "completions no set took, or more than one did"
    );
    for op in 1..=3 {
        assert_eq!(shared.read(0, op)?, (100, fill_of(op)?));
        assert_eq!(shared.read(1, op)?, (5000, fill_of(op)?));
    }
    Ok(())
}

fn main() -> TestResult {
    futures::executor::block_on(
        Steps::cucumber()
            .fail_on_skipped()
            .run_and_exit(features_dir()?),
    );
    Ok(())
}
