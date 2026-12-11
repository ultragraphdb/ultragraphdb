// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Changes of a log's entry in the table (contract C10), records (C8),
//! reads (C9), closing (C12) and poisoning (C11).

use super::rig::{BLOCK, Rig, of_log};

use longshore_common::io::Io;
use longshore_common::sim::DiskFaults;
use longshore_file::FileError;
use longshore_file::check::{fail, must};
use ultragraphdb_transactions_wal::WalErrorEnum;
use ultragraphdb_transactions_wal::{Event, Extents, Log, RefusedError, WalError};

/// Read op `op` of `log` and give what the read reports, and the bytes.
fn read(rig: &mut Rig, log: Log, op: u64) -> (Result<u32, WalError>, Vec<u8>) {
    let extent = match Extents::take(&mut rig.x) {
        Some(e) => e,
        None => fail(format_args!("no extent left to read into")),
    };
    let into = (extent, 0, 2 * BLOCK);
    must(
        rig.logs.read(&mut rig.io, &mut rig.x, log, op, into),
        "read",
    );
    let events = rig.settle();
    let result = events.iter().find_map(|e| {
        if let Event::Read {
            log: l,
            op: o,
            result,
        } = *e
        {
            (l == log && o == op).then_some(result)
        } else {
            None
        }
    });
    let bytes = rig.io.buf(extent.buf())[..(2 * BLOCK) as usize].to_vec();
    let _: bool = must(rig.x.release(extent), "release");
    match result {
        Some(result) => (result, bytes),
        None => fail(format_args!("no read reported in {events:?}")),
    }
}

#[test]
fn an_entry_reads_back_verified_and_a_flipped_bit_is_reported() {
    let (mut rig, log) = Rig::with_log();
    assert_eq!(rig.append(log, 5000, 2), 1);
    assert_eq!(rig.append(log, 300, 3), 2);
    let (extent, _) = rig.entry(100, 0);
    let into = (extent, 0, 2 * BLOCK);
    let early = rig.logs.read(&mut rig.io, &mut rig.x, log, 2, into);
    assert_eq!(
        early,
        Err(RefusedError::busy()),
        "its write has not completed"
    );
    let none = rig.logs.read(&mut rig.io, &mut rig.x, log, 3, into);
    assert_eq!(none, Err(RefusedError::range()));
    let _: bool = must(rig.x.release(extent), "release");
    let _: Vec<Event> = rig.settle();
    let (result, bytes) = read(&mut rig, log, 1);
    assert_eq!(result, Ok(5000));
    assert!(bytes[64..5000].iter().all(|&b| b == 2));
    assert_eq!(read(&mut rig, log, 2).0, Ok(300));
    // Op 1 lies at the start of the first chunk: block 4 of the pool.
    let at = 4 * u64::from(BLOCK) + 1000;
    must(
        rig.io.inner_mut().corrupt_medium_bit("/pool", at, 3),
        "a bit",
    );
    assert_eq!(read(&mut rig, log, 1).0, Err(WalError::corrupt(1)));
    assert_eq!(
        read(&mut rig, log, 2).0,
        Ok(300),
        "a failed read poisons nothing"
    );
}

#[test]
fn a_truncated_log_ends_there_and_takes_appends_at_its_new_end() {
    let (mut rig, log) = Rig::with_log();
    for fill in 1..=4 {
        let _: u64 = rig.append(log, 100, fill);
    }
    let _: Vec<Event> = rig.settle();
    assert_eq!(
        rig.logs.truncate(&mut rig.io, &mut rig.x, log, 5),
        Err(RefusedError::range())
    );
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, log, 2), Ok(()));
    let (extent, spans) = rig.entry(100, 9);
    let busy = rig.logs.append(&mut rig.io, &mut rig.x, log, &spans);
    assert_eq!(
        busy,
        Err(RefusedError::busy()),
        "no append until the truncation is durable"
    );
    assert_eq!(rig.settle(), vec![Event::Truncated { log }]);
    assert_eq!((rig.logs.last(log), rig.logs.flushed(log)), (Ok(2), Ok(2)));
    assert_eq!(rig.logs.append(&mut rig.io, &mut rig.x, log, &spans), Ok(3));
    let _: bool = must(rig.x.release(extent), "release");
    let _: Vec<Event> = rig.settle();
    let (result, bytes) = read(&mut rig, log, 3);
    assert_eq!(result, Ok(100));
    assert!(
        bytes[64..100].iter().all(|&b| b == 9),
        "the new entry, at the old one's place"
    );
    let (into, _) = rig.entry(100, 0);
    let gone = rig
        .logs
        .read(&mut rig.io, &mut rig.x, log, 4, (into, 0, BLOCK));
    assert_eq!(gone, Err(RefusedError::range()));
    let _: bool = must(rig.x.release(into), "release");
}

