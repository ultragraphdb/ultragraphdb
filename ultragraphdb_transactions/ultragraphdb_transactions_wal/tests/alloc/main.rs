// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Nothing is allocated after `Logs::new` (invariant W9, first principle
//! 2): a pool created, logs added, appended to, flushed, read, truncated,
//! trimmed, reset and removed, a record set, the pool closed and opened
//! again, a power loss, a held log found and resolved, and a repair; an
//! opening that fails, refusals, events left where they are, a poisoning
//! and what a poisoned set still takes: all under the allocation guard on
//! the simulator.

#[global_allocator]
static ALLOC: longshore_common::io::alloc_guard::Guard = longshore_common::io::alloc_guard::Guard;

#[cfg(test)]
#[path = "../units/rig.rs"]
#[expect(dead_code, reason = "the units' rig, of which this test uses a part")]
mod rig;

#[cfg(test)]
mod tests {
    use super::rig::{BLOCK, Rig, sizes};
    use longshore_common::io::Io;
    use longshore_common::io::alloc_guard::sealed;
    use longshore_common::sim::DiskFaults;
    use longshore_file::check::{fail, must};
    use ultragraphdb_transactions_wal::{Event, Log, Policy, RefusedError, Usage};

    /// What a drive of the set saw, kept without allocating.
    #[derive(Default)]
    struct Seen {
        events: u32,
        ready: bool,
        closed: bool,
        failed: bool,
        poisoned: bool,
        dropped: u32,
        opened: [Option<Log>; 2],
        held: [bool; 2],
        reads_good: u32,
    }

    /// Turn the set until nothing is in flight, taking every event.
    fn drive(rig: &mut Rig) -> Seen {
        let mut seen = Seen::default();
        for _ in 0..100_000 {
            let wait = rig.io.outstanding() > 0;
            must(rig.io.tick(wait, &mut rig.out), "tick");
            while let Some(c) = rig.out.pop() {
                let _: bool = rig.logs.on_completion(&mut rig.io, &mut rig.x, c);
            }
            rig.logs.poll(&mut rig.io, &mut rig.x);
            let before = seen.events;
            while let Some(event) = rig.logs.next_event() {
                seen.events += 1;
                match event {
                    Event::Ready => seen.ready = true,
                    Event::Closed => seen.closed = true,
                    Event::Failed(_) => seen.failed = true,
                    Event::Poisoned(_) => seen.poisoned = true,
                    Event::Opened { log, report } => {
                        seen.opened[log.slot() as usize] = Some(log);
                        seen.held[log.slot() as usize] = report.held();
                    }
                    Event::Read { result, .. } => seen.reads_good += u32::from(result.is_ok()),
                    Event::Dropped { .. } => seen.dropped += 1,
                    Event::Added { .. }
                    | Event::Removed { .. }
                    | Event::Landed { .. }
                    | Event::Flushed { .. }
                    | Event::Truncated { .. }
                    | Event::Trimmed { .. }
                    | Event::Reset { .. }
                    | Event::RecordSet { .. }
                    | Event::Repaired { .. }
                    | Event::Unreadable { .. } => {}
                }
            }
            if rig.io.outstanding() == 0 && seen.events == before {
                rig.logs.poll(&mut rig.io, &mut rig.x);
                if rig.io.outstanding() == 0 && rig.logs.next_event().is_none() {
                    return seen;
                }
            }
        }
        fail(format_args!("the set did not come to rest"))
    }

    fn append(rig: &mut Rig, log: Log, size: u32, fill: u8) -> u64 {
        let (extent, spans) = rig.entry(size, fill);
        let op = must(
            rig.logs.append(&mut rig.io, &mut rig.x, log, &spans),
            "append",
        );
        let _: bool = must(rig.x.release(extent), "release");
        op
    }

    fn read(rig: &mut Rig, log: Log, op: u64) -> u128 {
        let extent = match rig.x.take() {
            Some(e) => e,
            None => fail(format_args!("no extent left")),
        };
        must(
            rig.logs
                .read(&mut rig.io, &mut rig.x, log, op, (extent, 0, 2 * BLOCK)),
            "read",
        );
        assert_eq!(drive(rig).reads_good, 1);
        let mut sum = [0u8; 8];
        sum.copy_from_slice(&rig.io.buf(extent.buf())[..8]);
        let _: bool = must(rig.x.release(extent), "release");
        u128::from(u64::from_le_bytes(sum))
    }

