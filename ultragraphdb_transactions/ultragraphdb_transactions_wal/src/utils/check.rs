// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The contract suite of `Logs`, shipped in the library so that every
//! backend runs the same checks: the simulator and the portable backend
//! from this crate's tests, the ring from `longshore-bench`'s `wal_uring`
//! on a real kernel.
//!
//! [`run_all`] checks what needs no fault: a pool created, logs added,
//! entries appended in one span and in two, flushed, read back, truncated,
//! trimmed and reset, a record set, a log removed, the pool closed and
//! opened again with everything in place, the refusals, and two sets on
//! one backend. Crashes and faults of the disk need the simulator: the
//! unit tests and the model test check them.
//!
//! A check that fails returns a [`CheckError`] naming what it expected and
//! the line that found it. Nothing in [`Logs`](crate::Logs) or the rest of
//! the crate calls into it.

use crate::errors::check_error::CheckError;
use crate::errors::refused_error::RefusedError;
use crate::types::event::Event;
use crate::types::log::Log;
use crate::types::log_class::LogClass;
use crate::types::policy::Policy;
use crate::types::rig::Rig;
use crate::types::wal_sizes::WalSizes;
use core::fmt;
use core::panic::Location;

use longshore_common::io::alloc_guard::allow_alloc;
use longshore_common::io::{Io, Limits};

/// Bytes of a block in the checks.
pub const BLOCK: u32 = 4096;

/// Bytes of a block-aligned buffer in the checks.
pub const EXTENT: u32 = 16 * BLOCK;

/// The backend's limits before a set's plan.
pub fn limits() -> Limits {
    Limits::BASE
        .with_buffers(1)
        .with_buffer_size(EXTENT)
        .with_small_buffer_size(1024)
        .with_aligned_buffers(8)
        .with_aligned_buffer_size(EXTENT)
        .with_block_size(BLOCK)
}

/// Two logs of entries up to two blocks, four chunks each, in a pool of
/// eight chunks of eight blocks; tokens from `base`.
pub fn sizes(base: u64) -> WalSizes {
    let class = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK)).with_chunks(4);
    WalSizes::new(8 * u64::from(BLOCK), 8)
        .with_class(class)
        .with_token_base(base)
}

/// Expect `events` to hold `event`.
#[track_caller]
fn expect(events: &[Event], event: &Event) -> Result<(), CheckError> {
    if !events.contains(event) {
        return Err(failed(format_args!("{event:?} is not among {events:?}")));
    }
    Ok(())
}

/// The log opening reported in `slot`.
#[track_caller]
fn opened(events: &[Event], slot: u32) -> Result<Log, CheckError> {
    let found = events.iter().find_map(|e| match *e {
        Event::Opened { log, report } if log.slot() == slot && !report.held() => Some(log),
        Event::Opened { .. }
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
        | Event::Read { .. }
        | Event::Dropped { .. }
        | Event::Repaired { .. }
        | Event::Unreadable { .. } => None,
    });
    some(found, "a log opened whole in its slot")
}

/// A pool at `path`, made by set `n`, with a log of identity `identity`.
fn pool<IO: Io>(rig: &mut Rig<IO>, n: usize, path: &str, identity: u64) -> Result<Log, CheckError> {
    must(rig.call(n, |s, io, x| s.create(io, x, path)), "create")?;
    expect(&rig.events(n)?, &Event::Ready)?;
    let log = must(rig.call(n, |s, io, x| s.add(io, x, 0, identity)), "add")?;
    expect(&rig.events(n)?, &Event::Added { log })?;
    Ok(log)
}

