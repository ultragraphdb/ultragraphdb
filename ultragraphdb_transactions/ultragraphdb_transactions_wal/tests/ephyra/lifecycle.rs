// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Ephyra stateful lifecycle property over multi-class pools, multi-span
//! `Extent` and `Page` entries, concurrent reads, deferred event draining,
//! `u64::MAX - 2` resets, truncates, trims, records, and crash recovery.

use crate::rig::{discard, opened_logs, read_plain, release_ext, Shape, WalRig, BLOCK};
use ephyra::prelude::*;
use ephyra::{gens, signature, Config};
use longshore_common::io::extents::Extent;
use longshore_common::io::Io;
use longshore_file::check::must;
use longshore_file::Span;
use longshore_wal::{Event, Format, Log, LogClass, Plain, Policy};
use std::collections::BTreeMap;

#[derive(Clone, Debug, ephyra::Arbitrary)]
enum Step {
    Add {
        class_idx: bool,
        #[ephyra(gen = gens::int(1u64..=500))]
        id_delta: u64,
    },
    AppendExtent {
        #[ephyra(gen = gens::int(0usize..=3))]
        slot_pick: usize,
        #[ephyra(gen = gens::int(64u32..=8192))]
        size: u32,
        #[ephyra(gen = gens::int(1usize..=3))]
        span_count: usize,
        tag: u8,
    },
    AppendPage {
        #[ephyra(gen = gens::int(0usize..=3))]
        slot_pick: usize,
        #[ephyra(gen = gens::int(64u32..=4096))]
        size: u32,
        tag: u8,
    },
    Turns {
        #[ephyra(gen = gens::int(1usize..=5))]
        turns: usize,
        drain: bool,
    },
    Settle,
    Read {
        #[ephyra(gen = gens::int(0usize..=3))]
        slot_pick: usize,
        #[ephyra(gen = gens::int(0u64..=8))]
        off: u64,
        leave_in_flight: bool,
    },
    Truncate {
        #[ephyra(gen = gens::int(0usize..=3))]
        slot_pick: usize,
        #[ephyra(gen = gens::int(0u64..=6))]
        keep: u64,
    },
    Trim {
        #[ephyra(gen = gens::int(0usize..=3))]
        slot_pick: usize,
        #[ephyra(gen = gens::int(1u64..=6))]
        drop_n: u64,
    },
    Reset {
        #[ephyra(gen = gens::int(0usize..=3))]
        slot_pick: usize,
        #[ephyra(gen = gens::pick_from(vec![0u64, 1, 5, 20, u64::MAX - 5, u64::MAX - 2]))]
        after_target: u64,
    },
    Remove {
        #[ephyra(gen = gens::int(0usize..=3))]
        slot_pick: usize,
    },
    SetRecord {
        #[ephyra(gen = gens::int(0usize..=3))]
        slot_pick: usize,
        #[ephyra(gen = gens::int(0usize..=96))]
        len: usize,
        fill: u8,
    },
    CloseReopen {
        alone: bool,
    },
    CrashReopen {
        power_loss: bool,
        alone: bool,
    },
}

#[derive(Clone, Debug)]
struct TrackedLog {
    handle: Log,
    identity: u64,
    entries: BTreeMap<u64, (u32, Vec<u8>)>,
    durable_record: Option<Vec<u8>>,
    possible_records: Vec<Vec<u8>>,
    fresh_no_record: bool,
}

struct State {
    rig: WalRig,
    logs: [Option<TrackedLog>; 4],
    next_id: u64,
    read_exts: Vec<(Log, u64, Extent)>,
}

impl State {
    fn check_events(&mut self, events: &[Event]) -> Result<(), String> {
        for &e in events {
            match e {
                Event::Landed { log, op: 0 } => {
                    signature("lifecycle_landed_op_zero");
                    return Err(format!("Event::Landed emitted op == 0 for {log:?}"));
                }
                Event::Flushed { log, op: 0 } => {
                    signature("lifecycle_flushed_op_zero");
                    return Err(format!("Event::Flushed emitted op == 0 for {log:?}"));
                }
                Event::Added { log } => self.check_added(log)?,
                Event::RecordSet { log } => {
                    if let Some(t) = self.logs[log.slot() as usize].as_mut() {
                        if t.handle == log {
                            if let Some(last) = t.possible_records.last().cloned() {
                                t.durable_record = Some(last);
                            }
                            t.possible_records.clear();
                        }
                    }
                }
                Event::Removed { log } => {
                    if self.logs[log.slot() as usize]
                        .as_ref()
                        .is_some_and(|t| t.handle == log)
                    {
                        self.logs[log.slot() as usize] = None;
                    }
                }
                Event::Read { log, op, result } => self.check_read(log, op, result)?,
                Event::Poisoned(err) => {
                    signature("lifecycle_unexpected_poison");
                    return Err(format!("unexpected poison on clean disk: {err:?}"));
                }
                Event::Failed(err) => {
                    signature("lifecycle_unexpected_failed");
                    return Err(format!("unexpected failed on clean disk: {err:?}"));
                }
                Event::Ready
                | Event::Closed
                | Event::Landed { .. }
                | Event::Flushed { .. }
                | Event::Truncated { .. }
                | Event::Trimmed { .. }
                | Event::Reset { .. }
                | Event::Dropped { .. }
                | Event::Repaired { .. }
                | Event::Opened { .. }
                | Event::Unreadable { .. } => {}
            }
        }
        Ok(())
    }

