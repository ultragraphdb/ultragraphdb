// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Names the crate's deliberate bugs to the compiler: each is built by
//! `--cfg longshore_mutant="..."` (`scripts/test-explore.sh --mutants`),
//! and an exploration of the log model must find it. Nothing else is
//! built here.

/// The deliberate bugs of the write-ahead log, as the requirement *Log
/// explored* of `model-checking` lists them.
const MUTANTS: [&str; 21] = [
    "wal_flushed_past_durable",
    "wal_table_flushed_unsynced",
    "wal_sync_before_tables",
    "wal_barrier_raises_truncated",
    "wal_walk_past_target",
    "wal_tail_without_target",
    "wal_missing_not_held",
    "wal_held_entry_rewritten",
    "wal_repair_before_mark",
    "wal_open_reports_unsynced",
    "wal_truncate_in_flight",
    "wal_append_before_truncated",
    "wal_dropped_chunk_free",
    "wal_copy_by_lower_number",
    "wal_record_of_another_log",
    "wal_hold_lost_on_rewrite",
    "wal_held_takes_others_chunk",
    "wal_remove_before_record",
    "wal_header_before_table",
    "wal_append_into_others_chunk",
    "wal_target_past_in_flight",
];

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let names: Vec<String> = MUTANTS.iter().map(|m| format!("\"{m}\"")).collect();
    println!(
        "cargo::rustc-check-cfg=cfg(longshore_mutant, values({}))",
        names.join(", ")
    );
}
