// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The explorations of the log model. Each is bounded by what its logs
//! hold when it starts, the operations a run asks and which (its
//! palette), the faults it may meet, and the departures from the first
//! order of completions, which also bound how many of the writes no sync
//! covered a power loss keeps.

use super::super::drive::{Act, How, Pre, FULL, NAMES, REFUSED, WAITED};
use super::super::explore::{check, explore, replay_broken, Bounds, Failure, Scenario, Stepped};
use super::{Wal, CONTRACT};
use longshore_common::sim::choose::Chooser;
use longshore_common::sim::digest::Digester;
use std::time::Duration;

/// Within `faults` faults and `orders` departures from the first order of
/// completions, for at most a quarter of an hour. The bound on states
/// counts every one generated, those merged away included, and is set
/// out of the way.
fn bounds(faults: u32, orders: u32) -> Bounds {
    Bounds::new()
        .faults(faults)
        .orders(orders)
        .timeout(Duration::from_secs(900))
        .states(2_000_000_000)
}

/// One log that holds an entry, appended to and truncated with its
/// writes in flight, on a disk that does nothing wrong, its completions
/// in any order within `orders` departures from the first.
fn in_flight(ops: u32, orders: u32) -> Wal {
    static PALETTE: [Act; 2] = [Act::Append, Act::Truncate];
    static BEFORE: [Pre; 2] = [Pre::Add(0), Pre::Append(0, 1)];
    let mut how = How::new(&PALETTE, &[0], ops);
    how.before = &BEFORE;
    Wal::new(how, bounds(0, orders))
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "an exploration: run in release by scripts/test-explore.sh"
)]
fn appends_and_truncations_in_flight_in_any_order_keep_the_contract() {
    static CASES: [usize; 2] = [WAITED, REFUSED];
    static CASE_NAMES: [&str; 2] = [NAMES[WAITED], NAMES[REFUSED]];
    let scenario = in_flight(3, 3).cases(&CASES, &CASE_NAMES);
    let report = explore(&scenario);
    assert!(report.states > 500, "{report}");
}

/// One list of answers an exploration printed, replayed as an ordinary
/// run that prints every step:
/// `WAL_EXPLORE=flight:0,0,1 cargo test -p longshore_wal --release
/// --test wal_model replay -- --ignored --nocapture`.
#[test]
#[ignore = "replays a list of answers named in WAL_EXPLORE"]
fn replay() {
    let named = std::env::var("WAL_EXPLORE").expect("WAL_EXPLORE=<exploration>:<answers>");
    let (which, list) = named.split_once(':').expect("<exploration>:<answers>");
    let answers: Vec<u16> = list
        .split(',')
        .map(|a| a.trim().parse().expect("an answer"))
        .collect();
    let scenario = match which {
        "flight" => in_flight(3, 3),
        other => panic!("no exploration {other}"),
    };
    // To its end, every decision past the list answered the first way.
    let scenario = scenario.traced();
    let chooser = Chooser::scripted(scenario.bounds().script(&answers));
    let mut w = scenario.build(chooser);
    while scenario.step(&mut w) == Stepped::Going {}
    println!("broken: {}; why: {:?}", w.broke(), super::last_failure());
}

/// A run's digest is the same for the same list of answers, whatever ran
/// before it on the thread, and another for another list.
#[test]
fn one_list_gives_one_digest_and_another_list_another() {
    let scenario = in_flight(2, 0);
    let digest = |answers: &[u16]| {
        let chooser = Chooser::scripted(scenario.bounds().script(answers));
        let mut w = scenario.build(chooser);
        while scenario.step(&mut w) == Stepped::Going {}
        let mut d = Digester::new();
        scenario.digest(&w, &mut d);
        d.digest()
    };
    let (append, truncate) = (digest(&[0, 0]), digest(&[1, 0]));
    assert_eq!(append, digest(&[0, 0]));
    assert_eq!(truncate, digest(&[1, 0]));
    assert_ne!(append, truncate);
}

/// The exploration of `scenario` must break the contract, and the list
/// of answers it gives must break it again when replayed as an ordinary
/// run: what the check that failed said.
fn found(scenario: &Wal) -> String {
    let failure = check(scenario).unwrap_err();
    let Failure::Broken { property, answers } = &failure else {
        panic!("{failure}");
    };
    assert_eq!(*property, CONTRACT, "{failure}");
    assert_eq!(replay_broken(scenario, answers), [CONTRACT]);
    let why = super::last_failure().unwrap_or_default();
    println!("found with the answers {answers:?}: {why}");
    let _: usize = FULL;
    why
}

#[test]
#[cfg_attr(
    not(longshore_mutant = "wal_truncate_in_flight"),
    ignore = "needs --cfg longshore_mutant=\"wal_truncate_in_flight\""
)]
fn a_truncation_with_a_write_in_flight_is_found() {
    let why = found(&in_flight(3, 3));
    assert!(why.contains("W10"), "{why}");
}
