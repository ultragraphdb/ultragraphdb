// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The coverage run of a log's life (`ultrastate_graph`, contract
//! S4): every campaign as its model, one after another, and a held log
//! repaired whole (`repairs.rs`), which no campaign does; the machine's
//! counters read after each, every row that has a counter taken by at
//! least one of them, and no signal left unhandled but those listed. The
//! counters are compared with the machine's graph in memory: nothing is
//! written.
//!
//! The machine's counters are one table for a process, and this binary's
//! tests run side by side in one. So the run is a test that is not run
//! with the others, and a test that is runs this binary again, with that
//! one test alone.

use super::campaigns::campaign;
use super::repairs::repairs;
use super::world::Campaign;
use std::process::Command;
use ultragraphdb_transactions_wal::{LIFE_COVER as COVER, LIFE_GRAPH as GRAPH};
use ultrastate_graph::{COVER_ON, Counts, Row, Tran};

/// The name of the run, as the test harness knows it.
const RUN: &str = "cover::the_coverage_run";
/// Set for the process that is the run.
const ALONE: &str = "WAL_COVER_RUN";

#[test]
#[cfg_attr(
    longshore_mutant,
    ignore = "holds the log to its contract, which a deliberate bug breaks"
)]
fn the_campaigns_take_every_row_of_a_logs_life() {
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
    // What each campaign must take of a log's life: a log added, cut and
    // removed, and one found again by an opening, by every one; a log
    // held, by those whose faults hold one.
    let lives = [
        GRAPH.find("free", "ADD", &[]),
        GRAPH.find("adding", "ADDED", &[]),
        GRAPH.find("kept", "CUT", &[]),
        GRAPH.find("kept", "REMOVED", &[]),
        GRAPH.find("free", "FOUND", &[]),
    ];
    let held = GRAPH.find("open", "HELD", &[]);
    let models: [(&str, Campaign, &[Tran]); 9] = [
        ("clean", Campaign::Clean, &[]),
        ("power", Campaign::Power, &[held]),
        ("syncs", Campaign::Syncs, &[]),
        ("bits", Campaign::Bits, &[held]),
        ("silent", Campaign::Silent, &[held]),
        ("errors", Campaign::Errors, &[]),
        ("exits", Campaign::Exits, &[]),
        ("opening", Campaign::Opening, &[held]),
        ("sectors", Campaign::Sectors, &[held]),
    ];
    let mut all = Counts::default();
    let mut failed = Vec::new();
    for (name, which, more) in models {
        let named: Vec<Tran> = lives.iter().chain(more).copied().collect();
        all.add(&model(name, &named, || campaign(which), &mut failed));
    }
    // A held log repaired whole: no campaign repairs.
    let repaired = [
        GRAPH.find("free", "FOUND", &[]),
        held,
        GRAPH.find("held", "REPAIRED", &[]),
    ];
    all.add(&model("repairs", &repaired, repairs, &mut failed));
    assert_eq!(
        failed,
        Vec::<String>::new(),
        "the rows a model did not take"
    );
    let never: Vec<String> = all
        .never(&GRAPH)
        .into_iter()
        .map(|tran| GRAPH.label(tran).to_string())
        .collect();
    assert_eq!(never, NEVER, "the rows no model takes");
    let unhandled: Vec<(&str, &str)> = all
        .unhandled()
        .iter()
        .map(|u| (u.leaf(), u.signal()))
        .collect();
    assert_eq!(unhandled, UNHANDLED, "the signals no state took");
}

/// The rows of a log's life that no model takes: none.
const NEVER: [&str; 0] = [];

/// The signals sent to a log's life that no state took, by the leaf they
/// arrived in: none. Each signal is sent where the set has done what it
/// names, so one not taken is a state the set did not expect. A repair of
/// an open log would send `REPAIRED` to `open`, which does not take it;
/// no model repairs an open log.
const UNHANDLED: [(&str, &str); 0] = [];

/// Run the model `name` on cleared counters and return what it took,
/// the counters cleared again; each row of `named` it did not take, or
/// that has no counter (a choice's head, an entry or an exit), is added
/// to `failed`.
fn model(name: &str, named: &[Tran], run: impl FnOnce(), failed: &mut Vec<String>) -> Counts {
    COVER.reset();
    run();
    let counts = COVER.read(&GRAPH);
    COVER.reset();
    for &tran in named {
        let label = GRAPH.label(tran);
        let counted = GRAPH
            .rows()
            .get(usize::from(tran.row()))
            .is_some_and(Row::counted);
        if !counted {
            failed.push(format!("{name}: `{label}` has no counter"));
        } else if counts.taken(tran) == 0 {
            failed.push(format!("{name}: `{label}` was not taken"));
        }
    }
    counts
}