/// Entries appended, flushed, read back, cut and continued, a record, and
/// everything in place after the pool is closed and opened again.
fn a_log_keeps_what_it_is_given<IO: Io>(rig: &mut Rig<IO>, root: &str) -> Result<(), CheckError> {
    let path = format!("{root}pool-keeps");
    let log = pool(rig, 0, &path, 7)?;
    for (op, size) in (1u64..).zip([100, 5000, BLOCK, 2 * BLOCK, 300]) {
        let fill = u8::try_from(op).unwrap_or(0);
        if rig.append(0, log, size, fill)? != Ok(op) {
            return Err(failed(format_args!("op {op} was not appended")));
        }
        // Six blocks are the window: the first three entries are flushed
        // before the others are appended.
        if op == 3 {
            expect(&rig.events(0)?, &Event::Flushed { log, op: 3 })?;
        }
    }
    expect(&rig.events(0)?, &Event::Flushed { log, op: 5 })?;
    for (op, size) in (1u64..).zip([100, 5000, BLOCK, 2 * BLOCK, 300]) {
        if rig.read(0, log, op)? != (size, u8::try_from(op).unwrap_or(0)) {
            return Err(failed(format_args!("op {op} reads back otherwise")));
        }
    }
    must(
        rig.call(0, |s, io, x| s.truncate(io, x, log, 3)),
        "truncate",
    )?;
    expect(&rig.events(0)?, &Event::Truncated { log })?;
    if rig.append(0, log, 700, 40)? != Ok(4) {
        return Err(failed(format_args!(
            "the log does not go on after its truncation"
        )));
    }
    must(
        rig.call(0, |s, io, x| s.set_record(io, x, log, b"view 3")),
        "record",
    )?;
    let events = rig.events(0)?;
    expect(&events, &Event::RecordSet { log })?;
    expect(&events, &Event::Flushed { log, op: 4 })?;
    must(rig.call(0, |s, io, x| s.trim(io, x, log, 2)), "trim")?;
    expect(&rig.events(0)?, &Event::Trimmed { log })?;
    opens_whole(rig, &path, log)
}

/// The log of [`a_log_keeps_what_it_is_given`], its pool closed and opened
/// again: in place, its entries and its record as they were; then reset and
/// removed.
fn opens_whole<IO: Io>(rig: &mut Rig<IO>, path: &str, log: Log) -> Result<(), CheckError> {
    must(rig.call(0, |s, io, x| s.close(io, x)), "close")?;
    expect(&rig.events(0)?, &Event::Closed)?;
    must(
        rig.call(0, |s, io, x| s.open(io, x, path, Policy::Report)),
        "open",
    )?;
    let reopened = rig.events(0)?;
    expect(&reopened, &Event::Ready)?;
    let again = opened(&reopened, log.slot())?;
    let whole = rig.call(0, |s, _, _| {
        (s.beginning(again), s.last(again), s.flushed(again))
    });
    if whole != (Ok(3), Ok(4), Ok(4)) {
        return Err(failed(format_args!("the log opened as {whole:?}")));
    }
    if rig.call(0, |s, _, _| s.record(again).map(<[u8]>::to_vec)) != Ok(b"view 3".to_vec()) {
        return Err(failed(format_args!("the record reads back otherwise")));
    }
    if rig.read(0, again, 4)? != (700, 40) || rig.read(0, again, 3)? != (BLOCK, 3) {
        return Err(failed(format_args!(
            "the entries read back otherwise after opening"
        )));
    }
    must(
        rig.call(0, |s, io, x| s.reset(io, x, again, 90, 5)),
        "reset",
    )?;
    expect(&rig.events(0)?, &Event::Reset { log: again })?;
    if rig.append(0, again, 100, 9)? != Ok(91) {
        return Err(failed(format_args!(
            "the log does not go on after its reset"
        )));
    }
    must(rig.call(0, |s, io, x| s.remove(io, x, again)), "remove")?;
    expect(&rig.events(0)?, &Event::Removed { log: again })?;
    must(rig.call(0, |s, io, x| s.close(io, x)), "close")?;
    expect(&rig.events(0)?, &Event::Closed)?;
    Ok(())
}

