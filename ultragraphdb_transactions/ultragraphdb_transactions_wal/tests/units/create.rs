// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Creating a pool (contract C4).

use super::rig::{sizes, Rig, BLOCK};
use longshore_file::check::Kind;
use longshore_file::FileError;
use longshore_wal::{Event, Refused, WalError};

#[test]
fn a_pool_is_created_and_closed() {
    let mut rig = Rig::new(sizes());
    assert_eq!(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), Ok(()));
    assert_eq!(
        rig.logs.create(&mut rig.io, &mut rig.x, "/other"),
        Err(Refused::NotOpen),
        "a set makes one pool at a time"
    );
    assert_eq!(rig.settle(), vec![Event::Ready]);
    assert_eq!(rig.logs.close(&mut rig.io, &mut rig.x), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Closed]);
    assert_eq!(
        rig.logs.close(&mut rig.io, &mut rig.x),
        Err(Refused::NotOpen)
    );
}

#[test]
fn a_pool_is_not_created_over_a_file() {
    let mut rig = Rig::new(sizes());
    assert_eq!(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Ready]);
    assert_eq!(rig.logs.close(&mut rig.io, &mut rig.x), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Closed]);
    assert_eq!(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), Ok(()));
    let failed = Event::Failed(WalError::File(FileError::Exists));
    assert_eq!(rig.settle(), vec![failed]);
    // The set is empty again, and makes a pool elsewhere.
    assert_eq!(rig.logs.create(&mut rig.io, &mut rig.x, "/pool-2"), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Ready]);
}

#[test]
fn the_zeros_are_synced_before_the_header_is_written() {
    let mut rig = Rig::new(sizes());
    assert_eq!(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Ready]);
    let bytes = rig.config.pool_bytes();
    let ops: Vec<_> = rig.io.since(0).map(|s| s.describe()).collect();
    let pool = ops
        .iter()
        .find_map(|&(kind, slot, _)| (kind == Kind::Open).then_some(slot))
        .expect("the pool's open");
    let of_pool: Vec<_> = ops.iter().filter(|o| o.1 == pool).collect();
    let kinds: Vec<Kind> = of_pool.iter().map(|o| o.0).collect();
    let first_sync = kinds
        .iter()
        .position(|&k| k == Kind::Sync)
        .expect("a sync of the fill");
    // Before the first sync: the open, the reserve, and writes that cover
    // the whole file once.
    let mut covered = 0u64;
    for (kind, _, off) in of_pool[..first_sync].iter().copied() {
        match kind {
            Kind::Open | Kind::Reserve => {}
            Kind::Write => {
                assert_eq!(*off, Some(covered), "the fill is in order, without gaps");
                covered = (covered + u64::from(super::rig::EXTENT)).min(bytes);
            }
            Kind::Close
            | Kind::Read
            | Kind::WriteSpans
            | Kind::Sync
            | Kind::Punch
            | Kind::Status
            | Kind::Rename
            | Kind::Unlink
            | Kind::Mkdir
            | Kind::Other => panic!("{kind:?} before the fill was synced"),
        }
    }
    assert_eq!(covered, bytes, "the whole pool is written through");
    // After it: the header's two copies and the first flush table, then a
    // second sync.
    let after: Vec<_> = of_pool[first_sync + 1..]
        .iter()
        .map(|o| (o.0, o.2))
        .collect();
    let block = u64::from(BLOCK);
    assert_eq!(
        after,
        vec![
            (Kind::Write, Some(0)),
            (Kind::Write, Some(block)),
            (Kind::Write, Some(2 * block)),
            (Kind::Sync, None),
        ]
    );
}

#[test]
fn power_lost_while_creating_leaves_an_empty_set() {
    let mut rig = Rig::new(sizes());
    assert_eq!(rig.logs.create(&mut rig.io, &mut rig.x, "/pool"), Ok(()));
    rig.turn();
    rig.io.inner_mut().power_loss();
    rig.io.lost();
    rig.logs.lost(&mut rig.x);
    assert_eq!(rig.settle(), vec![]);
    assert_eq!(
        rig.logs.close(&mut rig.io, &mut rig.x),
        Err(Refused::NotOpen)
    );
    // Nothing of the lost creation is held: the next one has every slot.
    assert_eq!(rig.logs.create(&mut rig.io, &mut rig.x, "/pool-2"), Ok(()));
    assert_eq!(rig.settle(), vec![Event::Ready]);
}
