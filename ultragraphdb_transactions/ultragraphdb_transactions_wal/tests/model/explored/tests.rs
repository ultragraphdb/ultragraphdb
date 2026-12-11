// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The explorations of the log model: each scenario of `scenarios` within
//! the bounds kept for CI, and the cases it must reach. On the machine
//! they were chosen on, one core each, in release:
//!
//! | Exploration | Operations | Faults | Departures | States | Time |
//! |---|---|---|---|---|---|
//! | `flight` | 5 | 0 | 4 | 69,923 | 41 s |
//! | `crashes` | 4 | 1 | 2 | 400,929 | 86 s |
//! | `holds` | 4 | 1 | 1 | 427,638 | 112 s |
//! | `held` | 4 | 1 | 2 | 140,129 | 26 s |
//! | `syncs` | 5 | 1 | 1 | 111,593 | 47 s |
//! | `torn` | 5 | 1 | 1 | 90,893 | 28 s |
//! | `changes` | 4 | 1 | 3 | 1,005,382 | 183 s |
//! | `quota` | 5 | 1 | 1 | 153,093 | 44 s |
//! | `bits` | 4 | one bit | 0 | 422,409 | 133 s |
//! | `stale` | 3 | one bit | 0 | 37,445 | 13 s |
//! | `repair` | 4 | 1 and a bit | 2 | 120,575 | 43 s |
//! | `three` | 3 | 1 | 3 | 355,593 | 56 s |
//! | `reopened` | 3 | 0 | 2 | 29,767 | 10 s |
//!
//! and a pool's creation (`creating`), with one power loss and two
//! departures: 23,587 states in a second. The thirteen other than `held`,
//! side by side, take three minutes; `held` was measured alone, on an
//! Apple M3 Max.
//!
//! A fault is a power loss, a process's exit, a failed sync or a torn
//! write, as its scenario says; a departure is a completion handed to the
//! set out of the first order, or a write no sync covered that a power
//! loss keeps. `measure` gives the same for other bounds.

use super::super::drive::{
    EXIT, FLIPPED, FULL, HELD, NAMES, POISONED, POWER, REFUSED, REPAIRED, WAITED,
};
use super::super::explore::{Scenario, Stepped, check, explore};
use super::Wal;
use super::scenarios::{
    bits, changes, crashes, failed_syncs, held, holds, in_flight, quota, reopened, repair_open,
    stale_table, three_logs, torn,
};
use longshore_common::sim::choose::Chooser;
use longshore_common::sim::digest::Digester;

/// The bounds kept for CI: each scenario's operations, and its departures
/// from the first order of completions.
const KEPT: [(&str, u32, u32); 13] = [
    ("flight", 5, 4),
    ("crashes", 4, 2),
    ("holds", 4, 1),
    ("held", 4, 2),
    ("syncs", 5, 1),
    ("torn", 5, 1),
    ("changes", 4, 3),
    ("quota", 5, 1),
    ("bits", 4, 0),
    ("stale", 3, 0),
    ("repair", 4, 2),
    ("three", 3, 3),
    ("reopened", 3, 2),
];

#[test]
#[cfg_attr(
    any(not(longshore_explore), longshore_mutant),
    ignore = "an exploration: scripts/explore.sh runs it, in release with --cfg longshore_explore"
)]
fn appends_and_truncations_in_flight_in_any_order_keep_the_contract() {
    static CASES: [usize; 2] = [WAITED, REFUSED];
    static CASE_NAMES: [&str; 2] = [NAMES[WAITED], NAMES[REFUSED]];
    let report = explore(&kept("flight").cases(&CASES, &CASE_NAMES));
    assert!(report.states > 30_000, "{report}");
}

#[test]
#[cfg_attr(
    any(not(longshore_explore), longshore_mutant),
    ignore = "an exploration: scripts/explore.sh runs it, in release with --cfg longshore_explore"
)]
fn a_power_loss_or_an_exit_at_any_step_keeps_what_was_flushed() {
    static CASES: [usize; 3] = [POWER, EXIT, HELD];
    static CASE_NAMES: [&str; 3] = [NAMES[POWER], NAMES[EXIT], NAMES[HELD]];
    let report = explore(&kept("crashes").cases(&CASES, &CASE_NAMES));
    assert!(report.states > 100_000, "{report}");
}

#[test]
#[cfg_attr(
    any(not(longshore_explore), longshore_mutant),
    ignore = "an exploration: scripts/explore.sh runs it, in release with --cfg longshore_explore"
)]
fn a_hold_is_found_again_until_its_user_ends_it() {
    static CASES: [usize; 3] = [POWER, HELD, REPAIRED];
    static CASE_NAMES: [&str; 3] = [NAMES[POWER], NAMES[HELD], NAMES[REPAIRED]];
    let report = explore(&kept("holds").cases(&CASES, &CASE_NAMES));
    assert!(report.states > 200_000, "{report}");
}