/// What a set refuses, at once and with nothing submitted.
fn refusals<IO: Io>(rig: &mut Rig<IO>, root: &str) -> Result<(), CheckError> {
    let path = format!("{root}pool-refuses");
    let log = pool(rig, 0, &path, 7)?;
    let none = Log {
        slot: log.slot(),
        generation: log.generation().wrapping_add(1),
    };
    let checks = [
        (rig.append(0, none, 100, 1)?, RefusedError::stale()),
        (rig.append(0, log, 3 * BLOCK, 1)?, RefusedError::too_large()),
        (
            rig.call(0, |s, io, x| s.truncate(io, x, log, 1))
                .map(|()| 0),
            RefusedError::range(),
        ),
        (
            rig.call(0, |s, io, x| s.trim(io, x, log, 1)).map(|()| 0),
            RefusedError::range(),
        ),
        (
            rig.call(0, |s, io, x| s.add(io, x, 0, 7)).map(|_| 0),
            RefusedError::range(),
        ),
        (
            rig.call(0, |s, io, x| s.add(io, x, 9, 8)).map(|_| 0),
            RefusedError::range(),
        ),
    ];
    for (n, (got, want)) in checks.iter().enumerate() {
        if *got != Err(*want) {
            return Err(failed(format_args!("refusal {n}: {got:?}, not {want:?}")));
        }
    }
    // Three entries of two blocks fill the window of six.
    for op in 1..=3 {
        if rig.append(0, log, 2 * BLOCK, 1)? != Ok(op) {
            return Err(failed(format_args!(
                "op {op} within the window was refused"
            )));
        }
    }
    if rig.append(0, log, 100, 1)? != Err(RefusedError::window()) {
        return Err(failed(format_args!(
            "an append beyond the window was taken"
        )));
    }
    expect(&rig.events(0)?, &Event::Flushed { log, op: 3 })?;
    must(rig.call(0, |s, io, x| s.close(io, x)), "close")?;
    expect(&rig.events(0)?, &Event::Closed)?;
    if rig.append(0, log, 100, 1)? != Err(RefusedError::not_open()) {
        return Err(failed(format_args!("a closed set took an append")));
    }
    Ok(())
}

/// Two sets on one backend and one thread, each with its own tokens and
/// its own pool: each completion reaches its owner.
fn two_sets_share_a_backend<IO: Io>(rig: &mut Rig<IO>, root: &str) -> Result<(), CheckError> {
    let a = pool(rig, 0, &format!("{root}pool-first"), 7)?;
    let b = pool(rig, 1, &format!("{root}pool-second"), 7)?;
    // Three entries of two blocks are a window.
    for op in 1..=3 {
        let fill = u8::try_from(op).unwrap_or(0);
        if rig.append(0, a, 100, fill)? != Ok(op) || rig.append(1, b, 5000, fill)? != Ok(op) {
            return Err(failed(format_args!("op {op} was not appended to both")));
        }
    }
    let events = rig.settle()?;
    for (n, log) in [(0, a), (1, b)] {
        let flushed = (n, Event::Flushed { log, op: 3 });
        if !events.contains(&flushed) {
            return Err(failed(format_args!("set {n} did not flush: {events:?}")));
        }
    }
    if rig.read(0, a, 3)? != (100, 3) || rig.read(1, b, 3)? != (5000, 3) {
        return Err(failed(format_args!("the sets read each other's entries")));
    }
    for n in 0..2 {
        must(rig.call(n, |s, io, x| s.close(io, x)), "close")?;
        expect(&rig.events(n)?, &Event::Closed)?;
    }
    Ok(())
}

/// Every check, on backends `make` builds, with pools under `root`, a
/// directory path that ends in `/`.
///
/// # Errors
///
/// A backend `make` could not build, or the first check the backend fails, naming what it expected and the check's
/// line.
pub fn run_all<IO: Io, E: fmt::Debug>(
    make: &mut impl FnMut(Limits) -> Result<IO, E>,
    root: &str,
) -> Result<(), CheckError> {
    a_log_keeps_what_it_is_given(&mut Rig::new(make, 1)?, root)?;
    refusals(&mut Rig::new(make, 1)?, root)?;
    two_sets_share_a_backend(&mut Rig::new(make, 2)?, root)
}

/// The value, or the check's failure naming `what`, the error and the caller's line.
#[track_caller]
pub(crate) fn must<V, E: fmt::Debug>(value: Result<V, E>, what: &str) -> Result<V, CheckError> {
    let at = Location::caller();
    value.map_err(|e| failure(at, format_args!("{what}: {e:?}")))
}

/// The value, or the check's failure naming `what` and the caller's line.
#[track_caller]
pub(crate) fn some<V>(value: Option<V>, what: &str) -> Result<V, CheckError> {
    let at = Location::caller();
    value.ok_or_else(|| failure(at, format_args!("{what}: none")))
}

/// The check's failure: why, and the caller's line.
#[track_caller]
pub(crate) fn failed(why: fmt::Arguments<'_>) -> CheckError {
    failure(Location::caller(), why)
}

/// The failure `why` at `at`. A check that fails inside a region sealed against allocation still says why: its message
/// is the one allocation allowed there.
fn failure(at: &Location<'_>, why: fmt::Arguments<'_>) -> CheckError {
    allow_alloc(|| CheckError::failed(format!("{why} (at {at})")))
}
