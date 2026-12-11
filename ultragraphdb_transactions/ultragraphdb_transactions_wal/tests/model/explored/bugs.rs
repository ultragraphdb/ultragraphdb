// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The log's deliberate bugs, as the requirement *Log explored* lists
//! them. Each is built into the crate by `--cfg longshore_mutant="..."`
//! with the bare `--cfg longshore_mutant` beside it (`scripts/explore.sh`,
//! one build a bug), and in its build the
//! exploration [`BUGS`] gives it must find it: a check of the model must
//! fail, the one that states the rule the bug breaks, and the list of
//! answers that led there must break the contract again when replayed as
//! an ordinary run. On the log as it is built, each of those explorations
//! keeps the contract, so what finds a bug is the bug.
//!
//! A bug's build runs every test of the model that does not hold the log
//! to its contract, with no filter by name: the one that finds the bug
//! built in is among them.

use super::super::creating::{WHOLE, creation};
use super::super::explore::{Failure, Scenario, check, replay_broken};
use super::tests::sized;
use super::{CONTRACT, last_failure};
use longshore_file::check::{fail, some};

/// A deliberate bug: its name, whether this build has it, the exploration
/// that must find it and the rule the check that finds it states, as its
/// message names it.
struct Bug {
    name: &'static str,
    built: bool,
    exploration: Exploration,
    rule: &'static str,
}

/// An exploration of the log (`sized`: the scenario, its operations and
/// its departures from the first order of completions) or of a pool's
/// creation (its departures).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Exploration {
    Log(&'static str, u32, u32),
    Creation(u32),
}

use Exploration::{Creation, Log};

const BUGS: [Bug; 21] = [
    Bug {
        name: "wal_flushed_past_durable",
        built: cfg!(longshore_mutant = "wal_flushed_past_durable"),
        exploration: Log("crashes", 2, 1),
        rule: "(C6)",
    },
    Bug {
        name: "wal_table_flushed_unsynced",
        built: cfg!(longshore_mutant = "wal_table_flushed_unsynced"),
        exploration: Log("syncs", 3, 1),
        rule: "(W10)",
    },
    Bug {
        name: "wal_sync_before_tables",
        built: cfg!(longshore_mutant = "wal_sync_before_tables"),
        exploration: Log("crashes", 2, 1),
        rule: "(W10)",
    },
    Bug {
        name: "wal_barrier_raises_truncated",
        built: cfg!(longshore_mutant = "wal_barrier_raises_truncated"),
        exploration: Log("flight", 3, 3),
        rule: "(W2)",
    },
    Bug {
        name: "wal_walk_past_target",
        built: cfg!(longshore_mutant = "wal_walk_past_target"),
        exploration: Log("flight", 3, 3),
        rule: "(W3, W4)",
    },
    Bug {
        name: "wal_tail_without_target",
        built: cfg!(longshore_mutant = "wal_tail_without_target"),
        exploration: Log("crashes", 2, 1),
        rule: "(W3, W4)",
    },
    Bug {
        name: "wal_missing_not_held",
        built: cfg!(longshore_mutant = "wal_missing_not_held"),
        exploration: Log("bits", 2, 0),
        rule: "(W3)",
    },
    Bug {
        name: "wal_held_entry_rewritten",
        built: cfg!(longshore_mutant = "wal_held_entry_rewritten"),
        exploration: Log("holds", 2, 1),
        rule: "(C7)",
    },
    Bug {
        name: "wal_repair_before_mark",
        built: cfg!(longshore_mutant = "wal_repair_before_mark"),
        exploration: Log("repair", 2, 1),
        rule: "(W10)",
    },
    Bug {
        name: "wal_open_reports_unsynced",
        built: cfg!(longshore_mutant = "wal_open_reports_unsynced"),
        exploration: Log("crashes", 2, 1),
        rule: "(W3, W4)",
    },
    Bug {
        name: "wal_truncate_in_flight",
        built: cfg!(longshore_mutant = "wal_truncate_in_flight"),
        exploration: Log("flight", 3, 3),
        rule: "(W10)",
    },
    Bug {
        name: "wal_append_before_truncated",
        built: cfg!(longshore_mutant = "wal_append_before_truncated"),
        exploration: Log("flight", 3, 3),
        rule: "(C7, C10)",
    },
    Bug {
        name: "wal_dropped_chunk_free",
        built: cfg!(longshore_mutant = "wal_dropped_chunk_free"),
        exploration: Log("quota", 2, 1),
        rule: "(W10)",
    },
    Bug {
        name: "wal_copy_by_lower_number",
        built: cfg!(longshore_mutant = "wal_copy_by_lower_number"),
        exploration: Log("flight", 3, 3),
        rule: "(W3, W4)",
    },
    Bug {
        name: "wal_record_of_another_log",
        built: cfg!(longshore_mutant = "wal_record_of_another_log"),
        exploration: Log("changes", 3, 2),
        rule: "(W3, W4)",
    },
    Bug {
        name: "wal_hold_lost_on_rewrite",
        built: cfg!(longshore_mutant = "wal_hold_lost_on_rewrite"),
        exploration: Log("bits", 2, 0),
        rule: "(W12, C7)",
    },
    Bug {
        name: "wal_held_takes_others_chunk",
        built: cfg!(longshore_mutant = "wal_held_takes_others_chunk"),
        exploration: Log("stale", 2, 0),
        rule: "(W10)",
    },
    Bug {
        name: "wal_remove_before_record",
        built: cfg!(longshore_mutant = "wal_remove_before_record"),
        exploration: Log("changes", 3, 2),
        rule: "(C10)",
    },
    Bug {
        name: "wal_header_before_table",
        built: cfg!(longshore_mutant = "wal_header_before_table"),
        exploration: Creation(2),
        rule: "(C4)",
    },
    Bug {
        name: "wal_append_into_others_chunk",
        built: cfg!(longshore_mutant = "wal_append_into_others_chunk"),
        exploration: Log("reopened", 3, 1),
        // W6 has no check of its own: the entry written into the other
        // log's chunk is found as a loss of that log's.
        rule: "(W10)",
    },
    Bug {
        name: "wal_target_past_in_flight",
        built: cfg!(longshore_mutant = "wal_target_past_in_flight"),
        exploration: Log("crashes", 3, 2),
        rule: "(W3, W4)",
    },
];

