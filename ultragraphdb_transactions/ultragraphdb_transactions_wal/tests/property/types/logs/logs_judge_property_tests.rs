// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A pool of two logs, edited behind the set's back and opened under
//! either policy: the opening fails, or every op it reports reads back as
//! that op of one log; a held log truncated at its prefix, trimmed, given
//! a record and an entry, closes; and opened again, it keeps every entry
//! that flushed and the record that was set.

use crate::utils_test::must::must;
use crate::utils_test::pool_edits::{PoolEdit, apply, draw_edit, layout};
use crate::utils_test::set_draw::{cases, flag, ignore, int};
use crate::utils_test::set_entries::opened_logs;
use crate::utils_test::set_rig::{BLOCK, Rig, Shape};
use hegel::TestCase;
use ultragraphdb_tool_bdd::{TestError, TestResult};
use ultragraphdb_transactions_wal::{Event, LogClass, Policy};

/// What a log must keep across the second opening: its slot, the op it
/// must reach, and its record if one was set.
type Kept = (u32, u64, Option<Vec<u8>>);

/// A case: the pool's logs, the edits, and what is done after opening.
struct Case {
    alone: bool,
    ops: [u8; 2],
    edits: Vec<PoolEdit>,
    record: bool,
    trim: bool,
}

fn draw_case(tc: &TestCase) -> Case {
    let ops = [int(tc, 0, 3), int(tc, 0, 2)].map(|n| u8::try_from(n).unwrap_or(0));
    let edits = (0..int(tc, 1, 4)).map(|_| draw_edit(tc)).collect();
    Case {
        alone: flag(tc),
        ops,
        edits,
        record: flag(tc),
        trim: flag(tc),
    }
}

/// Two logs of identities 11 and 22 with `ops` entries each, a record of
/// the first set, closed.
fn populated(ops: [u8; 2]) -> TestResult<Rig> {
    let class = LogClass::new(2, 2 * BLOCK, 6 * u64::from(BLOCK))
        .with_chunks(3)
        .with_entries(4);
    let mut rig = Rig::with_shape(&Shape {
        seed: 1,
        classes: &[class],
        chunk_blocks: 8,
        chunks: 6,
        sector: 4096,
        writes: 4,
        reads: 2,
        durable_writes: false,
    })?;
    assert!(rig.create("/pool")?.contains(&Event::Ready));
    let logs = [
        must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 11), "add")?,
        must(rig.logs.add(&mut rig.io, &mut rig.x, 0, 22), "add")?,
    ];
    let _: Vec<Event> = rig.settle()?;
    for (k, &log) in logs.iter().enumerate() {
        for i in 1..=ops[k] {
            let tag = i.wrapping_add(if k == 0 { 0 } else { 100 });
            let _: Option<u64> = rig.append(log, 200, tag)?;
            let _: Vec<Event> = rig.settle()?;
        }
    }
    ignore(
        rig.logs
            .set_record(&mut rig.io, &mut rig.x, logs[0], b"init"),
    );
    let _: Vec<Event> = rig.settle()?;
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close")?;
    let _: Vec<Event> = rig.settle()?;
    Ok(rig)
}

/// Every op `log` was reported with reads back as that op of one log.
fn reads_back(
    rig: &mut Rig,
    log: ultragraphdb_transactions_wal::Log,
    first: u64,
    prefix: u64,
) -> TestResult {
    let mut identity = None;
    for op in first..=prefix {
        let back = match rig.read(log, op)? {
            Ok(back) => back,
            Err(e) => return Err(TestError::new(format!("reported op {op}: {e:?}"))),
        };
        assert_eq!(back.op, op, "read({op})");
        assert_eq!(*identity.get_or_insert(back.log), back.log, "read({op})");
    }
    Ok(())
}

/// Use each opened log: truncate a held one at its prefix, trim, set a
/// record, append. What each must keep.
fn use_opened(rig: &mut Rig, events: &[Event], case: &Case) -> TestResult<Vec<Kept>> {
    let mut kept = Vec::new();
    for (log, rep) in opened_logs(events) {
        reads_back(rig, log, rep.first(), rep.prefix())?;
        if rep.held() {
            must(
                rig.logs
                    .truncate(&mut rig.io, &mut rig.x, log, rep.prefix()),
                "truncate a held log",
            )?;
            let _: Vec<Event> = rig.settle()?;
        }
        if case.trim && rep.prefix() >= rep.first() {
            ignore(rig.logs.trim(&mut rig.io, &mut rig.x, log, rep.first()));
            let _: Vec<Event> = rig.settle()?;
        }
        let mut record = None;
        if case.record
            && rig
                .logs
                .set_record(&mut rig.io, &mut rig.x, log, b"after-open")
                .is_ok()
            && rig.settle()?.contains(&Event::RecordSet { log })
        {
            record = Some(b"after-open".to_vec());
        }
        let flushed = match rig.append(log, 200, 0xAB)? {
            Some(op) => rig
                .settle()?
                .iter()
                .any(|e| matches!(*e, Event::Flushed { log: l, op: o } if l == log && o >= op))
                .then_some(op),
            None => None,
        };
        match flushed {
            Some(op) => kept.push((log.slot(), op, record)),
            None if record.is_some() => kept.push((log.slot(), rep.prefix(), record)),
            None => {}
        }
    }
    Ok(kept)
}

/// The second opening finds each log kept, at its op or past it, with
/// its record.
fn second_open(rig: &mut Rig, kept: &[Kept]) -> TestResult {
    let events = rig.open("/pool", Policy::Report)?;
    assert!(events.contains(&Event::Ready), "second open: {events:?}");
    let opened = opened_logs(&events);
    for (slot, op, record) in kept {
        let found = opened.iter().find(|(l, _)| l.slot() == *slot);
        let Some(&(log, rep)) = found else {
            return Err(TestError::new(format!("slot {slot} vanished: {events:?}")));
        };
        assert!(rep.prefix() >= *op, "slot {slot}: {rep:?} below {op}");
        if let Some(rec) = record {
            assert_eq!(rig.logs.record(log), Ok(rec.as_slice()), "slot {slot}");
        }
    }
    Ok(())
}

/// One to four edits of a pool of two logs, the fields of its tables and
/// records most often, at their edges.
#[hegel::test(cases(200))]
fn corrupt_resealed_pools_open_and_persist_cleanly(tc: TestCase) {
    let case = draw_case(&tc);
    assert_eq!(corrupt_resealed(&case), Ok(()));
}

/// The case of [`corrupt_resealed_pools_open_and_persist_cleanly`]: what
/// cannot go on fails it.
fn corrupt_resealed(case: &Case) -> TestResult {
    let mut rig = populated(case.ops)?;
    let at = layout(&rig)?;
    for &edit in &case.edits {
        apply(&mut rig, &at, edit)?;
    }
    let policy = if case.alone {
        Policy::Alone
    } else {
        Policy::Report
    };
    let events = rig.open("/pool", policy)?;
    if events.iter().any(|e| matches!(e, Event::Failed(_))) {
        return Ok(());
    }
    assert!(events.contains(&Event::Ready), "{events:?}");
    let kept = use_opened(&mut rig, &events, case)?;
    must(rig.logs.close(&mut rig.io, &mut rig.x), "close")?;
    assert!(rig.settle()?.contains(&Event::Closed));
    second_open(&mut rig, &kept)
}