#[test]
fn a_truncation_waits_for_the_logs_writes_in_flight() {
    let (mut rig, log) = Rig::with_log();
    let _: u64 = rig.append(log, 100, 1);
    let _: u64 = rig.append(log, 100, 2);
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, log, 0), Ok(()));
    let events = rig.settle();
    assert_eq!(events.last(), Some(&Event::Truncated { log }), "{events:?}");
    assert!(
        !events.iter().any(|e| matches!(e, Event::Flushed { .. })),
        "{events:?}"
    );
    assert_eq!((rig.logs.last(log), rig.logs.flushed(log)), (Ok(0), Ok(0)));
    assert_eq!(rig.append(log, 100, 3), 1);
    let after = rig.settle();
    assert!(after.contains(&Event::Flushed { log, op: 1 }), "{after:?}");
    assert_eq!(read(&mut rig, log, 1).1[64], 3);
}

#[test]
fn a_barrier_raises_nothing_for_a_log_truncated_under_it() {
    let (mut rig, log) = Rig::with_log();
    for fill in 1..=3 {
        let _: u64 = rig.append(log, 100, fill);
    }
    // The writes land, and a barrier with target 3 is started.
    rig.land_together();
    rig.logs.poll(&mut rig.io, &mut rig.x);
    assert_eq!(rig.logs.flushed(log), Ok(0));
    // No write is in flight, so the truncation takes effect at once,
    // under the barrier.
    assert_eq!(rig.logs.truncate(&mut rig.io, &mut rig.x, log, 1), Ok(()));
    let events = rig.settle();
    // The barrier under which the log changed raises nothing for it; the
    // next writes it as it now is, and flushes op 1. Of ops 2 and 3,
    // landed and not yet reported, nothing is: the truncation reports
    // them (C6, C12). Op 1 is reported landed, then flushed.
    let cut = [
        Event::Landed { log, op: 1 },
        Event::Flushed { log, op: 1 },
        Event::Truncated { log },
    ];
    assert_eq!(events, cut);
    assert_eq!((rig.logs.last(log), rig.logs.flushed(log)), (Ok(1), Ok(1)));
}

#[test]
fn a_reset_log_is_empty_and_continues_after_the_op_given() {
    let (mut rig, log) = Rig::with_log();
    let _: u64 = rig.append(log, 100, 1);
    let _: u64 = rig.append(log, 100, 2);
    let _: Vec<Event> = rig.settle();
    assert_eq!(
        rig.logs.reset(&mut rig.io, &mut rig.x, log, 1, 0),
        Err(RefusedError::range())
    );
    assert_eq!(
        rig.logs.reset(&mut rig.io, &mut rig.x, log, 500, 0xabc),
        Ok(())
    );
    assert_eq!(rig.settle(), vec![Event::Reset { log }]);
    assert_eq!(
        (rig.logs.beginning(log), rig.logs.last(log)),
        (Ok(501), Ok(500))
    );
    assert_eq!(rig.logs.flushed(log), Ok(500));
    assert_eq!(rig.append(log, 100, 7), 501);
    let _: Vec<Event> = rig.settle();
    let (result, bytes) = read(&mut rig, log, 501);
    assert_eq!(result, Ok(100));
    // The parent given is the parent of the first entry.
    assert_eq!(bytes[16..24], 0xabc_u64.to_le_bytes());
}

#[test]
fn a_log_is_removed_and_its_slot_and_identity_taken_again() {
    let (mut rig, log) = Rig::with_log();
    let other = rig.add(8);
    assert_eq!(
        rig.logs.add(&mut rig.io, &mut rig.x, 0, 7),
        Err(RefusedError::range()),
        "an identity twice"
    );
    assert_eq!(
        rig.logs.add(&mut rig.io, &mut rig.x, 0, 9),
        Err(RefusedError::full()),
        "two slots"
    );
    assert_eq!(
        rig.logs.add(&mut rig.io, &mut rig.x, 1, 9),
        Err(RefusedError::range()),
        "one class"
    );
    let _: u64 = rig.append(log, 100, 1);
    assert_eq!(rig.logs.remove(&mut rig.io, &mut rig.x, log), Ok(()));
    let events = rig.settle();
    assert_eq!(events.last(), Some(&Event::Removed { log }), "{events:?}");
    let (extent, spans) = rig.entry(100, 2);
    assert_eq!(
        rig.logs.append(&mut rig.io, &mut rig.x, log, &spans),
        Err(RefusedError::stale())
    );
    let again = rig.add(7);
    assert_ne!(again, log);
    assert_eq!(again.slot(), log.slot());
    assert_eq!(
        rig.logs.append(&mut rig.io, &mut rig.x, again, &spans),
        Ok(1)
    );
    let _: bool = must(rig.x.release(extent), "release");
    let _: Vec<Event> = rig.settle();
    assert_eq!(read(&mut rig, again, 1).1[64], 2);
    assert_eq!(rig.logs.last(other), Ok(0));
    assert_eq!(rig.logs.record(again), Ok(&[][..]));
}