/// A log held short and for its table block before the exploration
/// starts, then repaired, truncated and appended to with one power loss,
/// exit or failed sync falling anywhere: the hold is found again until
/// its user ends it, a repair cut after its write landed may be found
/// further along, a repair below the target is redone after a restart,
/// and a truncation a crash cut after its table write landed may end the
/// hold (C7, C11, W12). At four operations and two departures: 140,129
/// states in 26 s on an Apple M3 Max; at five, 2,175,836 in 9 minutes,
/// also passing.
#[test]
#[cfg_attr(
    any(not(longshore_explore), longshore_mutant),
    ignore = "an exploration: scripts/explore.sh runs it, in release with --cfg longshore_explore"
)]
fn a_hold_made_before_a_crash_is_found_again_until_its_user_ends_it() {
    static CASES: [usize; 5] = [POWER, EXIT, POISONED, HELD, REPAIRED];
    static CASE_NAMES: [&str; 5] = [
        NAMES[POWER],
        NAMES[EXIT],
        NAMES[POISONED],
        NAMES[HELD],
        NAMES[REPAIRED],
    ];
    let report = explore(&kept("held").cases(&CASES, &CASE_NAMES));
    assert!(report.states > 100_000, "{report}");
}

#[test]
#[cfg_attr(
    any(not(longshore_explore), longshore_mutant),
    ignore = "an exploration: scripts/explore.sh runs it, in release with --cfg longshore_explore"
)]
fn a_failed_sync_poisons_the_set_and_nothing_it_left_is_reported_unless_durable() {
    static CASES: [usize; 1] = [POISONED];
    static CASE_NAMES: [&str; 1] = [NAMES[POISONED]];
    let report = explore(&kept("syncs").cases(&CASES, &CASE_NAMES));
    assert!(report.states > 50_000, "{report}");
}

#[test]
#[cfg_attr(
    any(not(longshore_explore), longshore_mutant),
    ignore = "an exploration: scripts/explore.sh runs it, in release with --cfg longshore_explore"
)]
fn a_torn_write_poisons_the_set_and_a_write_torn_by_a_power_loss_is_not_taken() {
    static CASES: [usize; 2] = [POWER, POISONED];
    static CASE_NAMES: [&str; 2] = [NAMES[POWER], NAMES[POISONED]];
    let report = explore(&kept("torn").cases(&CASES, &CASE_NAMES));
    assert!(report.states > 40_000, "{report}");
}

#[test]
#[cfg_attr(
    any(not(longshore_explore), longshore_mutant),
    ignore = "an exploration: scripts/explore.sh runs it, in release with --cfg longshore_explore"
)]
fn a_log_removed_added_reset_and_given_a_record_keeps_the_contract_across_a_crash() {
    static CASES: [usize; 2] = [POWER, EXIT];
    static CASE_NAMES: [&str; 2] = [NAMES[POWER], NAMES[EXIT]];
    let report = explore(&kept("changes").cases(&CASES, &CASE_NAMES));
    assert!(report.states > 200_000, "{report}");
}

#[test]
#[cfg_attr(
    any(not(longshore_explore), longshore_mutant),
    ignore = "an exploration: scripts/explore.sh runs it, in release with --cfg longshore_explore"
)]
fn a_dropped_chunk_is_taken_only_once_its_barrier_has_completed() {
    static CASES: [usize; 2] = [POWER, FULL];
    static CASE_NAMES: [&str; 2] = [NAMES[POWER], NAMES[FULL]];
    let report = explore(&kept("quota").cases(&CASES, &CASE_NAMES));
    assert!(report.states > 70_000, "{report}");
}

#[test]
#[cfg_attr(
    any(not(longshore_explore), longshore_mutant),
    ignore = "an exploration: scripts/explore.sh runs it, in release with --cfg longshore_explore"
)]
fn a_flipped_bit_anywhere_holds_a_log_or_leaves_it_whole() {
    static CASES: [usize; 2] = [FLIPPED, HELD];
    static CASE_NAMES: [&str; 2] = [NAMES[FLIPPED], NAMES[HELD]];
    let report = explore(&kept("bits").cases(&CASES, &CASE_NAMES));
    assert!(report.states > 200_000, "{report}");
}

#[test]
#[cfg_attr(
    any(not(longshore_explore), longshore_mutant),
    ignore = "an exploration: scripts/explore.sh runs it, in release with --cfg longshore_explore"
)]
fn a_log_found_through_an_older_table_block_leaves_another_logs_chunk_alone() {
    static CASES: [usize; 2] = [FLIPPED, HELD];
    static CASE_NAMES: [&str; 2] = [NAMES[FLIPPED], NAMES[HELD]];
    let report = explore(&kept("stale").cases(&CASES, &CASE_NAMES));
    assert!(report.states > 15_000, "{report}");
}

