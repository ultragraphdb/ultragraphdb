// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The latency of every entry: when each entry a log has not yet flushed
//! was appended, and the latencies counted. Both are made before the
//! measured loop and take a sample without allocating, however many.

#![expect(
    clippy::disallowed_methods,
    reason = "a benchmark reads the wall clock: it measures the log, not a simulation"
)]

use crate::die::die;
use std::time::Instant;

/// Latencies below this many microseconds are counted exactly.
const EXACT: usize = 1 << 20;
/// Above, a power of two is divided in this many parts: a latency is
/// counted within a sixty-fourth of itself.
const PARTS: u32 = 64;
const EXACT_BITS: u32 = EXACT.trailing_zeros();
const PART_BITS: u32 = PARTS.trailing_zeros();

/// Latencies in microseconds, counted by value.
pub(crate) struct Latencies {
    exact: Box<[u64]>,
    coarse: Box<[u64]>,
    count: u64,
    max: u32,
}

impl Latencies {
    pub(crate) fn new() -> Latencies {
        Latencies {
            exact: vec![0; EXACT].into_boxed_slice(),
            coarse: vec![0; ((u32::BITS - EXACT_BITS) * PARTS) as usize].into_boxed_slice(),
            count: 0,
            max: 0,
        }
    }

    pub(crate) fn add(&mut self, micros: u32) {
        self.count += 1;
        self.max = self.max.max(micros);
        if let Some(n) = self.exact.get_mut(micros as usize) {
            *n += 1;
            return;
        }
        let top = micros.ilog2();
        let part = (micros >> (top - PART_BITS)) & (PARTS - 1);
        self.coarse[((top - EXACT_BITS) * PARTS + part) as usize] += 1;
    }

    /// Forget every sample.
    pub(crate) fn clear(&mut self) {
        self.exact.fill(0);
        self.coarse.fill(0);
        self.count = 0;
        self.max = 0;
    }

    /// Samples taken.
    pub(crate) const fn count(&self) -> u64 {
        self.count
    }

    /// The largest sample.
    pub(crate) const fn max(&self) -> u32 {
        self.max
    }

    /// The sample `percent` hundredths of the way up, of the samples in
    /// order, by nearest rank; 0 with none.
    pub(crate) fn at(&self, percent: u64) -> u32 {
        let rank = (self.count * percent).div_ceil(100).saturating_sub(1);
        let mut seen = 0;
        for (micros, n) in (0u32..).zip(&*self.exact) {
            seen += n;
            if seen > rank {
                return micros;
            }
        }
        for (i, n) in (0u32..).zip(&*self.coarse) {
            seen += n;
            if seen > rank {
                let low = (PARTS + i % PARTS) << (i / PARTS + EXACT_BITS - PART_BITS);
                return low.min(self.max);
            }
        }
        self.max
    }
}

/// When each entry a log has appended and not yet flushed was appended.
pub(crate) struct Pending {
    times: Box<[Instant]>,
    /// The last op appended.
    last: u64,
    /// The op the log was last reported flushed through.
    flushed: u64,
    /// The last op appended before the measured window: no sample is
    /// taken at or below it.
    before: u64,
}

impl Pending {
    /// For a log whose last op is `last`, all of it flushed, with a window
    /// of `window` entries. A log has at most a window not flushed, and at
    /// most one more between a rise of its `flushed` and the event that
    /// reports it.
    pub(crate) fn new(window: u32, last: u64) -> Pending {
        let slots = (window as usize * 2).next_power_of_two();
        Pending {
            times: vec![Instant::now(); slots].into_boxed_slice(),
            last,
            flushed: last,
            before: last,
        }
    }

    fn slot(&self, op: u64) -> usize {
        (op % self.times.len() as u64) as usize
    }

    /// Entry `op` was appended; its clock started at `at`.
    pub(crate) fn appended(&mut self, op: u64, at: Instant) {
        if op - self.flushed > self.times.len() as u64 {
            die("more entries not flushed than twice the window");
        }
        let slot = self.slot(op);
        self.times[slot] = at;
        self.last = op;
    }

    /// The log is flushed through `op`, seen at `now`: a sample for every
    /// entry from its last flushed op up to `op`. The entries it newly
    /// covers, sampled or not.
    pub(crate) fn flushed(&mut self, op: u64, now: Instant, into: &mut Latencies) -> u64 {
        for entry in self.flushed.max(self.before) + 1..=op {
            let micros = now.duration_since(self.times[self.slot(entry)]).as_micros();
            into.add(u32::try_from(micros).unwrap_or(u32::MAX));
        }
        let covered = op.saturating_sub(self.flushed);
        self.flushed = self.flushed.max(op);
        covered
    }

    /// The measured window starts: what was appended before it is not
    /// sampled.
    pub(crate) const fn restart(&mut self) {
        self.before = self.last;
    }

    /// Entries appended in the measured window and not flushed.
    pub(crate) fn unflushed(&self) -> u64 {
        self.last - self.flushed.max(self.before)
    }
}
