// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The set of logs: its tables, how it is built, and what it reports.

use crate::chunks::Chunks;
use crate::phase::{Barrier, Job, Opening, Reading, TableBlock, Work};
use crate::state::LogState;
use crate::{ConfigError, Event, Format, Log, Refused, WalConfig};
use core::marker::PhantomData;
use longshore_common::io::Limits;
use longshore_common::io::extents::{Extent, Extents};
use longshore_file::{File, Files};
use std::collections::VecDeque;

/// What the set is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum SetState {
    /// No pool.
    Empty,
    /// A pool is being created.
    Making,
    /// A pool is being opened.
    Opening,
    /// A pool: every call is taken.
    Ready,
    /// Poisoned: only `close` and reads.
    Poisoned,
    /// Closing.
    Closing,
    /// Creating or opening failed: draining in-flight ops and closing files.
    Failing,
}

/// What a record of the file set is doing for the set of logs.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(crate) enum Tag {
    /// Nothing of the set's.
    None,
    /// A step of creating or closing the pool.
    Pool,
    /// The write of the entry with this op of the log in this slot.
    Entry { slot: u32, op: u64 },
    /// The write of this block of the table, by a barrier.
    Table { index: u32 },
    /// A barrier's sync.
    Sync,
    /// The write of the record of the log in this slot.
    Record { slot: u32 },
    /// The read in this slot of the reads' table.
    Read { n: u32 },
    /// A read or a write of opening, in this scan buffer.
    Open { n: u32 },
    /// Opening's writing again of a table block or a record, or its sync.
    Settle,
    /// The write of a repair of the log in this slot.
    Repair { slot: u32 },
}

/// How much of what its plan gave it a set has in use.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Usage {
    logs: u32,
    chunks_free: u32,
    writes: u32,
    reads: u32,
    barriers: u64,
}

impl Usage {
    /// Barriers completed since the pool was created or opened, those of
    /// the opening itself among them: each is one sync of the pool, or
    /// with durable writes none. 0 for a set with no pool.
    pub const fn barriers(&self) -> u64 {
        self.barriers
    }

    /// Log slots that hold a log: one being added, an open one or a held
    /// one.
    pub const fn logs(&self) -> u32 {
        self.logs
    }

    /// Chunks of the pool a log can take now: no log's, not dropped by
    /// one whose barrier has yet to complete, and not kept from a held
    /// log's chain cut at opening.
    pub const fn chunks_free(&self) -> u32 {
        self.chunks_free
    }

    /// Writes of entries in flight, and, while a pool is created, the
    /// writes of zeros that fill it: both are bounded by `with_writes`.
    pub const fn writes(&self) -> u32 {
        self.writes
    }

    /// Reads of entries in flight, or done and waiting to be reported:
    /// together at most `with_reads`.
    pub const fn reads(&self) -> u32 {
        self.reads
    }
}