/// The exploration of `scenario` breaks `property`, and the list of
/// answers it gives breaks it again when replayed as an ordinary run:
/// what the check that failed in the replay said.
fn broken<S: Scenario>(scenario: &S, property: &str) -> String {
    let failure = match check(scenario) {
        Ok(report) => fail(format_args!("not found: {report}")),
        Err(failure) => failure,
    };
    let Failure::Broken {
        property: broke,
        answers,
    } = &failure
    else {
        fail(format_args!("not found: {failure}"))
    };
    assert_eq!(*broke, property, "{failure}");
    let _: Option<String> = last_failure();
    assert_eq!(replay_broken(scenario, answers), [property]);
    let why = last_failure().unwrap_or_default();
    println!("found with the answers {answers:?}: {why}");
    why
}

#[test]
#[cfg_attr(
    not(longshore_mutant),
    ignore = "needs a --cfg longshore_mutant: scripts/explore.sh builds each bug"
)]
fn the_bug_built_in_is_found_by_the_check_of_its_rule() {
    let bug = some(BUGS.iter().find(|b| b.built), "a bug of the table built in");
    let why = match bug.exploration {
        Log(which, ops, orders) => broken(&sized(which, ops, orders), CONTRACT),
        Creation(orders) => broken(&creation(orders), WHOLE),
    };
    // A check of the model, not a panic of the log's own or of the
    // simulator's: it names where it failed, and the rule it states.
    let by_the_model = why.contains("ultragraphdb_transactions_wal/tests/model/");
    assert!(
        by_the_model && why.contains(bug.rule),
        "{}: found by {why:?}, not by the model's check of {}",
        bug.name,
        bug.rule
    );
}

#[test]
fn a_build_has_one_bug_at_most_each_named_once() {
    assert!(BUGS.iter().filter(|b| b.built).count() <= 1);
    // A bug's build is given the bare name as well, which the tests that
    // hold the log to its contract are ignored by: one without it would
    // run them, and one with it alone would find no bug.
    assert_eq!(
        BUGS.iter().any(|b| b.built),
        cfg!(longshore_mutant),
        "--cfg longshore_mutant and --cfg longshore_mutant=\"<bug>\" go together"
    );
    let mut names: Vec<&str> = BUGS.iter().map(|b| b.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), BUGS.len());
}

#[test]
#[cfg_attr(
    any(not(longshore_explore), longshore_mutant),
    ignore = "explorations: scripts/explore.sh runs them, in release with --cfg longshore_explore"
)]
fn each_bugs_exploration_keeps_the_contract_on_the_log_as_built() {
    let mut explorations: Vec<Exploration> = BUGS.iter().map(|b| b.exploration).collect();
    explorations.dedup();
    explorations.sort_by_key(|e| format!("{e:?}"));
    explorations.dedup();
    for exploration in explorations {
        let checked = match exploration {
            Log(which, ops, orders) => check(&sized(which, ops, orders)).map(|_| ()),
            Creation(orders) => check(&creation(orders)).map(|_| ()),
        };
        if let Err(failure) = checked {
            fail(format_args!("{exploration:?}: {failure}"));
        }
    }
}
