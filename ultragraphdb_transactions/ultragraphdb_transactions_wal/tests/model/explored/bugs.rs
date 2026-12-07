// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The log's deliberate bugs, as the requirement *Log explored* lists
//! them: each is built into the crate by `--cfg longshore_mutant="..."`
//! (`scripts/test-explore.sh --mutants`), an exploration must find it,
//! and the list of answers it gives must break the contract again when
//! replayed as an ordinary run.

use super::super::explore::{check, replay_broken, Failure};
use super::scenarios::{
    bits, changes, crashes, failed_syncs, holds, in_flight, quota, reopened, repair_open,
    stale_table,
};
use super::{Wal, CONTRACT};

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
    why
}

/// A test that runs only in the build with deliberate bug `$bug`: the
/// exploration of `$scenario` must find it.
macro_rules! finds {
    ($name:ident, $bug:literal, $scenario:expr) => {
        #[test]
        #[cfg_attr(
                                                    not(longshore_mutant = $bug),
                                                    ignore = "needs its --cfg longshore_mutant"
                                                )]
        fn $name() {
            let why = found(&$scenario);
            assert!(!why.is_empty(), "the check that failed said nothing");
        }
    };
}

finds!(
    flushed_raised_past_an_entry_not_durable_is_found,
    "wal_flushed_past_durable",
    crashes(2, 1)
);
finds!(
    a_table_entry_with_a_flushed_no_barrier_made_durable_is_found,
    "wal_table_flushed_unsynced",
    failed_syncs(3, 1)
);
finds!(
    a_sync_before_its_table_writes_completed_is_found,
    "wal_sync_before_tables",
    crashes(2, 1)
);
finds!(
    a_barrier_raising_flushed_of_a_log_truncated_under_it_is_found,
    "wal_barrier_raises_truncated",
    in_flight(3, 3)
);
finds!(
    a_restart_reading_beyond_the_target_is_found,
    "wal_walk_past_target",
    in_flight(3, 3)
);
finds!(
    a_tail_taken_without_arriving_at_the_target_is_found,
    "wal_tail_without_target",
    crashes(2, 1)
);
finds!(
    a_log_with_ops_missing_opened_without_being_held_is_found,
    "wal_missing_not_held",
    bits(2)
);
finds!(
    a_held_logs_entry_changed_in_more_than_its_mark_is_found,
    "wal_held_entry_rewritten",
    holds(2, 1)
);
finds!(
    a_repair_of_an_open_log_before_its_mark_is_durable_is_found,
    "wal_repair_before_mark",
    repair_open(2, 1)
);
finds!(
    an_opening_that_reports_before_it_has_synced_is_found,
    "wal_open_reports_unsynced",
    crashes(2, 1)
);
finds!(
    a_truncation_with_a_write_in_flight_is_found,
    "wal_truncate_in_flight",
    in_flight(3, 3)
);
finds!(
    appends_before_a_truncations_barrier_completed_are_found,
    "wal_append_before_truncated",
    in_flight(3, 3)
);
finds!(
    a_dropped_chunk_taken_before_its_barrier_completed_is_found,
    "wal_dropped_chunk_free",
    quota(2, 1)
);
finds!(
    a_table_block_chosen_by_the_lower_number_is_found,
    "wal_copy_by_lower_number",
    in_flight(3, 3)
);
finds!(
    a_record_of_another_log_taken_for_a_logs_own_is_found,
    "wal_record_of_another_log",
    changes(3, 2)
);
finds!(
    a_hold_lost_when_a_barrier_writes_its_block_is_found,
    "wal_hold_lost_on_rewrite",
    bits(2)
);
finds!(
    a_held_log_repairing_into_another_logs_chunk_is_found,
    "wal_held_takes_others_chunk",
    stale_table(2)
);
finds!(
    a_removal_that_does_not_wait_for_a_record_write_is_found,
    "wal_remove_before_record",
    changes(3, 2)
);
finds!(
    an_append_into_a_chunk_another_log_owns_is_found,
    "wal_append_into_others_chunk",
    reopened(3, 1)
);
finds!(
    a_target_past_a_write_in_flight_is_found,
    "wal_target_past_in_flight",
    crashes(3, 2)
);
