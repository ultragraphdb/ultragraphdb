// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The model a log's life is held to in `lifecycle`: the set, its logs as
//! the model has them (identity, entries, the record durable and those
//! that may become so), and the reads in flight; the events checked
//! against it, and a reopening that rebuilds it from what was found.

use super::entries::opened_logs;
use super::rig::{release, Rig};
use longshore_common::io::extents::Extent;
use longshore_common::io::Io;
use longshore_file::check::must;
use longshore_wal::{Event, Format, Log, Plain, Policy, WalError};
use std::collections::BTreeMap;

/// A log as the model has it.
#[derive(Clone, Debug)]
pub struct Tracked {
    pub handle: Log,
    pub identity: u64,
    /// Its entries: size and body, by op.
    pub entries: BTreeMap<u64, (u32, Vec<u8>)>,
    pub durable_record: Option<Vec<u8>>,
    pub possible_records: Vec<Vec<u8>>,
    /// Added, and no record set since.
    pub fresh: bool,
    /// What its events must reach: the last op appended (or the end a
    /// change left), and the last `Landed` and `Flushed` told (C12).
    pub told: Told,
}

/// A log's ops as its events must tell them.
#[derive(Clone, Copy, Debug, Default)]
pub struct Told {
    pub appended: u64,
    pub landed: u64,
    pub flushed: u64,
    /// The `after` of a reset asked for and not yet reported, and the
    /// last op appended when it was asked for.
    pub reset: Option<(u64, u64)>,
}

impl Told {
    /// All of it at `op`: nothing owed, nothing to tell below it.
    pub fn at(op: u64) -> Told {
        Told {
            appended: op,
            landed: op,
            flushed: op,
            reset: None,
        }
    }

    /// The log ends after `after`: an op above it is appended and told
    /// again.
    pub fn cut(&mut self, after: u64) {
        self.appended = self.appended.min(after);
        self.landed = self.landed.min(after);
        self.flushed = self.flushed.min(after);
    }
}

/// The set and its model.
pub struct State {
    pub rig: Rig,
    pub logs: [Option<Tracked>; 4],
    pub next_id: u64,
    /// Reads in flight: the log, the op, and the extent read into.
    pub reads: Vec<(Log, u64, Extent)>,
}

impl State {
    /// The handle of the log in `slot`, if the model has one there.
    pub fn handle(&self, slot: usize) -> Option<Log> {
        self.logs[slot].as_ref().map(|t| t.handle)
    }

    /// The log `log` in the model, if it is the one in its slot.
    fn tracked(&mut self, log: Log) -> Option<&mut Tracked> {
        self.logs[log.slot() as usize]
            .as_mut()
            .filter(|t| t.handle == log)
    }

    /// Hold `events` to the model, and bring the model up to them.
    pub fn check_events(&mut self, events: &[Event]) {
        for &e in events {
            match e {
                Event::Landed { log, op } | Event::Flushed { log, op } => {
                    assert_ne!(op, 0, "{e:?} of op 0");
                    self.check_told(e, log, op);
                }
                Event::Added { log } => self.check_added(log),
                Event::RecordSet { log } => {
                    if let Some(t) = self.tracked(log) {
                        if let Some(last) = t.possible_records.last().cloned() {
                            t.durable_record = Some(last);
                        }
                        t.possible_records.clear();
                    }
                }
                Event::Removed { log } => {
                    if self.tracked(log).is_some() {
                        self.logs[log.slot() as usize] = None;
                    }
                }
                Event::Read { log, op, result } => self.check_read(log, op, result),
                Event::Poisoned(_) | Event::Failed(_) => {
                    longshore_file::check::fail(format_args!("{e:?} on a clean disk"))
                }
                Event::Reset { log } => self.check_reset(log),
                Event::Ready
                | Event::Closed
                | Event::Truncated { .. }
                | Event::Trimmed { .. }
                | Event::Dropped { .. }
                | Event::Repaired { .. }
                | Event::Opened { .. }
                | Event::Unreadable { .. } => {}
            }
        }
    }

    /// A `Landed` or `Flushed` goes forward, never past what was appended,
    /// and never twice for an op (C12).
    fn check_told(&mut self, e: Event, log: Log, op: u64) {
        let Some(t) = self.tracked(log) else {
            return;
        };
        let landed = matches!(e, Event::Landed { .. });
        let told = if landed {
            &mut t.told.landed
        } else {
            &mut t.told.flushed
        };
        assert!(op > *told, "{e:?} after {} was told", *told);
        assert!(op <= t.told.appended, "{e:?} past op {}", t.told.appended);
        *told = op;
    }

    /// A reset waited for the log's writes through its `after`, and told
    /// each landed before it (C10); one it emptied before a sync is never
    /// flushed, and an op through `after` it never held is never told, so
    /// nothing is owed through `after`. An op appended after the reset was
    /// asked for is the log's next, and owed both.
    fn check_reset(&mut self, log: Log) {
        let Some(t) = self.tracked(log) else {
            return;
        };
        let Some((after, then)) = t.told.reset.take() else {
            return;
        };
        let old = after.min(then);
        assert!(
            t.told.landed >= old,
            "{log:?}: told landed of {old} before Reset"
        );
        let told = &mut t.told;
        told.appended = told.appended.max(after);
        told.landed = told.landed.max(after);
        told.flushed = told.flushed.max(after);
    }