    fn check_added(&self, log: Log) -> Result<(), String> {
        if let Some(t) = self.logs[log.slot() as usize].as_ref() {
            if t.handle == log && t.fresh_no_record {
                let rec = self.rig.logs.record(log);
                if rec != Ok(&[][..]) {
                    signature("freshly_added_log_inherited_record");
                    return Err(format!("freshly added {log:?} has record {rec:?}"));
                }
            }
        }
        Ok(())
    }

    fn check_read(
        &mut self,
        log: Log,
        op: u64,
        result: Result<u32, longshore_wal::WalError>,
    ) -> Result<(), String> {
        let Some(pos) = self
            .read_exts
            .iter()
            .position(|&(l, o, _)| l == log && o == op)
        else {
            return Ok(());
        };
        let (_, _, ext) = self.read_exts.remove(pos);
        let outcome = match result {
            Ok(sz) => {
                let buf = &self.rig.io.buf(ext.buf())[..sz as usize];
                let hdr = &buf[..Plain::HEADER];
                let h_op = Plain::op(hdr);
                let h_log = Plain::log(hdr);
                if h_op != op {
                    signature("concurrent_read_wrong_op");
                    Err(format!("read({op}) returned op={h_op}"))
                } else if let Some(t) = self.logs[log.slot() as usize]
                    .as_ref()
                    .filter(|t| t.handle == log)
                {
                    if h_log != t.identity {
                        signature("concurrent_read_wrong_identity");
                        Err(format!("read({op}) returned log={h_log} != {}", t.identity))
                    } else if let Some((exp_sz, exp_body)) = t.entries.get(&op) {
                        if sz != *exp_sz || &buf[Plain::HEADER..sz as usize] != exp_body.as_slice()
                        {
                            signature("concurrent_read_body_mismatch");
                            Err(format!("read({op}) body mismatch"))
                        } else {
                            Ok(())
                        }
                    } else {
                        Ok(())
                    }
                } else {
                    Ok(())
                }
            }
            Err(_) => Ok(()),
        };
        release_ext(&mut self.rig.x, ext);
        outcome
    }

    fn append_extent(
        &mut self,
        slot_pick: usize,
        size: u32,
        span_count: usize,
        tag: u8,
    ) -> Result<(), String> {
        let Some(handle) = self.logs[slot_pick].as_ref().map(|t| t.handle) else {
            return Ok(());
        };
        let max_sz = if slot_pick < 2 { 2 * BLOCK } else { 3 * BLOCK };
        let sz = size.clamp(u32::try_from(Plain::HEADER).unwrap_or(64), max_sz);
        let total_blocks = sz.div_ceil(BLOCK);
        let n_spans = u32::try_from(span_count)
            .unwrap_or(1)
            .min(total_blocks)
            .max(1);
        let mut full = vec![0u8; (total_blocks * BLOCK) as usize];
        for (i, b) in full[Plain::HEADER..sz as usize].iter_mut().enumerate() {
            *b = tag.wrapping_add((i as u8).wrapping_mul(17));
        }
        full[40..44].copy_from_slice(&sz.to_le_bytes());
        let (exts, spans, built) = self.stage_spans(&full, total_blocks, n_spans);
        let res = if built {
            self.submit_spans(slot_pick, handle, sz, &full, &spans)
        } else {
            Ok(())
        };
        for ext in exts {
            release_ext(&mut self.rig.x, ext);
        }
        res
    }

