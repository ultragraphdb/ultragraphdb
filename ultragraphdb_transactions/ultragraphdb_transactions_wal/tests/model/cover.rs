// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The coverage run of a log's life (`longshore_statechart`, contract
//! S4): the campaigns as its models, one after another, each one's
//! counts of the machine's rows written as its drawing, and every row
//! that has a counter taken by at least one of them.
//!
//! The machine's counters are one table for a process, and this binary's
//! tests run side by side in one. So the run is a test that is not run
//! with the others, and a test that is runs this binary again, with that
//! one test alone.

use super::campaigns::campaign;
use super::world::Campaign;
use longshore_statechart::{Coverage, Tran, COVER_ON};
use longshore_wal::machine::{COVER, GRAPH};
use std::path::PathBuf;
use std::process::Command;

/// The name of the run, as the test harness knows it.
const RUN: &str = "cover::the_coverage_run";
/// Set for the process that is the run.
const ALONE: &str = "WAL_COVER_RUN";

#[test]
fn the_campaigns_take_every_row_of_a_logs_life() {
    // A replay runs one seed of one campaign: the coverage is not asked.
    if let Ok(replay) = std::env::var("WAL_MODEL") {
        println!("skipped: WAL_MODEL={replay} asks for a replay, not the coverage run");
        return;
    }
    let binary = std::env::current_exe().unwrap();
    let run = Command::new(binary)
        .args(["--exact", RUN, "--ignored", "--nocapture"])
        .env(ALONE, "1")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&run.stdout);
    let wrote = String::from_utf8_lossy(&run.stderr);
    assert!(run.status.success(), "{said}{wrote}");
    assert!(said.contains("1 passed"), "{said}{wrote}");
}

#[test]
#[ignore = "run in a process of its own, by `the_campaigns_take_every_row_of_a_logs_life`"]
fn the_coverage_run() {
    assert!(
        std::env::var_os(ALONE).is_some(),
        "not alone in its process"
    );
    const { assert!(COVER_ON, "the run counts") };
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("model");
    let mut run = Coverage::new("log", &GRAPH, &COVER, dir);
    // What each campaign must take of a log's life: a log added and
    // removed by every one; a log found again and one held, by those
    // that crash or flip a bit.
    let lives = [
        GRAPH.find("free", "ADD", &[]),
        GRAPH.find("adding", "ADDED", &[]),
        GRAPH.find("kept", "CUT", &[]),
        GRAPH.find("kept", "REMOVED", &[]),
    ];
    let found = GRAPH.find("free", "FOUND", &[]);
    let held = GRAPH.find("open", "HELD", &[]);
    let models: [(&str, Campaign, &[Tran]); 4] = [
        ("clean", Campaign::Clean, &[found]),
        ("power", Campaign::Power, &[found, held]),
        ("syncs", Campaign::Syncs, &[found]),
        ("bits", Campaign::Bits, &[found, held]),
    ];
    for (name, which, more) in models {
        let named: Vec<Tran> = lives.iter().chain(more).copied().collect();
        assert!(run.model(name, &named, || campaign(which)).is_some());
    }
    let all = run.finish().unwrap();
    // The rows no campaign takes, each known and explored instead.
    let never: Vec<String> = all
        .never(&GRAPH)
        .into_iter()
        .map(|tran| GRAPH.label(tran).to_string())
        .collect();
    assert_eq!(never, NEVER, "the rows the campaigns never take");
}

/// The rows of a log's life that no campaign takes: none repairs a held
/// log whole. The exploration of holds must (its case `repaired`), and
/// the units do (`repair.rs`).
const NEVER: [&str; 1] = ["held.REPAIRED"];