    /// With nothing in flight, every op appended has been told landed and
    /// flushed: none was lost to a change (C12, W7).
    pub fn check_all_told(&self) {
        for t in self.logs.iter().flatten() {
            let Told {
                appended,
                landed,
                flushed,
                ..
            } = t.told;
            assert_eq!(
                (landed, flushed),
                (appended, appended),
                "{:?}: told landed and flushed, against the last op appended",
                t.handle
            );
        }
    }

    /// A log just added has an empty record, whatever its slot held.
    fn check_added(&mut self, log: Log) {
        if self.tracked(log).is_some_and(|t| t.fresh) {
            let record = self.rig.logs.record(log);
            assert_eq!(record, Ok(&[][..]), "freshly added {log:?}");
        }
    }

    /// A read that completed brought in `op` of the log, as appended.
    fn check_read(&mut self, log: Log, op: u64, result: Result<u32, WalError>) {
        let Some(at) = self.reads.iter().position(|&(l, o, _)| l == log && o == op) else {
            return;
        };
        let (_, _, ext) = self.reads.remove(at);
        if let Ok(size) = result {
            let buf = self.rig.io.buf(ext.buf())[..size as usize].to_vec();
            let hdr = &buf[..Plain::HEADER];
            assert_eq!(Plain::op(hdr), op, "read({op})");
            if let Some(t) = self.tracked(log) {
                assert_eq!(Plain::log(hdr), t.identity, "read({op})");
                if let Some((want_size, want_body)) = t.entries.get(&op) {
                    assert_eq!(size, *want_size, "read({op})");
                    assert_eq!(&buf[Plain::HEADER..], want_body.as_slice(), "read({op})");
                }
            }
        }
        release(&mut self.rig.x, ext);
    }

    /// Close the set and open it again if `clean`; else let the process
    /// die, or the power go if `power_loss`, and open it. The model is
    /// rebuilt from what the opening reports.
    pub fn reopen(&mut self, clean: bool, power_loss: bool, alone: bool) {
        if clean {
            let events = self.rig.settle();
            self.check_events(&events);
            self.check_all_told();
            must(
                self.rig.logs.close(&mut self.rig.io, &mut self.rig.x),
                "close",
            );
            let closed = self.rig.settle();
            self.check_events(&closed);
            assert!(closed.contains(&Event::Closed));
            assert!(self.reads.is_empty(), "reads left in flight at a close");
        } else {
            let events = self.rig.drain_events();
            self.check_events(&events);
            for (_, _, ext) in self.reads.drain(..) {
                release(&mut self.rig.x, ext);
            }
            if power_loss {
                self.rig.power_loss();
            } else {
                self.rig.process_exit();
            }
        }
        let policy = if alone { Policy::Alone } else { Policy::Report };
        let opened = self.rig.open("/pool", policy);
        assert!(opened.contains(&Event::Ready), "reopen: {opened:?}");
        self.rebuild(&opened, clean);
    }

    /// The model as the opening found the logs: a clean close leaves no
    /// log held; every op reported reads back as an op of the log's.
    fn rebuild(&mut self, opened: &[Event], clean: bool) {
        let mut next: [Option<Tracked>; 4] = [None, None, None, None];
        for (log, rep) in opened_logs(opened) {
            assert!(
                !(clean && rep.held()),
                "a clean close reopened held: {rep:?}"
            );
            if rep.held() {
                must(
                    self.rig
                        .logs
                        .truncate(&mut self.rig.io, &mut self.rig.x, log, rep.prefix()),
                    "truncate a held log",
                );
                let _: Vec<Event> = self.rig.settle();
            }
            let s = log.slot() as usize;
            let old = self.logs[s].take();
            let mut id = old.as_ref().map_or(0, |t| t.identity);
            let mut entries = BTreeMap::new();
            for op in rep.first()..=rep.prefix() {
                let back = must(self.rig.read(log, op), "a read after opening");
                assert_eq!(back.op, op, "reopened read({op})");
                assert!(
                    id == 0 || back.log == id,
                    "reopened read({op}): {}",
                    back.log
                );
                if id == 0 {
                    id = back.log;
                }
                let _: Option<(u32, Vec<u8>)> = entries.insert(op, (back.size, back.body));
            }
            let record = must(self.rig.logs.record(log), "the record").to_vec();
            let end = entries
                .keys()
                .next_back()
                .copied()
                .unwrap_or(rep.first().saturating_sub(1));
            if let Some(old) = old.filter(|_| clean) {
                held_to(&old, &entries, &record);
            }
            next[s] = Some(Tracked {
                handle: log,
                identity: id,
                entries,
                durable_record: Some(record),
                possible_records: Vec::new(),
                fresh: false,
                told: Told::at(end),
            });
        }
        self.logs = next;
    }
}

/// After a clean close a log opens with the entries the model has, each
/// as appended, and with the last record set.
fn held_to(old: &Tracked, entries: &BTreeMap<u64, (u32, Vec<u8>)>, record: &[u8]) {
    let ops: Vec<u64> = entries.keys().copied().collect();
    let want: Vec<u64> = old.entries.keys().copied().collect();
    assert_eq!(ops, want, "the ops a clean close kept");
    for (op, (size, body)) in &old.entries {
        let (got_size, got_body) = &entries[op];
        assert_eq!(got_size, size, "op {op} after a clean close");
        assert_eq!(got_body, body, "op {op} after a clean close");
    }
    let last = old
        .possible_records
        .last()
        .or(old.durable_record.as_ref())
        .map(Vec::as_slice);
    assert_eq!(Some(record), last, "the record after a clean close");
}