    /// Every operation of a ready set, on its two logs.
    fn every_operation(rig: &mut Rig, a: Log, b: Log) {
        for fill in 1..=6 {
            let _: u64 = append(rig, a, 100 + u32::from(fill) * 700, fill);
            let _: u64 = append(rig, b, 2 * BLOCK, fill);
            let _: Seen = drive(rig);
        }
        must(
            rig.logs
                .set_record(&mut rig.io, &mut rig.x, a, b"view 9, mode fast"),
            "record",
        );
        let _: u128 = read(rig, a, 3);
        must(rig.logs.truncate(&mut rig.io, &mut rig.x, a, 4), "truncate");
        let _: Seen = drive(rig);
        let _: u64 = append(rig, a, 300, 7);
        must(rig.logs.trim(&mut rig.io, &mut rig.x, b, 3), "trim");
        let _: Seen = drive(rig);
        must(rig.logs.reset(&mut rig.io, &mut rig.x, b, 900, 5), "reset");
        let _: Seen = drive(rig);
        let _: u64 = append(rig, b, 100, 8);
        let _: Seen = drive(rig);
    }

    #[test]
    fn nothing_is_allocated_after_build() {
        let mut rig = Rig::new(sizes());
        sealed(|| {
            must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
            assert!(drive(&mut rig).ready);
            let a = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 7), "add");
            let b = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 8), "add");
            let _: Seen = drive(&mut rig);
            every_operation(&mut rig, a, b);
            // Removed, and its slot taken again.
            must(rig.logs.remove(&mut rig.io, &mut rig.x, b), "remove");
            let _: Seen = drive(&mut rig);
            let again = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 9), "add");
            let _: Seen = drive(&mut rig);
            let _: u64 = append(&mut rig, again, 100, 1);
            // Closed and opened again.
            must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
            assert!(drive(&mut rig).closed);
            must(
                rig.logs
                    .open(&mut rig.io, &mut rig.x, "/pool", Policy::Report),
                "open",
            );
            let seen = drive(&mut rig);
            assert!(seen.ready && seen.held == [false, false]);
            let (Some(a2), Some(b2)) = (seen.opened[0], seen.opened[1]) else {
                fail(format_args!("two logs opened"));
            };
            every_operation(&mut rig, a2, b2);
            // Power lost with writes in flight, and opened again.
            let _: u64 = append(&mut rig, a2, 100, 3);
            rig.power_loss();
            must(
                rig.logs
                    .open(&mut rig.io, &mut rig.x, "/pool", Policy::Alone),
                "open",
            );
            assert!(drive(&mut rig).ready);
        });
    }

    #[test]
    fn nothing_is_allocated_by_a_hold_and_its_repair() {
        let (mut rig, log) = Rig::with_log();
        sealed(|| {
            for fill in 1..=4 {
                let _: u64 = append(&mut rig, log, 100, fill);
            }
            let _: Seen = drive(&mut rig);
            let parent = read(&mut rig, log, 2);
            must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
            assert!(drive(&mut rig).closed);
            // Op 3 lies in the third block of the pool's first chunk.
            let at = 6 * u64::from(BLOCK) + 90;
            must(
                rig.io.inner_mut().corrupt_medium_bit("/pool", at, 2),
                "a bit",
            );
            must(
                rig.logs
                    .open(&mut rig.io, &mut rig.x, "/pool", Policy::Report),
                "open",
            );
            let seen = drive(&mut rig);
            assert!(seen.ready && seen.held[0]);
            let Some(held) = seen.opened[0] else {
                fail(format_args!("the log opened"));
            };
            let (extent, same) = rig.sealed(100, 3, 3, parent);
            must(
                rig.logs.repair(&mut rig.io, &mut rig.x, held, &same),
                "repair",
            );
            let _: bool = must(rig.x.release(extent), "release");
            let _: Seen = drive(&mut rig);
            let _: u64 = append(&mut rig, held, 100, 5);
            let _: Seen = drive(&mut rig);
        });
    }

    /// Turn the set `turns` times and take no event: what it has to
    /// report waits in memory planned for it.
    fn turns(rig: &mut Rig, turns: u32) {
        for _ in 0..turns {
            let wait = rig.io.outstanding() > 0;
            must(rig.io.tick(wait, &mut rig.out), "tick");
            while let Some(c) = rig.out.pop() {
                let _: bool = rig.logs.on_completion(&mut rig.io, &mut rig.x, c);
            }
            rig.logs.poll(&mut rig.io, &mut rig.x);
        }
    }

    /// What a ready set refuses, each call with nothing submitted.
    fn refusals(rig: &mut Rig, a: Log) {
        let full = rig.logs.add(&mut rig.io, &mut rig.x, 0, 9);
        assert_eq!(full.err(), Some(RefusedError::full()));
        let no_class = rig.logs.add(&mut rig.io, &mut rig.x, 4, 9);
        assert_eq!(no_class.err(), Some(RefusedError::range()));
        let beyond = rig.logs.truncate(&mut rig.io, &mut rig.x, a, 99);
        assert_eq!(beyond, Err(RefusedError::range()));
        let untrimmed = rig.logs.trim(&mut rig.io, &mut rig.x, a, 99);
        assert_eq!(untrimmed, Err(RefusedError::range()));
        let (extent, spans) = rig.entry(100, 3);
        rig.io.buf(extent.buf())[40..44].copy_from_slice(&7u32.to_le_bytes());
        let headless = rig.logs.append(&mut rig.io, &mut rig.x, a, &spans);
        assert_eq!(headless, Err(RefusedError::too_large()));
        let _: bool = must(rig.x.release(extent), "release");
    }

    #[test]
    fn nothing_is_allocated_by_failures_refusals_and_a_poisoned_set() {
        let mut rig = Rig::new(sizes());
        sealed(|| {
            // An opening of what is not there, and of no path at all.
            let nothing = rig
                .logs
                .open(&mut rig.io, &mut rig.x, "/nope", Policy::Report);
            assert_eq!(nothing, Ok(()));
            assert!(drive(&mut rig).failed);
            let pathless = rig.logs.open(&mut rig.io, &mut rig.x, "", Policy::Report);
            assert_eq!(pathless, Err(RefusedError::bad_path()));
            must(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), "create");
            let _: Usage = rig.logs.usage();
            assert!(drive(&mut rig).ready);
            let a = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 7), "add");
            let b = must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 8), "add");
            let _: Seen = drive(&mut rig);
            refusals(&mut rig, a);
            // Events left where they are over many turns.
            for fill in 1..=3 {
                let _: u64 = append(&mut rig, a, 100, fill);
                let _: u64 = append(&mut rig, b, 100, fill);
                turns(&mut rig, 50);
            }
            let _: Usage = rig.logs.usage();
            assert_eq!(rig.logs.record(a).map(<[u8]>::len), Ok(0));
            let _: Seen = drive(&mut rig);
            // Poisoned with appends, a record and a trim in flight.
            let failing = DiskFaults::NONE.with_sync_fail(1_000_000);
            rig.io.inner_mut().set_disk_faults(failing);
            let _: u64 = append(&mut rig, a, 100, 4);
            let _: u64 = append(&mut rig, b, 100, 4);
            must(
                rig.logs.set_record(&mut rig.io, &mut rig.x, b, b"lost"),
                "record",
            );
            must(rig.logs.trim(&mut rig.io, &mut rig.x, a, 1), "trim");
            let seen = drive(&mut rig);
            assert!(seen.poisoned && seen.dropped == 2);
            // A poisoned set refuses an append, and takes a read and a
            // close.
            let (extent, spans) = rig.entry(100, 5);
            let refused = rig.logs.append(&mut rig.io, &mut rig.x, a, &spans);
            assert_eq!(refused, Err(RefusedError::poisoned()));
            let _: bool = must(rig.x.release(extent), "release");
            let _: u128 = read(&mut rig, a, 2);
            rig.io.inner_mut().set_disk_faults(DiskFaults::NONE);
            must(rig.logs.close(&mut rig.io, &mut rig.x), "close");
            assert!(drive(&mut rig).closed);
            assert_eq!(rig.logs.flushed(a), Err(RefusedError::stale()));
            let again = rig
                .logs
                .open(&mut rig.io, &mut rig.x, "/pool", Policy::Report);
            assert_eq!(again, Ok(()));
            assert!(drive(&mut rig).ready);
            rig.logs.lost(&mut rig.x);
        });
    }
}