    fn stage_spans(
        &mut self,
        full: &[u8],
        total_blocks: u32,
        n_spans: u32,
    ) -> (Vec<Extent>, Vec<Span>, bool) {
        let mut exts = Vec::new();
        let mut spans = Vec::new();
        let mut rem = total_blocks;
        let mut src = 0usize;
        for si in 0..n_spans {
            let take = if si + 1 == n_spans { rem } else { 1 };
            rem -= take;
            let Some(ext) = self.rig.x.take() else {
                return (exts, spans, false);
            };
            let byte_len = (take * BLOCK) as usize;
            let at = ((si % 2) * BLOCK) as usize;
            self.rig.io.buf(ext.buf())[at..at + byte_len]
                .copy_from_slice(&full[src..src + byte_len]);
            src += byte_len;
            spans.push(Span::Extent {
                extent: ext,
                at: u32::try_from(at).unwrap_or(0),
                len: u32::try_from(byte_len).unwrap_or(0),
            });
            exts.push(ext);
        }
        (exts, spans, true)
    }

    fn submit_spans(
        &mut self,
        slot_pick: usize,
        handle: Log,
        sz: u32,
        full: &[u8],
        spans: &[Span],
    ) -> Result<(), String> {
        let Span::Extent { extent, at, .. } = spans[0] else {
            return Ok(());
        };
        let at_u = at as usize;
        let before = self.rig.io.buf(extent.buf())[at_u..at_u + Plain::HEADER].to_vec();
        match self
            .rig
            .logs
            .append(&mut self.rig.io, &mut self.rig.x, handle, spans)
        {
            Ok(op) => {
                if let Some(t) = self.logs[slot_pick].as_mut() {
                    discard(
                        t.entries
                            .insert(op, (sz, full[Plain::HEADER..sz as usize].to_vec())),
                    );
                }
                Ok(())
            }
            Err(refused) => {
                let after = &self.rig.io.buf(extent.buf())[at_u..at_u + Plain::HEADER];
                if after != before.as_slice() {
                    signature("multispan_refused_mutated_header");
                    Err(format!("refused append ({refused:?}) mutated header"))
                } else {
                    Ok(())
                }
            }
        }
    }

    fn append_page(&mut self, slot_pick: usize, size: u32, tag: u8) -> Result<(), String> {
        let Some(handle) = self.logs[slot_pick].as_ref().map(|t| t.handle) else {
            return Ok(());
        };
        let sz = size.clamp(u32::try_from(Plain::HEADER).unwrap_or(64), BLOCK);
        let page = self.rig.limits.page(0);
        let buf = &mut self.rig.io.buf(page)[..BLOCK as usize];
        buf.fill(0);
        for (i, b) in buf[Plain::HEADER..sz as usize].iter_mut().enumerate() {
            *b = tag.wrapping_add((i as u8).wrapping_mul(13));
        }
        buf[40..44].copy_from_slice(&sz.to_le_bytes());
        let body = buf[Plain::HEADER..sz as usize].to_vec();
        let span = [Span::Page {
            page,
            off: 0,
            len: BLOCK,
        }];
        if let Ok(op) = self
            .rig
            .logs
            .append(&mut self.rig.io, &mut self.rig.x, handle, &span)
        {
            if let Some(t) = self.logs[slot_pick].as_mut() {
                discard(t.entries.insert(op, (sz, body)));
            }
            let ev = self.rig.settle();
            self.check_events(&ev)?;
        }
        Ok(())
    }

    fn reopen(&mut self, clean: bool, power_loss: bool, alone: bool) -> Result<(), String> {
        if clean {
            let ev = self.rig.settle();
            self.check_events(&ev)?;
            must(
                self.rig.logs.close(&mut self.rig.io, &mut self.rig.x),
                "close",
            );
            let cev = self.rig.settle();
            self.check_events(&cev)?;
            assert!(cev.contains(&Event::Closed));
            assert!(self.read_exts.is_empty());
        } else {
            let ev = self.rig.drain_events();
            self.check_events(&ev)?;
            for (_, _, ext) in self.read_exts.drain(..) {
                release_ext(&mut self.rig.x, ext);
            }
            if power_loss {
                self.rig.power_loss();
            } else {
                self.rig.process_exit();
            }
        }
        let policy = if alone { Policy::Alone } else { Policy::Report };
        let oev = self.rig.open("/pool", policy);
        if !oev.contains(&Event::Ready) {
            return Err(format!("reopen failed: {oev:?}"));
        }
        self.rebuild_after_open(&oev, clean)
    }

