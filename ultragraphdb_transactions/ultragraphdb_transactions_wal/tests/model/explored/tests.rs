// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The explorations of the log model: each scenario of `scenarios` within
//! the bounds kept for CI, and the cases it must reach.

use super::super::drive::{
    EXIT, FLIPPED, FULL, HELD, NAMES, POISONED, POWER, REFUSED, REPAIRED, WAITED,
};
use super::super::explore::{explore, Scenario, Stepped};
use super::scenarios::{
    bits, changes, crashes, failed_syncs, holds, in_flight, quota, reopened, repair_open,
    stale_table, three_logs,
};
use super::Wal;
use longshore_common::sim::choose::Chooser;
use longshore_common::sim::digest::Digester;

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "an exploration: run in release by scripts/test-explore.sh"
)]
fn appends_and_truncations_in_flight_in_any_order_keep_the_contract() {
    static CASES: [usize; 2] = [WAITED, REFUSED];
    static CASE_NAMES: [&str; 2] = [NAMES[WAITED], NAMES[REFUSED]];
    let report = explore(&in_flight(4, 3).cases(&CASES, &CASE_NAMES));
    assert!(report.states > 500, "{report}");
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "an exploration: run in release by scripts/test-explore.sh"
)]
fn a_power_loss_or_an_exit_at_any_step_keeps_what_was_flushed() {
    static CASES: [usize; 3] = [POWER, EXIT, HELD];
    static CASE_NAMES: [&str; 3] = [NAMES[POWER], NAMES[EXIT], NAMES[HELD]];
    let report = explore(&crashes(3, 1).cases(&CASES, &CASE_NAMES));
    assert!(report.states > 500, "{report}");
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "an exploration: run in release by scripts/test-explore.sh"
)]
fn a_hold_is_found_again_until_its_user_ends_it() {
    static CASES: [usize; 3] = [POWER, HELD, REPAIRED];
    static CASE_NAMES: [&str; 3] = [NAMES[POWER], NAMES[HELD], NAMES[REPAIRED]];
    let report = explore(&holds(3, 1).cases(&CASES, &CASE_NAMES));
    assert!(report.states > 500, "{report}");
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "an exploration: run in release by scripts/test-explore.sh"
)]
fn a_failed_sync_poisons_the_set_and_nothing_it_left_is_reported_unless_durable() {
    static CASES: [usize; 1] = [POISONED];
    static CASE_NAMES: [&str; 1] = [NAMES[POISONED]];
    let report = explore(&failed_syncs(3, 1).cases(&CASES, &CASE_NAMES));
    assert!(report.states > 500, "{report}");
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "an exploration: run in release by scripts/test-explore.sh"
)]
fn a_log_removed_added_reset_and_given_a_record_keeps_the_contract() {
    let report = explore(&changes(4, 2));
    assert!(report.states > 500, "{report}");
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "an exploration: run in release by scripts/test-explore.sh"
)]
fn a_dropped_chunk_is_taken_only_once_its_barrier_has_completed() {
    static CASES: [usize; 2] = [POWER, FULL];
    static CASE_NAMES: [&str; 2] = [NAMES[POWER], NAMES[FULL]];
    let report = explore(&quota(3, 1).cases(&CASES, &CASE_NAMES));
    assert!(report.states > 500, "{report}");
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "an exploration: run in release by scripts/test-explore.sh"
)]
fn a_flipped_bit_anywhere_holds_a_log_or_leaves_it_whole() {
    static CASES: [usize; 2] = [FLIPPED, HELD];
    static CASE_NAMES: [&str; 2] = [NAMES[FLIPPED], NAMES[HELD]];
    let report = explore(&bits(3).cases(&CASES, &CASE_NAMES));
    assert!(report.states > 100, "{report}");
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "an exploration: run in release by scripts/test-explore.sh"
)]
fn a_log_found_through_an_older_table_block_leaves_another_logs_chunk_alone() {
    static CASES: [usize; 2] = [FLIPPED, HELD];
    static CASE_NAMES: [&str; 2] = [NAMES[FLIPPED], NAMES[HELD]];
    let report = explore(&stale_table(2).cases(&CASES, &CASE_NAMES));
    assert!(report.states > 10, "{report}");
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "an exploration: run in release by scripts/test-explore.sh"
)]
fn a_repair_of_an_open_log_is_durable_when_it_is_reported() {
    static CASES: [usize; 2] = [POISONED, REPAIRED];
    static CASE_NAMES: [&str; 2] = [NAMES[POISONED], NAMES[REPAIRED]];
    let report = explore(&repair_open(2, 1).cases(&CASES, &CASE_NAMES));
    assert!(report.states > 100, "{report}");
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "an exploration: run in release by scripts/test-explore.sh"
)]
fn three_logs_in_two_table_blocks_each_keep_their_own_across_a_power_loss() {
    static CASES: [usize; 1] = [POWER];
    static CASE_NAMES: [&str; 1] = [NAMES[POWER]];
    let report = explore(&three_logs(3, 1).cases(&CASES, &CASE_NAMES));
    assert!(report.states > 500, "{report}");
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "an exploration: run in release by scripts/test-explore.sh"
)]
fn logs_found_by_an_opening_append_trim_read_and_reopen() {
    let report = explore(&reopened(3, 1));
    assert!(report.states > 500, "{report}");
}

/// The scenario an exploration is named by, to replay a list of answers.
fn named(which: &str) -> Wal {
    match which {
        "flight" => in_flight(4, 3),
        "crashes" => crashes(3, 1),
        "holds" => holds(3, 1),
        "syncs" => failed_syncs(3, 1),
        "changes" => changes(4, 2),
        "quota" => quota(3, 1),
        "bits" => bits(3),
        "stale" => stale_table(2),
        "repair" => repair_open(2, 1),
        "three" => three_logs(3, 1),
        "reopened" => reopened(3, 1),
        other => panic!("no exploration {other}"),
    }
}

/// One list of answers an exploration printed, replayed as an ordinary
/// run that prints every step, to its end:
/// `WAL_EXPLORE=flight:0,2,1 cargo test -p longshore_wal --release
/// --test wal_model replay -- --ignored --nocapture`, with the
/// exploration one of those `named` knows. A deliberate bug's list is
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
    let scenario = named(which).traced();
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