/// A set of logs sharing one pool file.
///
/// Built once from a [`WalConfig`], then driven from the caller's loop:
/// give it every completion ([`Logs::on_completion`]), call
/// [`Logs::poll`], and take events until [`Logs::next_event`] is `None`.
pub struct Logs<F: Format> {
    pub(crate) config: WalConfig,
    pub(crate) limits: Limits,
    pub(crate) files: Files,
    pub(crate) state: SetState,
    pub(crate) pool: Option<File>,
    pub(crate) dir: Option<File>,
    pub(crate) path: Box<[u8]>,
    pub(crate) path_len: usize,
    pub(crate) tags: Box<[Tag]>,
    /// Events of the set itself.
    pub(crate) set_events: VecDeque<Event>,
    /// A buffer of zeros.
    pub(crate) zero: Extent,
    /// The buffers opening's walks read into, one a walk.
    pub(crate) scan: Box<[Extent]>,
    /// The buffers the set stages its own blocks in.
    pub(crate) staging: Box<[Extent]>,
    /// Writes of entries in flight, and of zeros while the pool is made.
    pub(crate) writes_flying: u32,
    /// Operations of the pool in flight but its close: what a close waits
    /// for.
    pub(crate) busy: u32,
    pub(crate) work: Work,
    /// The logs, by slot.
    pub(crate) logs: Box<[LogState]>,
    pub(crate) chunks: Chunks,
    /// The table's blocks: which copy holds each one's newest version.
    pub(crate) blocks: Box<[TableBlock]>,
    pub(crate) barrier: Barrier,
    /// Barriers completed since the pool was created or opened: a count
    /// for [`Usage`], which nothing the set does depends on. The
    /// barrier's own number goes on from what opening found on the disk.
    pub(crate) barriers_done: u64,
    /// Whether something waits for a barrier.
    pub(crate) due: bool,
    /// The slots of logs with something to report, in order.
    pub(crate) eventful: VecDeque<u32>,
    pub(crate) reads: Box<[Option<Reading>]>,
    pub(crate) read_events: VecDeque<Event>,
    /// Every log's record area, as its user was last told it is durable.
    pub(crate) areas: Box<[u8]>,
    /// Whether the set is poisoned, also once it is closing.
    pub(crate) poisoned: bool,
    /// Whether the pool's close was submitted.
    pub(crate) closing_sent: bool,
    /// Failure awaiting drain of in-flight ops and closes before `Failed`.
    pub(crate) fail_error: Option<crate::WalError>,
    /// File close operations in flight while failing.
    pub(crate) fail_closing: u32,
    /// Whether the set is being polled: a barrier starts only then.
    pub(crate) polling: bool,
    /// `Ready` is reported when every log has been.
    pub(crate) ready_pending: bool,
    /// Where opening is.
    pub(crate) opening: Opening,
    /// What each scan buffer is doing for opening, or for a repair.
    pub(crate) jobs: Box<[Job]>,
    /// Repairs that wait for room: a marked entry's write, a walk.
    pub(crate) repairs: u32,
    pub(crate) format: PhantomData<F>,
}

/// Events of the set itself that can wait at once: ready or failed,
/// poisoned, closed.
const SET_EVENTS: usize = 4;

/// `count` buffers of `x`, for the set's own.
fn taken(x: &mut Extents, count: usize) -> Result<Box<[Extent]>, ConfigError> {
    let mut buffers = Vec::with_capacity(count);
    for _ in 0..count {
        buffers.push(x.take().ok_or(ConfigError::Extents)?);
    }
    Ok(buffers.into_boxed_slice())
}

impl<F: Format> Logs<F> {
    /// The set for `config`, planned into `limits`. It takes
    /// [`WalConfig::own_extents`] buffers from `x` for itself; every table
    /// is made here, and nothing is allocated after.
    ///
    /// Refused, with nothing taken from `x`: a format whose header is
    /// empty, larger than a block or larger than a class's largest entry,
    /// or whose [`Format::SUM_BITS`] is 0 or above 128
    /// ([`ConfigError::Format`]); and an `x` with fewer free buffers than
    /// the set takes ([`ConfigError::Extents`]).
    pub fn new(
        config: WalConfig,
        limits: &Limits,
        x: &mut Extents,
    ) -> Result<Logs<F>, ConfigError> {
        let block = config.geometry.block;
        Self::suits(&config)?;
        let records = usize::try_from(config.files.tokens()).map_err(|_| ConfigError::Tokens)?;
        let reads = config.sizes.reads as usize;
        // One buffer of zeros, one to scan with for each read planned,
        // and those the set stages its own blocks in. Nothing is taken
        // unless everything can be: a build that fails keeps none of its
        // caller's buffers.
        let own = config.own_extents as usize;
        if x.free_count() < own {
            return Err(ConfigError::Extents);
        }
        let zero = x.take().ok_or(ConfigError::Extents)?;
        let scan = taken(x, reads)?;
        let staging = taken(x, own.saturating_sub(1 + reads))?;
        let files = Files::new(config.files, limits);
        let g = &config.geometry;
        let mut logs = Vec::with_capacity(g.logs as usize);
        for class in config.sizes.classes() {
            for _ in 0..class.logs {
                logs.push(LogState::new(*class, config.sizes.spans));
            }
        }
        let area = crate::geometry::record_area(block) as usize;
        Ok(Logs {
            config,
            limits: *limits,
            files,
            state: SetState::Empty,
            pool: None,
            dir: None,
            path: vec![0; config.files.path_max() as usize].into_boxed_slice(),
            path_len: 0,
            tags: vec![Tag::None; records].into_boxed_slice(),
            set_events: VecDeque::with_capacity(SET_EVENTS),
            zero,
            scan,
            staging,
            writes_flying: 0,
            busy: 0,
            work: Work::IDLE,
            logs: logs.into_boxed_slice(),
            chunks: Chunks::new(g.chunks),
            blocks: vec![TableBlock::default(); g.table_blocks as usize].into_boxed_slice(),
            barrier: Barrier::IDLE,
            barriers_done: 0,
            due: false,
            eventful: VecDeque::with_capacity(g.logs as usize),
            reads: vec![None; reads].into_boxed_slice(),
            read_events: VecDeque::with_capacity(reads),
            areas: vec![0; area * g.logs as usize].into_boxed_slice(),
            poisoned: false,
            closing_sent: false,
            fail_error: None,
            fail_closing: 0,
            polling: false,
            ready_pending: false,
            opening: Opening::IDLE,
            jobs: vec![Job::Free; reads].into_boxed_slice(),
            repairs: 0,
            format: PhantomData,
        })
    }

