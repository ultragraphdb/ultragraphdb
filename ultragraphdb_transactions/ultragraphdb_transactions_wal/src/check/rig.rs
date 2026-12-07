// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The rig of the contract suite: one or two sets on a backend, driven by
//! the caller's loop.

use super::{limits, sizes, BLOCK};
use crate::{Event, Format, Log, Logs, Plain, PlainBody, Refused, WalConfig};
use longshore_common::io::extents::{Extent, Extents};
use longshore_common::io::{Completions, Io, Limits};
use longshore_file::check::{fail, must, some, Spy};
use longshore_file::Span;

const TURNS: u32 = 200_000;

/// One or two sets on a backend, with the caller's loop around them.
pub struct Rig<IO: Io> {
    io: Spy<IO>,
    sets: Vec<Logs<Plain>>,
    x: Extents,
    out: Completions,
}

impl<IO: Io> Rig<IO> {
    /// `sets` sets (one or two) on a backend `make` builds for their plan.
    pub fn new(make: &mut impl FnMut(Limits) -> IO, sets: u32) -> Rig<IO> {
        let mut limits = limits();
        let mut configs = Vec::new();
        let mut base = 0;
        for _ in 0..sets {
            let (next, config): (Limits, WalConfig) =
                must(WalConfig::plan(limits, sizes(base)), "the plan");
            base = config.token_base() + config.tokens();
            limits = next;
            configs.push(config);
        }
        let io = Spy::new(make(limits), 4096);
        let mut x = Extents::new(limits.aligned(0), limits.aligned_buffers());
        let built = configs
            .into_iter()
            .map(|config| must(Logs::new(config, &limits, &mut x), "the set"))
            .collect();
        Rig {
            io,
            sets: built,
            x,
            out: Completions::new(64),
        }
    }

    /// Call set `n` with the backend and the buffers.
    pub fn call<V>(
        &mut self,
        n: usize,
        f: impl FnOnce(&mut Logs<Plain>, &mut Spy<IO>, &mut Extents) -> V,
    ) -> V {
        f(&mut self.sets[n], &mut self.io, &mut self.x)
    }

    /// Turn until nothing is in flight and nothing is left to report; the
    /// events of each set, in order, with the set's number.
    pub fn settle(&mut self) -> Vec<(usize, Event)> {
        let mut events = Vec::new();
        for _ in 0..TURNS {
            let wait = self.io.outstanding() > 0;
            must(self.io.tick(wait, &mut self.out), "tick");
            while let Some(c) = self.out.pop() {
                let taken = self
                    .sets
                    .iter_mut()
                    .any(|set| set.on_completion(&mut self.io, &mut self.x, c));
                if !taken {
                    fail(format_args!("a completion that is no set's"));
                }
            }
            let before = events.len();
            for (n, set) in self.sets.iter_mut().enumerate() {
                set.poll(&mut self.io, &mut self.x);
                while let Some(event) = set.next_event() {
                    events.push((n, event));
                }
            }
            if self.io.outstanding() == 0 && events.len() == before {
                return events;
            }
        }
        fail(format_args!("the sets did not come to rest"))
    }

    /// Settle, and give the events of set `n` alone.
    pub fn events(&mut self, n: usize) -> Vec<Event> {
        let all = self.settle();
        all.into_iter().filter(|e| e.0 == n).map(|e| e.1).collect()
    }

    /// An extent with an entry of `size` bytes, its body `fill`, unsealed.
    fn entry(&mut self, size: u32, fill: u8) -> Extent {
        let extent = some(self.x.take(), "an extent for an entry");
        let len = (size.div_ceil(BLOCK) * BLOCK) as usize;
        let bytes = &mut self.io.buf(extent.buf())[..len];
        bytes.fill(0);
        bytes[64..size as usize].fill(fill);
        bytes[40..44].copy_from_slice(&size.to_le_bytes());
        extent
    }

    /// Append an entry of `size` bytes filled with `fill` to `log` of set
    /// `n`, in as many spans as it has blocks; what the set answers.
    pub fn append(&mut self, n: usize, log: Log, size: u32, fill: u8) -> Result<u64, Refused> {
        let extent = self.entry(size, fill);
        let blocks = size.div_ceil(BLOCK);
        let spans: Vec<Span> = (0..blocks)
            .map(|b| Span::Extent {
                extent,
                at: b * BLOCK,
                len: BLOCK,
            })
            .collect();
        let taken = self.sets[n].append(&mut self.io, &mut self.x, log, &spans);
        let _: bool = must(self.x.release(extent), "release");
        taken
    }

    /// Read op `op` of `log` of set `n`: its size and the first byte of
    /// its body, verified by the set.
    pub fn read(&mut self, n: usize, log: Log, op: u64) -> (u32, u8) {
        let extent = some(self.x.take(), "an extent to read into");
        let into = (extent, 0, 2 * BLOCK);
        must(
            self.sets[n].read(&mut self.io, &mut self.x, log, op, into),
            "read",
        );
        let events = self.events(n);
        let size = events.iter().find_map(|e| match *e {
            Event::Read {
                op: o,
                result: Ok(size),
                ..
            } if o == op => Some(size),
            Event::Read { .. }
            | Event::Ready
            | Event::Failed(_)
            | Event::Closed
            | Event::Poisoned(_)
            | Event::Added { .. }
            | Event::Removed { .. }
            | Event::Landed { .. }
            | Event::Flushed { .. }
            | Event::Truncated { .. }
            | Event::Trimmed { .. }
            | Event::Reset { .. }
            | Event::RecordSet { .. }
            | Event::Dropped { .. }
            | Event::Repaired { .. }
            | Event::Opened { .. }
            | Event::Unreadable { .. } => None,
        });
        let size = some(size, "the entry read and verified");
        let bytes = self.io.buf(extent.buf());
        // The body is verified by the set; the header by the format here.
        let mut body = PlainBody::default();
        Plain::body_add(&mut body, &bytes[64..size as usize]);
        if !Plain::header_holds(&bytes[..64]) || !Plain::body_holds(&bytes[..64], &body) {
            fail(format_args!(
                "op {op} was reported read and does not verify"
            ));
        }
        let first = bytes[64];
        let _: bool = must(self.x.release(extent), "release");
        (size, first)
    }
}