    fn rebuild_after_open(&mut self, oev: &[Event], clean: bool) -> Result<(), String> {
        let mut next: [Option<TrackedLog>; 4] = [None, None, None, None];
        for (log, rep) in opened_logs(oev) {
            if clean && rep.held() {
                signature("clean_close_reopened_held");
                return Err(format!("clean close reopened held: {rep:?}"));
            }
            if rep.held() {
                must(
                    self.rig
                        .logs
                        .truncate(&mut self.rig.io, &mut self.rig.x, log, rep.prefix()),
                    "truncate held",
                );
                discard(self.rig.settle());
            }
            let s = log.slot() as usize;
            let old = self.logs[s].take();
            let mut id = old.as_ref().map_or(0, |t| t.identity);
            let mut entries = BTreeMap::new();
            for op in rep.first()..=rep.prefix() {
                let (sz, h_op, h_log, _, body) = must(read_plain(&mut self.rig, log, op), "read");
                if h_op != op || (id != 0 && h_log != id) {
                    signature("reopen_read_mismatch");
                    return Err(format!("reopen read({op}) got op={h_op} log={h_log}"));
                }
                if id == 0 {
                    id = h_log;
                }
                discard(entries.insert(op, (sz, body)));
            }
            let rec = must(self.rig.logs.record(log), "record").to_vec();
            next[s] = Some(TrackedLog {
                handle: log,
                identity: id,
                entries,
                durable_record: Some(rec),
                possible_records: Vec::new(),
                fresh_no_record: false,
            });
        }
        self.logs = next;
        Ok(())
    }

    fn apply(&mut self, step: &Step) -> Result<(), String> {
        match *step {
            Step::Add {
                class_idx,
                id_delta,
            } => self.apply_add(class_idx, id_delta),
            Step::AppendExtent {
                slot_pick,
                size,
                span_count,
                tag,
            } => self.append_extent(slot_pick, size, span_count, tag)?,
            Step::AppendPage {
                slot_pick,
                size,
                tag,
            } => self.append_page(slot_pick, size, tag)?,
            Step::Turns { turns, drain } => self.apply_turns(turns, drain)?,
            Step::Settle => {
                let ev = self.rig.settle();
                self.check_events(&ev)?;
            }
            Step::Read {
                slot_pick,
                off,
                leave_in_flight,
            } => self.apply_read(slot_pick, off, leave_in_flight)?,
            Step::Truncate { slot_pick, keep } => self.apply_truncate(slot_pick, keep),
            Step::Trim { slot_pick, drop_n } => self.apply_trim(slot_pick, drop_n),
            Step::Reset {
                slot_pick,
                after_target,
            } => self.apply_reset(slot_pick, after_target),
            Step::Remove { slot_pick } => self.apply_remove(slot_pick),
            Step::SetRecord {
                slot_pick,
                len,
                fill,
            } => self.apply_set_record(slot_pick, len, fill),
            Step::CloseReopen { alone } => self.reopen(true, false, alone)?,
            Step::CrashReopen { power_loss, alone } => self.reopen(false, power_loss, alone)?,
        }
        Ok(())
    }

    fn apply_add(&mut self, class_idx: bool, id_delta: u64) {
        self.next_id += id_delta;
        if let Ok(handle) = self.rig.logs.add(
            &mut self.rig.io,
            &mut self.rig.x,
            u32::from(class_idx),
            self.next_id,
        ) {
            self.logs[handle.slot() as usize] = Some(TrackedLog {
                handle,
                identity: self.next_id,
                entries: BTreeMap::new(),
                durable_record: Some(Vec::new()),
                possible_records: Vec::new(),
                fresh_no_record: true,
            });
        }
    }

    fn apply_turns(&mut self, turns: usize, drain: bool) -> Result<(), String> {
        if drain {
            for _ in 0..turns {
                discard(self.rig.step_once(true));
            }
            let ev = self.rig.drain_events();
            self.check_events(&ev)?;
        } else {
            self.rig.step_no_drain(turns);
        }
        Ok(())
    }

    fn apply_remove(&mut self, slot_pick: usize) {
        if let Some(t) = self.logs[slot_pick].as_ref() {
            discard(
                self.rig
                    .logs
                    .remove(&mut self.rig.io, &mut self.rig.x, t.handle),
            );
        }
    }

    fn apply_set_record(&mut self, slot_pick: usize, len: usize, fill: u8) {
        if let Some(t) = self.logs[slot_pick].as_mut() {
            let data = vec![fill; len];
            if self
                .rig
                .logs
                .set_record(&mut self.rig.io, &mut self.rig.x, t.handle, &data)
                .is_ok()
            {
                t.fresh_no_record = false;
                t.possible_records.push(data);
            }
        }
    }