#[test]
#[cfg_attr(
    any(not(longshore_explore), longshore_mutant),
    ignore = "an exploration: scripts/explore.sh runs it, in release with --cfg longshore_explore"
)]
fn a_repair_of_an_open_log_is_durable_when_it_is_reported() {
    static CASES: [usize; 2] = [POISONED, REPAIRED];
    static CASE_NAMES: [&str; 2] = [NAMES[POISONED], NAMES[REPAIRED]];
    let report = explore(&kept("repair").cases(&CASES, &CASE_NAMES));
    assert!(report.states > 50_000, "{report}");
}

#[test]
#[cfg_attr(
    any(not(longshore_explore), longshore_mutant),
    ignore = "an exploration: scripts/explore.sh runs it, in release with --cfg longshore_explore"
)]
fn three_logs_in_two_table_blocks_each_keep_their_own_across_a_power_loss() {
    static CASES: [usize; 1] = [POWER];
    static CASE_NAMES: [&str; 1] = [NAMES[POWER]];
    let report = explore(&kept("three").cases(&CASES, &CASE_NAMES));
    assert!(report.states > 150_000, "{report}");
}

#[test]
#[cfg_attr(
    any(not(longshore_explore), longshore_mutant),
    ignore = "an exploration: scripts/explore.sh runs it, in release with --cfg longshore_explore"
)]
fn logs_found_by_an_opening_append_trim_read_and_reopen() {
    let report = explore(&kept("reopened"));
    assert!(report.states > 15_000, "{report}");
}

/// The scenario named `which`, of `ops` operations within `orders`
/// departures from the first order of completions.
pub(super) fn sized(which: &str, ops: u32, orders: u32) -> Wal {
    match which {
        "flight" => in_flight(ops, orders),
        "crashes" => crashes(ops, orders),
        "holds" => holds(ops, orders),
        "held" => held(ops, orders),
        "syncs" => failed_syncs(ops, orders),
        "torn" => torn(ops, orders),
        "changes" => changes(ops, orders),
        "quota" => quota(ops, orders),
        "bits" => bits(ops),
        "stale" => stale_table(ops),
        "repair" => repair_open(ops, orders),
        "three" => three_logs(ops, orders),
        "reopened" => reopened(ops, orders),
        other => panic!("no exploration {other}"),
    }
}

/// The scenario named `which` within the bounds kept for it.
fn kept(which: &str) -> Wal {
    let (_, ops, orders) = KEPT
        .iter()
        .find(|(name, _, _)| *name == which)
        .expect("a scenario with bounds kept");
    sized(which, *ops, *orders)
}

/// One scenario within bounds given, to choose the bounds kept:
/// `WAL_MEASURE="crashes 4 1" cargo test -p ultragraphdb_transactions_wal --release
/// --test wal_model measure -- --ignored --nocapture`, the scenario, its
/// operations and its departures from the first order.
#[test]
#[ignore = "explores the scenario and bounds named in WAL_MEASURE"]
fn measure() {
    let spec = std::env::var("WAL_MEASURE").expect("WAL_MEASURE=\"<scenario> <ops> <orders>\"");
    let mut words = spec.split_whitespace();
    let which = words.next().expect("a scenario");
    let mut number = || words.next().expect("a number").parse().expect("a number");
    let (ops, orders) = (number(), number());
    match check(&sized(which, ops, orders)) {
        Ok(report) => println!("{which} {ops} {orders}: {report}"),
        Err(failure) => println!("{which} {ops} {orders}: {failure}"),
    }
}

/// One list of answers an exploration printed, replayed as an ordinary
/// run that prints every step, to its end:
/// `WAL_EXPLORE=flight:0,2,1 cargo test -p ultragraphdb_transactions_wal --release
/// --test wal_model replay -- --ignored --nocapture`, with the
/// exploration one of those `sized` knows, within the bounds kept for it. A deliberate bug's list is
/// replayed in a build with its `--cfg longshore_mutant`.
#[test]
#[ignore = "replays a list of answers named in WAL_EXPLORE"]
fn replay() {
    let spec = std::env::var("WAL_EXPLORE").expect("WAL_EXPLORE=<exploration>:<answers>");
    let (which, list) = spec.split_once(':').expect("<exploration>:<answers>");
    let answers: Vec<u16> = list
        .split(',')
        .filter(|a| !a.trim().is_empty())
        .map(|a| a.trim().parse().expect("an answer"))
        .collect();
    // To its end, every decision past the list answered the first way.
    let scenario = kept(which).traced();
    let chooser = Chooser::scripted(scenario.bounds().script(&answers));
    let mut w = scenario.build(chooser);
    while scenario.step(&mut w) == Stepped::Going {}
    println!("broken: {}; why: {:?}", w.broke(), super::last_failure());
}

/// A run's digest is the same for the same list of answers, though
/// another list ran before it on the thread, and another for another
/// list.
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