    /// Whether the format suits the plan: a header that lies in one block
    /// and in the largest entry of every class, and a checksum of 1 to
    /// 128 bits.
    fn suits(config: &WalConfig) -> Result<(), ConfigError> {
        if F::HEADER == 0 || F::HEADER > config.geometry.block as usize {
            return Err(ConfigError::Format);
        }
        // A class whose largest entry is smaller than a header takes no
        // entry at all.
        let headless = |c: &crate::LogClass| (c.entry_max as usize) < F::HEADER;
        if config.sizes.classes().iter().any(headless) {
            return Err(ConfigError::Format);
        }
        if F::SUM_BITS == 0 || F::SUM_BITS > u128::BITS {
            return Err(ConfigError::Format);
        }
        Ok(())
    }

    /// The plan this set was built from.
    pub const fn config(&self) -> &WalConfig {
        &self.config
    }

    /// The pool, if the set is ready to take a call.
    pub(crate) fn ready(&self) -> Result<File, Refused> {
        match self.state {
            SetState::Ready => self.pool.ok_or(Refused::NotOpen),
            SetState::Poisoned => Err(Refused::Poisoned),
            SetState::Empty
            | SetState::Making
            | SetState::Opening
            | SetState::Closing
            | SetState::Failing => Err(Refused::NotOpen),
        }
    }

    /// The slot of `log`, if the handle is not stale.
    pub(crate) fn live(&self, log: Log) -> Result<u32, Refused> {
        match self.logs.get(log.slot as usize) {
            Some(l) if l.generation == log.generation && l.slot() != crate::state::Slot::Free => {
                Ok(log.slot)
            }
            Some(_) | None => Err(Refused::Stale),
        }
    }

    /// The record area of `log` as it was last reported durable; empty for
    /// a log that has set none.
    pub fn record(&self, log: Log) -> Result<&[u8], Refused> {
        let slot = self.live(log)?;
        let area = crate::geometry::record_area(self.config.geometry.block) as usize;
        let at = slot as usize * area;
        let len = self.logs[slot as usize].area.len as usize;
        Ok(&self.areas[at..at + len])
    }

    /// What the set has in use.
    pub fn usage(&self) -> Usage {
        let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
        let held = self
            .logs
            .iter()
            .filter(|l| l.slot() != crate::state::Slot::Free);
        let reading = self.reads.iter().filter(|r| r.is_some()).count();
        Usage {
            logs: count(held.count()),
            chunks_free: self.chunks.free(),
            writes: self.writes_flying,
            reads: count(reading + self.read_events.len()),
            barriers: self.barriers_done,
        }
    }

    /// The log's `flushed`: an op at or below which every entry is
    /// durable.
    pub fn flushed(&self, log: Log) -> Result<u64, Refused> {
        Ok(self.logs[self.live(log)? as usize].flushed.op)
    }

    /// The last op appended to the log.
    pub fn last(&self, log: Log) -> Result<u64, Refused> {
        Ok(self.logs[self.live(log)? as usize].last.op)
    }

    /// The first op the log holds, or will.
    pub fn beginning(&self, log: Log) -> Result<u64, Refused> {
        Ok(self.logs[self.live(log)? as usize].begin_op)
    }
}