    fn apply_read(&mut self, slot_pick: usize, off: u64, leave: bool) -> Result<(), String> {
        let Some(handle) = self.logs[slot_pick].as_ref().map(|t| t.handle) else {
            return Ok(());
        };
        let (Ok(begin), Ok(last)) = (self.rig.logs.beginning(handle), self.rig.logs.last(handle))
        else {
            return Ok(());
        };
        if last < begin {
            return Ok(());
        }
        let op = begin.saturating_add(off).min(last);
        let Some(ext) = self.rig.x.take() else {
            return Ok(());
        };
        let cap = self.rig.limits.aligned_buffer_size();
        if self
            .rig
            .logs
            .read(&mut self.rig.io, &mut self.rig.x, handle, op, (ext, 0, cap))
            .is_ok()
        {
            self.read_exts.push((handle, op, ext));
            if !leave {
                let ev = self.rig.settle();
                self.check_events(&ev)?;
            }
        } else {
            release_ext(&mut self.rig.x, ext);
        }
        Ok(())
    }

    fn apply_truncate(&mut self, slot_pick: usize, keep: u64) {
        let Some(t) = self.logs[slot_pick].as_mut() else {
            return;
        };
        let (Ok(begin), Ok(last)) = (
            self.rig.logs.beginning(t.handle),
            self.rig.logs.last(t.handle),
        ) else {
            return;
        };
        let after = if keep == 0 {
            begin - 1
        } else {
            begin.saturating_add(keep - 1).min(last)
        };
        if self
            .rig
            .logs
            .truncate(&mut self.rig.io, &mut self.rig.x, t.handle, after)
            .is_ok()
        {
            t.entries.retain(|&k, _| k <= after);
        }
    }

    fn apply_trim(&mut self, slot_pick: usize, drop_n: u64) {
        let Some(t) = self.logs[slot_pick].as_mut() else {
            return;
        };
        let (Ok(begin), Ok(flushed)) = (
            self.rig.logs.beginning(t.handle),
            self.rig.logs.flushed(t.handle),
        ) else {
            return;
        };
        if flushed < begin {
            return;
        }
        let through = begin.saturating_add(drop_n - 1).min(flushed);
        if self
            .rig
            .logs
            .trim(&mut self.rig.io, &mut self.rig.x, t.handle, through)
            .is_ok()
        {
            t.entries.retain(|&k, _| k > through);
        }
    }

    fn apply_reset(&mut self, slot_pick: usize, after_target: u64) {
        let Some(t) = self.logs[slot_pick].as_mut() else {
            return;
        };
        let Ok(last) = self.rig.logs.last(t.handle) else {
            return;
        };
        let after = after_target.max(last).min(u64::MAX - 2);
        if self
            .rig
            .logs
            .reset(
                &mut self.rig.io,
                &mut self.rig.x,
                t.handle,
                after,
                0x1234_5678,
            )
            .is_ok()
        {
            t.entries.clear();
        }
    }
}

#[test]
fn stateful_multiclass_lifecycle_keeps_contract() {
    let gen = (
        gens::int(1u64..=10_000),
        gens::bool_with(0.3),
        gens::vec(ephyra::any::<Step>()).len(1..=35),
    );
    let report = check(
        &Config::default()
            .name("wal_stateful_lifecycle")
            .seed(59)
            .tests(120)
            .no_regressions(),
        gen,
        |(seed, durable_writes, steps): (u64, bool, Vec<Step>)| -> Result<(), String> {
            let c0 = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK))
                .with_chunks(3)
                .with_entries(12);
            let c1 = LogClass::new(2, 3 * BLOCK, 6 * u64::from(BLOCK))
                .with_chunks(2)
                .with_entries(8);
            let mut rig = WalRig::with_shape(&Shape {
                seed,
                classes: &[c0, c1],
                chunk_blocks: 6,
                chunks: 10,
                sector: 512,
                writes: 6,
                reads: 3,
                durable_writes,
            });
            assert!(rig.create("/pool").contains(&Event::Ready));
            let mut st = State {
                rig,
                logs: [None, None, None, None],
                next_id: 1000,
                read_exts: Vec::new(),
            };
            for step in &steps {
                st.apply(step)?;
            }
            let ev = st.rig.settle();
            st.check_events(&ev)?;
            for (_, _, ext) in st.read_exts.drain(..) {
                release_ext(&mut st.rig.x, ext);
            }
            Ok(())
        },
    );
    report.assert_passed();
}