#[test]
fn a_record_is_durable_by_a_barrier_and_reads_back() {
    let (mut rig, log) = Rig::with_log();
    assert_eq!(rig.logs.record(log), Ok(&[][..]));
    let wide = vec![0u8; rig.logs.record_max() as usize + 1];
    assert_eq!(
        rig.logs.set_record(&mut rig.io, &mut rig.x, log, &wide),
        Err(RefusedError::too_large())
    );
    assert_eq!(
        rig.logs.set_record(&mut rig.io, &mut rig.x, log, b"view 3"),
        Ok(())
    );
    assert_eq!(
        rig.logs.set_record(&mut rig.io, &mut rig.x, log, b"view 4"),
        Err(RefusedError::busy())
    );
    assert_eq!(rig.logs.record(log), Ok(&[][..]), "not durable yet");
    assert_eq!(rig.settle(), vec![Event::RecordSet { log }]);
    assert_eq!(rig.logs.record(log), Ok(&b"view 3"[..]));
    assert_eq!(
        rig.logs
            .set_record(&mut rig.io, &mut rig.x, log, b"view 4, mode fast"),
        Ok(())
    );
    assert_eq!(rig.settle(), vec![Event::RecordSet { log }]);
    assert_eq!(rig.logs.record(log), Ok(&b"view 4, mode fast"[..]));
}

#[test]
fn a_close_completes_what_is_in_flight_and_then_reports() {
    let (mut rig, log) = Rig::with_log();
    let _: u64 = rig.append(log, 100, 1);
    let _: u64 = rig.append(log, 100, 2);
    let _: Vec<Event> = rig.settle();
    let _: u64 = rig.append(log, 100, 3);
    assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, log, 1), Ok(()));
    assert_eq!(
        rig.logs.set_record(&mut rig.io, &mut rig.x, log, b"kept"),
        Ok(())
    );
    assert_eq!(rig.logs.close(&mut rig.io, &mut rig.x), Ok(()));
    let (extent, spans) = rig.entry(100, 4);
    assert_eq!(
        rig.logs.append(&mut rig.io, &mut rig.x, log, &spans),
        Err(RefusedError::not_open())
    );
    let _: bool = must(rig.x.release(extent), "release");
    let events = rig.settle();
    // Every operation in flight reports exactly once, in the order of a
    // log's events (C12: landed, flushed, its record, its change), and
    // then the close.
    let expected = [
        Event::Landed { log, op: 3 },
        Event::Flushed { log, op: 3 },
        Event::RecordSet { log },
        Event::Trimmed { log },
        Event::Closed,
    ];
    assert_eq!(events, expected);
}

#[test]
fn a_trim_above_flushed_is_refused_though_the_log_holds_the_op() {
    let (mut rig, log) = Rig::with_log();
    let _: u64 = rig.append(log, 100, 1);
    let _: Vec<Event> = rig.settle();
    let _: u64 = rig.append(log, 100, 2);
    assert_eq!((rig.logs.flushed(log), rig.logs.last(log)), (Ok(1), Ok(2)));
    assert_eq!(
        rig.logs.trim(&mut rig.io, &mut rig.x, log, 2),
        Err(RefusedError::range()),
        "op 2 is appended, not flushed"
    );
    assert_eq!(rig.logs.trim(&mut rig.io, &mut rig.x, log, 1), Ok(()));
    let events = rig.settle();
    assert!(events.contains(&Event::Trimmed { log }), "{events:?}");
}

#[test]
fn a_failed_sync_poisons_every_log() {
    let (mut rig, a) = Rig::with_log();
    let b = rig.add(8);
    rig.io
        .inner_mut()
        .set_disk_faults(DiskFaults::NONE.with_sync_fail(1_000_000));
    let _: u64 = rig.append(a, 100, 1);
    let _: u64 = rig.append(b, 100, 2);
    assert_eq!(
        rig.logs.set_record(&mut rig.io, &mut rig.x, b, b"lost"),
        Ok(())
    );
    let events = rig.settle();
    // `Poisoned` once, after what the logs had landed and before what
    // was dropped; each log's appends and the record dropped by one
    // `Dropped` of its log; nothing flushed (C11, C12, W7, W8).
    let poisoned = events
        .iter()
        .filter(|e| matches!(e, Event::Poisoned(_)))
        .collect::<Vec<_>>();
    assert!(
        matches!(
            poisoned[..],
            [Event::Poisoned(WalError(WalErrorEnum::File(
                FileError::SyncFailed { .. }
            )))]
        ),
        "{events:?}"
    );
    let at = events.iter().position(|e| matches!(e, Event::Poisoned(_)));
    for (log, op) in [(a, 1), (b, 1)] {
        let own = [Event::Landed { log, op }, Event::Dropped { log }];
        assert_eq!(of_log(&events, log), own, "{events:?}");
        let dropped = events.iter().position(|e| *e == Event::Dropped { log });
        let landed = events.iter().position(|e| *e == own[0]);
        assert!(landed < at && at < dropped, "{events:?}");
    }
    assert_eq!(events.len(), 5, "{events:?}");
    assert_eq!((rig.logs.flushed(a), rig.logs.flushed(b)), (Ok(0), Ok(0)));
    let (extent, spans) = rig.entry(100, 3);
    assert_eq!(
        rig.logs.append(&mut rig.io, &mut rig.x, a, &spans),
        Err(RefusedError::poisoned())
    );
    let _: bool = must(rig.x.release(extent), "release");
    assert_eq!(rig.logs.close(&mut rig.io, &mut rig.x), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Closed]);
}
