# The tests of `ultragraphdb_transactions_wal`, against its contract

This file maps the contract of the write-ahead log
(`../docs/add-wal/design.md`: C1 to C13, the invariants W1 to
W12, the state tables, the table of `Files` outcomes, the bounds) to the
tests that hold each part of it, and lists what no test reaches. It was
made at commit `e4a37b7c` of branch `add-wal` by reading every test named
here, and revised where the gaps it listed were closed (*How this list
was made*, at its end, says what that revision changed and ran). It
claims no completeness: a row marked "no test" is one for which no test
was found, and a row with a test is held only as far as that test's body
goes.

## Contents

1. [How to run](#1-how-to-run)
2. [The invariants W1 to W12](#2-the-invariants-w1-to-w12)
3. [The contract's tables, row by row](#3-the-contracts-tables-row-by-row)
4. [Disk and process faults](#4-disk-and-process-faults)
5. [What no test reaches](#5-what-no-test-reaches)
6. [Disagreements found](#6-disagreements-found)
7. [How this list was made](#7-how-this-list-was-made)

How tests are named here:

- `logs_route::a_failed_sync_poisons_every_log`: a test of `unit`, by the
  `src/` file whose behaviour it holds and its name: it is in
  `types/logs/logs_route_tests.rs`, as `src/types/logs/logs_route.rs` is
  where a failed sync poisons the set. The tests mirror `src/`, so a test's
  file is found from its source file's, and every name is unique.
- `campaigns::power_losses`: a seeded campaign of `wal_model`.
- *crashes*: an exploration of `wal_model`, by its short name (table in
  section 1).
- `wal_flushed_past_durable`: a deliberate bug, by its `--cfg
  longshore_mutant` name (table in section 1).
- `check::refusals`: a part of the self-check shipped in
  `src/utils/check.rs` (`check_all`), which `unit` runs on the simulator
  and on the portable backend (`check::the_contract_holds_on_the_simulator`,
  `check::the_contract_holds_on_the_portable_backend`, in
  `utils/check_tests.rs`).
- `property entry::…`, `property wal_config::…`: a property test of
  `property`, by the `src/` file it states a law of and its name, as a unit
  test is; those of `logs_*` are its properties of the whole set on the
  simulator, run on the rig of `property/utils_test/set_rig.rs`.
- The scenarios of `bdd`: the change's three, `features/pooled-log.feature`,
  each a part of what `check::` holds, run through the public interface.
- `wal_blocks`, `wal_open`: the fuzz targets in
  `fuzz/ultragraphdb_transactions_wal/fuzz_targets/` (from the repository's root).

## 1. How to run

| Target | What it is | Command | Time |
|---|---|---|---|
| Everything a plain test run takes | The five targets below, in debug | `HEGEL_DERANDOMIZE=true HEGEL_DATABASE=disabled cargo test -p ultragraphdb_transactions_wal --all-features` | `wal_model` 6.9 s, `property` 1.8 s, `unit` 0.4 s, `bdd` and `wal_alloc` 0.01 s of it, after its build (2026-12-11, a Mac with Apple silicon) |
| `unit` | 215 focused cases on the simulator, turned by hand, with a spy on what the set submits (`TestRig`, the crate's `src/utils_test/test_rig/`, behind its feature `test-utils`; `utils_test/probe.rs`), mirroring `src/`; those that use `utils_test/flight.rs` keep a completion back from the set while the disk has carried the operation out; and the self-check `check_all` on the simulator and on the portable backend with real files (`utils/check_tests.rs`). Every test returns `TestResult` | `cargo test -p ultragraphdb_transactions_wal --features test-utils --test unit` | 0.4 s |
| `property` | Twenty-nine tests, twenty-five Hegel properties and four cases: the block codecs, `Plain`'s sum of a body fed in pieces, a log walked on a damaged disk, the plan, and an entry's edges and the pool header's least block (`utils/disk_property_tests.rs`, `utils/entry_property_tests.rs`); and under `types/logs/` and `traits/`, twelve properties of the whole set on the simulator, each written around a fix of carverauto/longshore#84 (the pool's header read canonically, plans that make pools, formats of the user's own, spans refused before they are touched, a ring of chunks of any length, failed makings and openings that leave nothing in flight, open faults reported as what they were, a held log's repair kept durable, a disk faulting at random, pools edited behind the set's back, a log's life drawn against a model, a change that reports what was earned before it) | `cargo test -p ultragraphdb_transactions_wal --features test-utils --test property` | 1.8 s. Under Cargo every run draws new cases, unless `HEGEL_DERANDOMIZE=true`; Bazel's `property` sets it, and `HEGEL_DATABASE=disabled`, so its runs are a function of the sources. A derandomized case is drawn from the test's module path and name, so the move to `tests/property/` changed which cases a derandomized run takes. With `HEGEL_TEST_CASES=1500`, the whole set's properties take about 30 s |
| `bdd` | The change's three scenarios (`openspec/changes/adopt-longshore-wal/specs/pooled-log/spec.md`, `features/pooled-log.feature`): a log keeps what it is given, a set refuses at once what it cannot take, two sets share one backend; on the simulator | `cargo test -p ultragraphdb_transactions_wal --features test-utils --test bdd` | 0.01 s |
| `wal_model`, in debug | Fifteen tests: nine campaigns of 40 seeds and 400 steps each, the coverage run of a log's life, the guard on runs ended judged, the explorer's digest, the two pools' layouts against the set's (`world::`, `run::`), and the table of deliberate bugs (`explored::bugs::a_build_has_one_bug_at_most_each_named_once`). Twenty are ignored: the fourteen explorations, `measure`, `replay`, `replay_one_seed`, the coverage run itself, which its test starts in a process of its own, and the two tests of the bugs, which need a bug's build or the explorations' | `cargo test -p ultragraphdb_transactions_wal --test wal_model` | 6.8 s, the coverage run's nine campaigns and `repairs` most of it |
| `wal_alloc` | Three runs under the allocation guard: a log's life, a close and an opening, a power loss (`nothing_is_allocated_after_build`); a held log found and repaired (`nothing_is_allocated_by_a_hold_and_its_repair`); an opening that fails, refusals (`BadPath` among them), events left over many turns, a failed sync and the poisoning, and a poisoned set's read and close (`nothing_is_allocated_by_failures_refusals_and_a_poisoned_set`) | `cargo test -p ultragraphdb_transactions_wal --test wal_alloc` | 0.01 s |
| The explorations | Fourteen scenarios, every decision answered in every way within bounds, and each bug's exploration on the log as built; release, `--cfg longshore_explore` | `scripts/explore.sh`: `bazel test --config=explore //ultragraphdb_transactions/ultragraphdb_transactions_wal:wal_model` (`.bazelrc`); `make explore` runs them with the bugs | 30 tests passed, 5 ignored, in 208 s (2026-12-11, a Mac with Apple silicon); `model/explored/tests.rs` records each one's own time |
| The deliberate bugs | Twenty-one builds, one a bug, each of which its exploration must find by the check of its rule: Bazel's `wal_mutant_<bug>`, gathered with `wal_model` in the test suite `:explore` | `make explore`, which runs `scripts/explore.sh --mutants`; one bug: `bazel test --config=explore //ultragraphdb_transactions/ultragraphdb_transactions_wal:wal_mutant_wal_flushed_past_durable` | All 21 passed, 2 s to 54 s each, the whole suite in 3 min 38 s with its builds cached (2026-12-11) |
| The fuzz targets | `wal_blocks`, `wal_open` | `scripts/fuzz.sh ultragraphdb_transactions_wal` (60 s a target by default; needs nightly and cargo-fuzz). `wal_blocks` starts from the seeds in `../testdata/fuzz_seeds/wal_blocks/`, a header, a record, a table block and three entries, each a valid block behind the target's eight picks, written by `fuzz/ultragraphdb_transactions_wal/examples/wal_blocks_seeds.rs` with the crate's own writers and read back before any is written; `wal_open` makes its own pool and needs none | The seeds alone: 508 edges covered against 163 for an empty input, none failing (2026-12-11) |
| On a real kernel | `check_all` on `io_uring`, and with `--posix` on `epoll` | `wal_uring [--dir P] [--posix]`, this crate's binary, Linux only: `bazel run //ultragraphdb_transactions/ultragraphdb_transactions_wal:wal_uring` | Not run here: task 1.7 of `adopt-longshore-wal` |
| The bench | `ultragraphdb_transactions_wal_bench` (`ultragraphdb_bench/`), longshore's `wal_bench`: a measurement, it checks nothing | `bazel run -c opt //ultragraphdb_bench/ultragraphdb_transactions_wal_bench -- --backend posix --secs 1 --dir <folder>` (its options in its `src/main.rs`); see `../docs/wal.md` and the bench's `bench/results/` | Not run here |

The explorations are ignored in every build without `--cfg
longshore_explore`, release included, and in a bug's build; so `cargo
test --release` runs what a debug run does.

### Replay handles

Taken from the code; each was read, and those marked *tried* were run.

| Handle | Where | What it does |
|---|---|---|
| `WAL_MODEL=<Campaign>:<seed>` | `model/campaigns.rs`, test `replay_one_seed` | One seed of one campaign, 400 steps, by the ignored test that reads the variable: `WAL_MODEL=Power:17 cargo test -p ultragraphdb_transactions_wal --test wal_model campaigns::replay_one_seed -- --ignored --exact --nocapture`. The names are those of `world::Campaign`: `Clean`, `Power`, `Syncs`, `Bits`, `Silent`, `Errors`, `Exits`, `Opening`, `Sectors`. A failing run prints its handle, for instance `WAL_MODEL=Power:17`, and the replay prints whether the run ended judged (*What a campaign is*). Unset, or not a campaign and a seed, the replay fails, naming the campaigns there are. No other test reads it: the campaigns and the coverage test run whole whether it is set or not. *Tried* (2026-12-11): `Power:17` passes, `power:17` fails |
| `WAL_MODEL_SEEDS=<n>` | `model/campaigns.rs` | Seeds 1 to `n` for every campaign, in place of 40; `n` must be a number above 0, or every campaign fails, naming the value. *Tried* with 400: all pass; with `0` and `x`: each fails |
| `WAL_MODEL_TRACE` (any value) | `model/bits.rs`, `model/faults.rs`, `model/campaigns.rs` | With `--nocapture`, a campaign prints each flipped bit and what the opening reported, each silent fault it places and where a misplaced write landed, each reported error and the kind of operation it fell on, and where an opening was cut off; and each campaign's count of runs that ended judged and unjudged. It does not print every step. *Tried* |
| `WAL_EXPLORE=<exploration>:<answers>` | `model/explored/tests.rs`, test `replay` | Replays one list of answers as an ordinary run that prints every step: `WAL_EXPLORE=flight:0,2,1 cargo test -p ultragraphdb_transactions_wal --release --test wal_model replay -- --ignored --nocapture`. The exploration is one of `flight`, `crashes`, `holds`, `held`, `syncs`, `torn`, `changes`, `quota`, `bits`, `stale`, `repair`, `three`, `reopened`, always within the bounds kept for CI. The steps print only in a build without `--cfg longshore_explore` (`Run::note`). Not tried; see section 6 for two limits |
| `WAL_MEASURE="<scenario> <ops> <orders>"` | `model/explored/tests.rs`, test `measure` | Explores one scenario within other bounds and prints the report: `WAL_MEASURE="crashes 4 1" cargo test -p ultragraphdb_transactions_wal --release --test wal_model measure -- --ignored --nocapture`. Not tried |
| `HEGEL_TEST_CASES=<n>` | `property/utils_test/set_draw.rs` (`cases`) | Runs `n` cases of each property of the whole set in place of its own count (40 to 600); the other properties of `property` keep theirs. *Tried* with 1500 at five seeds: all pass, in about 20 s each |
| `HEGEL_SEED=<s>`, `HEGEL_DERANDOMIZE=true` | Hegel's own | Draws the cases from seed `s`; or, derandomized, from each test's name, as Bazel's `property` does. *Tried*: seeds 3, 5, 6, 7 and 8 with `HEGEL_TEST_CASES=1500` on the whole set's properties, all pass, before and after the move to `tests/property/`; seed 3 is the one that found the flaw of the model the last revision of section 7 names |

`WAL_COVER_RUN` is set by the coverage test for the process it starts; it
is no handle.

### The explorations

Each run ends with the pool closed, opened and held to the model, the
power lost, and the pool opened again as it was. "Kept" is operations,
faults, departures from the first order of completions.

| Short name | Test in `model/explored/tests.rs` | The run | Kept | Cases it must reach |
|---|---|---|---|---|
| *flight* | `appends_and_truncations_in_flight_in_any_order_keep_the_contract` | One log: append, truncate, completions in any order | 5, 0, 4 | A change waited for writes; an append refused during a change |
| *crashes* | `a_power_loss_or_an_exit_at_any_step_keeps_what_was_flushed` | One log: append, truncate, trim; the power lost or the process ended once, before any step | 4, 1, 2 | Power lost; process ended; a log found held |
| *holds* | `a_hold_is_found_again_until_its_user_ends_it` | One log: append, truncate, repair, remove, add; the power lost once; a hold left to the run | 4, 1, 1 | Power lost; held; a repair reported |
| *held* | `a_hold_made_before_a_crash_is_found_again_until_its_user_ends_it` | One log held short and for its table block before the run: repair, truncate, append; the power lost, the process ended or a sync failed once, anywhere | 4, 1, 2 | Power lost; process ended; poisoned; held; a repair reported |
| *syncs* | `a_failed_sync_poisons_the_set_and_nothing_it_left_is_reported_unless_durable` | One log: append, truncate; one sync fails | 5, 1, 1 | Poisoned |
| *torn* | `a_torn_write_poisons_the_set_and_a_write_torn_by_a_power_loss_is_not_taken` | One log of two-block entries: append, truncate; one write torn and reported, or the power lost once | 5, 1, 1 | Power lost; poisoned |
| *changes* | `a_log_removed_added_reset_and_given_a_record_keeps_the_contract` | One slot: add, remove, record, reset, append; the power lost or the process ended once | 4, 1, 3 | Power lost; process ended |
| *quota* | `a_dropped_chunk_is_taken_only_once_its_barrier_has_completed` | Every chunk owned; the first log trimmed and appended to; the power lost once | 5, 1, 1 | Power lost; a log full |
| *bits* | `a_flipped_bit_anywhere_holds_a_log_or_leaves_it_whole` | Three logs, the pool closed, one bit flipped: byte 9 of a copy of the header, of a table block or of a record, or the `op` field of an entry; then truncate, remove, add, append on two logs; holds left to the run | 4, one bit, 0 | A bit flipped; held |
| *stale* | `a_log_found_through_an_older_table_block_leaves_another_logs_chunk_alone` | A chunk one log trimmed away and another took; one bit flipped in a copy of a table block; repair, truncate, remove, append | 3, one bit, 0 | A bit flipped; held |
| *repair* | `a_repair_of_an_open_log_is_durable_when_it_is_reported` | One open log with one entry damaged on the medium: append, repair; one sync fails | 4, 1, 2 | Poisoned; a repair reported |
| *three* | `three_logs_in_two_table_blocks_each_keep_their_own_across_a_power_loss` | Three logs appended to side by side; the power lost once | 3, 1, 3 | Power lost |
| *reopened* | `logs_found_by_an_opening_append_trim_read_and_reopen` | Two logs found by an opening: append, trim, read, close and open; no fault | 3, 0, 2 | None named |
| *creating* | `creating::tests::a_crash_while_a_pool_is_created_leaves_no_pool_or_a_whole_one` | A pool's creation, its writes in any order; the power lost once | 1 fault, 2 | Power lost while creating; created, and the power lost after |

The explored pool (`model/world.rs`) has three log slots of two classes
of the same sizes, six chunks of two blocks, blocks of 4,096 bytes on a
disk whose sector is the block, two reads and four entry writes planned.
A reopening and its checks are not explored: they run as one outcome,
with a seeded chooser of their own (`model/drive.rs`).

### The deliberate bugs

Each bug is built into a library of its own, with `--cfg longshore_mutant`
and `--cfg longshore_mutant="<bug>"` (`BUILD.bazel`, `MUTANTS`), and its
test target runs `wal_model` on it with no filter: the tests that hold the
log to its contract are ignored there, and
`explored::bugs::the_bug_built_in_is_found_by_the_check_of_its_rule` runs
the bug's row of `BUGS` (`model/explored/bugs.rs`). It passes when the
exploration breaks the contract, the list of answers breaks it again on
replay, and what the check that failed in the replay said names a file of
`tests/model/` and the rule of the last column, the tag each check of the
model ends its message with; with `--nocapture` it prints the answers and
the message. Seven are found only by the broad assertion of W10 and of
holds at a reopening (`checks.rs`, `hold_allowed`), so W6 has no check
of its own. On a build with no bug,
`explored::bugs::each_bugs_exploration_keeps_the_contract_on_the_log_as_built`
runs every exploration of the table, so a bug's row is found by its bug
and not by a fault of the log as built.

| `longshore_mutant` | The bug | Found by | The rule asserted | The check that fails |
|---|---|---|---|---|
| `wal_flushed_past_durable` | `flushed` raised to what landed since the barrier took its target | *crashes* (2 ops, 1 departure) | `(C6)` | A reopened log's table entry: `flushed` at most its target, the target at most the last op appended (`checks.rs`, `table_entry_bounded`) |
| `wal_table_flushed_unsynced` | A table entry written with `flushed` at its target before any sync | *syncs* (3, 1) | `(W10)` | W10 and holds (`hold_allowed`) |
| `wal_sync_before_tables` | The barrier's sync submitted before its table writes completed | *crashes* (2, 1) | `(W10)` | W10 and holds (`hold_allowed`) |
| `wal_barrier_raises_truncated` | A barrier raises `flushed` of a log truncated under it | *flight* (3, 3) | `(W2)` | W2 after every step (`invariants.rs`, `check_step`) |
| `wal_walk_past_target` | A restart's walk goes on beyond the target | *flight* (3, 3) | `(W3, W4)` | The histories at a reopening (W3, W4) |
| `wal_tail_without_target` | Entries above `flushed` taken without arriving at the target's `sum` | *crashes* (2, 1) | `(W3, W4)` | The histories at a reopening (W3, W4) |
| `wal_missing_not_held` | A log with ops missing below `flushed` opens, held by nothing | *bits* (2) | `(W3)` | A log after a flip, not held, whole as it was closed (`bits.rs`, `flipped_slot`) |
| `wal_held_entry_rewritten` | A held log's entry written with its target changed | *holds* (2, 1) | `(C7)` | The second power loss's "same": every log found as the last opening reported it (`checks.rs`, `reopened_slot`) |
| `wal_repair_before_mark` | An open log's repair written before its mark is durable | *repair* (2, 1) | `(W10)` | W10 and holds (`hold_allowed`) |
| `wal_open_reports_unsynced` | An opening reports before it has written again and synced | *crashes* (2, 1) | `(W3, W4)` | The histories at a reopening (W3, W4) |
| `wal_truncate_in_flight` | A truncation takes effect with a write of the log in flight | *flight* (3, 3) | `(W10)` | W10 and holds (`hold_allowed`) |
| `wal_append_before_truncated` | Appends taken again before a truncation's barrier completed | *flight* (3, 3) | `(C7, C10)` | An append taken during a change (`ops.rs`, `append_spans`; C10) |
| `wal_dropped_chunk_free` | A dropped chunk free, and out of the quota, at once | *quota* (2, 1) | `(W10)` | W10 and holds (`hold_allowed`) |
| `wal_copy_by_lower_number` | The copy of a table block, and of a record, chosen by the lower number | *flight* (3, 3), which sets no record | `(W3, W4)` | The histories at a reopening (W3, W4) |
| `wal_record_of_another_log` | A record of another `born` taken for a log's own | *changes* (3, 2) | `(W3, W4)` | The histories at a reopening (W3, W4), by the record they allow |
| `wal_hold_lost_on_rewrite` | A held log's entry written without its mark | *bits* (2) | `(W12, C7)` | W12, a hold found again (`hold_allowed`) |
| `wal_held_takes_others_chunk` | A held log's chain not cut before a chunk another log owns | *stale* (2) | `(W10)` | W10 and holds (`hold_allowed`) |
| `wal_remove_before_record` | A removal does not wait for a write of the log's record | *changes* (3, 2) | `(C10)` | A log removed with its record's write in flight (`model.rs`, `Removed`; C10) |
| `wal_header_before_table` | The header written before the table and the records are synced | *creating* (2 departures) | `(C4)` | `WHOLE`, what a pool that opens must hold (`creating.rs`) |
| `wal_append_into_others_chunk` | The chunks a log is found with not taken for it at opening | *reopened* (3, 1) | `(W10)` | W10 and holds (`hold_allowed`) |
| `wal_target_past_in_flight` | A log's target moved past a write of it still in flight | *crashes* (3, 2) | `(W3, W4)` | The histories (W3): an entry reported flushed that the power loss did not keep |

No bug is found by *torn* or *three*. No campaign runs under a bug.

### What a campaign is

`campaigns::*` (`model/campaigns.rs`, `faults.rs`, `checks.rs`,
`invariants.rs`, `bits.rs`, `losses.rs`): two logs of one class in a pool of four
chunks of eight blocks, entries of 64 bytes to two blocks, a disk whose
sector is the pool's block (an eighth of it in `Sectors`). A step is one
of: add, append, truncate, trim, reset, remove, a turn, a settle, or the
campaign's own event, each drawn from the seed; one step in twenty of
those drawn sets the log's record, four bytes of a fill no record of
the slot has had lately (`model/ops.rs`), and every opening is held to
the model's rules for records, stated in `model/model.rs` from C6, C7,
C8, C11, W5 and W11. After every step the set is held to the model as
the explorations hold it (`invariants.rs`, `check_step`: each log one of
its histories, `flushed` the one reported and never above the end, the
record the one last reported durable), and after every close every
change, record and repair it accepted has reported (`losses.rs`,
`closed_reported`). No campaign asks a read outside the checks of a
reopening, repairs, or opens with `Policy::Alone`. A hold a reopening
finds is resolved at once, by a truncation at its prefix.

| Campaign (`WAL_MODEL` name) | Its own event, one step in forty |
|---|---|
| `clean` (`Clean`) | Close and open: no log may be held, nothing missing, both copies of everything read |
| `power_losses` (`Power`) | The power lost and the pool opened; one time in three lost again, and the pool must open the same |
| `failed_syncs` (`Syncs`) | As `Power`, and syncs made to fail 300,000 times in a million from some step until the next reopening |
| `flipped_bits` (`Bits`) | The pool closed, one bit of it flipped, anywhere, and opened: a log may be held only if the bit fell in its entries, as the open set reads them, or in its table block (`bits.rs`, `holdable_at`); held through two copies of that block, at the beginning the model has and with every op it reported flushed in its prefix or in the range its report names (W3). The opening writes the damaged copy again, so the next is held to no fault of the disk |
| `silent_faults` (`Silent`) | The next append's write lost, torn or misplaced and reported done; and, as often, the pool closed and opened and judged |
| `reported_errors` (`Errors`) | One of the next four operations after an append failed as the disk reports it: before or after it took effect, cut short, torn or lost; and power losses |
| `process_exits` (`Exits`) | The process ended with its writes kept, and the pool opened |
| `crashes_while_opening` (`Opening`) | The power lost, the pool opened for up to 23 turns, then the power lost again or the process ended, and the pool opened |
| `blocks_torn_within_themselves` (`Sectors`) | As `Power`, on a disk of 512-byte sectors. A log may be found held with its table block read from one copy only if a write of that block was not yet durable at the loss (`losses.rs`, `table_unsynced`), and a record read from one copy only if its write was in flight, and then it is the one last reported durable |

A campaign asserts what must hold of whatever happens; it does not
require that any case happens. `cover::the_campaigns_take_every_row_of_a_logs_life`
requires of all nine that a log is added, removed, cut and found again,
and of `Power`, `Bits`, `Silent`, `Opening` and `Sectors` that a log is
found held; of its tenth model, `repairs` (`model/repairs.rs`), that a
held log is repaired whole, which no campaign does; and of all of them
together that every row of a log's life is taken and no signal is left
unhandled. A run of `Silent` or `Errors` ends early, unjudged,
when its fault waits for an operation the run cannot name (`silently`,
`erring` in `model/faults.rs`). Each run says how it ended
(`campaigns::Ended`), and a campaign of any number of seeds fails if
more of its runs ended unjudged than its share allows, by more than four
(`unjudged_percent_most`, `SPARE`): 40 in a hundred for `Silent`, 30 for
`Errors`, none for the other seven, which every run ends judged. At the
default 40 seeds `Silent` has 25 judged, `Errors` 30, every other
campaign 40.
With 3,000 seeds: `Silent`
2,006 judged and 994 not, the median of those cut at step 193 of 400;
`Errors` 2,250 and 750, at step 210; every other campaign all 3,000.

## 2. The invariants W1 to W12

"The model" is `wal_model`'s: every campaign and every exploration
applies it. `model/main.rs` names W1 to W4, W7, W8 and W10 to W12 as its
own; W5, W6 and W9 are held elsewhere or only by their effects.

| | Held by | What about it no test reaches |
|---|---|---|
| **W1** ops without gaps, each parent its predecessor's `sum` | The model: an accepted append returns the op after the last, and the header the set sealed for it names that op and the log's identity, with the `sum` of the op before as its parent, or, first after a reset, the reset's (`ops.rs`, `append_spans`, `RESET_PARENT`), and after every step the log's beginning and end are those of a history (`invariants.rs`). Units: `logs_append::entries_are_appended_in_a_chain_and_flushed_by_one_barrier`, `logs_append::a_sealed_entry_is_taken_only_in_the_chain`, `logs_ops::a_reset_log_is_empty_and_continues_after_the_op_given` (the parent of the first entry after a reset), `logs_walk::a_voided_entry_is_not_taken_for_the_one_a_lost_write_left_out`, `logs_walk::the_entries_at_the_tables_two_ends_are_taken_only_with_its_sum_and_place`. `wal_open` checks the op of every entry of a reported prefix. Bugs: `wal_walk_past_target`, `wal_tail_without_target` | The parent is judged as each entry is sealed; a reopened log's entries are compared by their op, their log, their size and their body (`checks.rs`, `entry_span`), and their chain is left to the set's own walk. A `Format` other than `Plain` is in the unit tests alone: `format::a_format_of_the_users_is_appended_read_and_found_again` and `logs_ops::a_reset_takes_a_parent_as_wide_as_the_formats_sum` (`Wide`, a 256-byte header with sums of 128 bits); every campaign and exploration uses `Plain` |
| **W2** `flushed` rises by a barrier, falls by a truncation; never above an entry not durable | The model: `flushed` after every step, of every campaign and every exploration, is the one reported, and never above the end (`invariants.rs`, `check_step`); a `Flushed` for an op no history holds fails (`model.rs`); at every reopening the prefix is at least what was reported flushed (`checks.rs`, `history`), and the table entry it was found by keeps C6: `flushed` at most its target, the target at most the last op appended, and the newest copy's target at least what the model held flushed (`checks.rs`, `table_entry_bounded`). Units: `logs_append::entries_are_appended_in_a_chain_and_flushed_by_one_barrier`, `logs_barrier::one_sync_covers_every_log`, `logs_barrier::a_barrier_raises_nothing_for_a_log_truncated_under_it`, `logs_ops::a_truncation_waits_for_the_logs_writes_in_flight`, `logs_barrier::flushed_rises_while_a_later_write_is_in_flight`, `logs_barrier::a_record_landed_under_a_sync_waits_for_the_next`, `logs_events::nothing_is_reported_of_an_op_a_truncation_took_away`, `logs_ops::a_held_log_truncated_above_its_tables_flushed_is_flushed_to_its_end`, `logs_ops::r8_a_resolved_hold_with_a_prefix_above_flushed`. Explorations: all; *crashes*, *syncs*, *three* for durability. Bugs: `wal_flushed_past_durable`, `wal_table_flushed_unsynced`, `wal_sync_before_tables`, `wal_barrier_raises_truncated` | "Durable by the simulated disk's account" is not asked of the disk at the moment of a `Flushed`; it is judged at the next crash, so a `flushed` raised too early is seen only where a crash follows. With durable writes: one unit test, no campaign, no exploration. The lowering `Policy::Alone` makes: one unit test |
| **W3** after a power loss or an exit, every op reported flushed is in the prefix, or the log is held or its slot unreadable | The model, at every reopening (`checks.rs`): the log is one of the histories a crash may leave, with a prefix at least its `flushed`. Campaigns: all nine. Explorations: *crashes*, *holds*, *torn*, *quota*, *three*, and the end of every run. Units: `logs_open::what_was_reported_flushed_is_found_after_a_power_loss`, `logs_judge::a_flushed_entry_the_disk_lost_holds_its_log_across_restarts`, `logs_judge::a_damaged_tail_is_unjudged_and_held_for_a_log_with_peers`, `logs_judge::a_log_alone_ends_at_its_prefix_before_an_unjudged_tail`. Bugs: `wal_flushed_past_durable`, `wal_sync_before_tables`, `wal_open_reports_unsynced`, `wal_missing_not_held` | Where a log is held after damage (`bits.rs`, `flipped_slot`), the model asks that its prefix reads, that the damage fell on its entries or its table block, and, with its table block read from two copies and no chunk named twice, that each op it reported flushed outside the prefix lies in the missing or the unjudged range the report names. After silent faults any log may be held: the model does not follow a misplaced write to the log it fell on. The clause for `Policy::Alone` rests on one unit test |
| **W4** a reopened log holds exactly what was appended and not cut away | The model: every op of the prefix is read and compared with what was appended (`checks.rs`, `reads_as`), each read one run of blocks inside a chunk of the pool's layout as the model states it (C4; `world.rs`, `Layout`), its header that of the op and the log asked for, and its body whole (`checks.rs`, `entry_span`); a read the model asks of an open log returns the body appended and nothing else (`acts.rs`, `read_reported`); a held log's prefix reads, each entry one that was appended to the slot with that op (`bits.rs`, `adopt`). Units: `logs_walk::nothing_beyond_a_truncation_returns_whatever_is_appended_since`, `logs_ops::trims_resets_and_removals_hold_across_a_restart`, `logs_ops::a_crash_before_a_truncations_barrier_leaves_the_log_as_it_was`, `logs_walk::no_read_of_the_walk_reaches_beyond_the_targets_place`, `logs_walk::r11_nothing_beyond_the_target_is_read`. `wal_open`. Bugs: `wal_walk_past_target`, `wal_tail_without_target`, `wal_truncate_in_flight`, `wal_append_before_truncated` | For a held log the model accepts any entry ever appended to the slot with that op, one truncated away since among them; the contract allows that of a held log's prefix (C7), so it is no gap of the check, but nothing tests the case by name |
| **W5** a table block or record read after a power loss was written whole | `property table::a_table_block_reads_back_at_its_place_and_a_flipped_bit_is_seen`, `property record::a_record_reads_back_with_its_area_and_a_flipped_bit_is_seen`; `campaigns::blocks_torn_within_themselves`; *three*; *creating*; `wal_copy_by_lower_number` for the table. Its second half (the last whose barrier completed, or a later one) is the model's histories | Records across a crash: `logs_area::*` (once `records`) (a power loss before a record's write lands, after it lands and before the sync, after the sync, on disks of whole and of torn blocks; a process's exit at each; a failed sync, then a close or a power loss), and every campaign, which sets records and holds each opening to the rules of `model/model.rs`. *changes*, the one exploration that sets records, has them under a power loss or a process's exit, once, anywhere; no exploration has a record under a disk fault. The record half of `wal_copy_by_lower_number` is not shown live: *flight* sets no record |
| **W6** no append or repair writes into another log's chunk, or over an entry the log or its table entry holds | Only by its effects: an entry written over reads back wrong, or holds its log, at a later check of the model. Explorations: *quota*, *stale*, *reopened*, *flight*. Units: `logs_repair::a_repair_that_would_end_beyond_its_chunks_used_blocks_is_refused`, `logs_repair::a_repair_that_would_end_beyond_the_targets_place_is_refused`, `logs_judge::the_chunks_after_a_held_logs_cut_are_no_logs_and_not_free`, `logs_append::a_log_at_its_quota_is_full_until_it_trims`; what keeps a chunk from being taken while a write or a table entry still gives it to its log: `logs_ops::a_reset_waits_for_the_logs_writes_in_flight`, `logs_ops::a_removal_reports_the_write_it_waited_for_as_landed`, `logs_barrier::a_chunk_dropped_under_a_barrier_is_freed_by_the_next`, `logs_repair::a_repair_at_the_target_that_would_end_elsewhere_is_refused`. Bugs: `wal_append_into_others_chunk`, `wal_held_takes_others_chunk`, `wal_dropped_chunk_free`, `wal_truncate_in_flight` | No test watches where the set writes against who owns the chunk. A write into another log's chunk that nothing reads afterwards passes |
| **W7** every accepted operation reports exactly once; refusals typed, no hold leaked | The model: an event no accepted operation accounts for, a second one, or one under another log's handle fails (`model.rs`, `run.rs`); with nothing in flight every change, record and repair has reported (`invariants.rs`, `settled`), and so after every close, but a record's write a poisoning dropped (`losses.rs`, `closed_reported`); a read reports as asked (`acts.rs`, explorations only). Units: `logs_ops::a_change_waits_for_the_last_ones_event_to_be_taken`, `logs_events::a_removed_logs_events_are_its_own`, `logs_events::events_not_pulled_are_kept_across_a_close`, `logs_events::nothing_is_reported_of_an_op_a_truncation_took_away`, `logs_route::a_close_completes_what_is_in_flight_and_then_reports`, `logs_repair::r6a_a_close_after_a_held_logs_repair`, `logs_repair::r6b_a_close_after_an_open_logs_repair`, `logs_events::r13_failed_opens_not_pulled`. `check::refusals` | "Leaks no hold": no test asserts the holds on an extent after a refusal. A leak would leave the campaigns with no extent to append from, and they would go on, appending nothing, and pass. `Landed` is ignored by the model; two unit tests look at it. The model does not count the `Dropped` of a poisoned set against what was in flight; `logs_route::a_failed_sync_poisons_every_log` asserts one a log. `BadPath` is asserted by `logs_make::a_path_is_neither_empty_nor_longer_than_the_set_keeps` and under the guard by `wal_alloc`, `Extent` by `logs_append::a_buffer_given_back_is_refused_as_an_extent` |
| **W8** a poisoned set reports nothing flushed | The model: a `Flushed` after `Poisoned` fails, and so does a `Dropped` without it (`run.rs`). `logs_route::a_failed_sync_poisons_every_log`; `campaigns::failed_syncs`, `campaigns::reported_errors`; *syncs*, *torn*, *repair* | A poisoned set is closed at once by every campaign and exploration; see the set's table in section 3 for what is asked of one |
| **W9** nothing allocated after build | `wal_alloc`: `nothing_is_allocated_after_build`, `nothing_is_allocated_by_a_hold_and_its_repair`, `nothing_is_allocated_by_failures_refusals_and_a_poisoned_set` (an opening that fails, refusals, events left over many turns, a failed sync and the poisoning, a poisoned set's read and close), on the simulator | Not under the guard: a process's exit, a chunk named twice, an unreadable slot, damage to a table block or record, a repair of an open log. Not on the portable backend or the ring: `wal_contract` and `wal_uring` install no guard, and `check.rs` itself allocates |
| **W10** no loss reported that did not happen | The model (`checks.rs`, `hold_allowed`): after a clean close, and after a second power loss with nothing done between, no log is held, nothing is missing, the table block and the record were read from two copies and no slot is unreadable; after a crash a log may be held only for an unjudged tail; on a disk of small sectors, a table block or a record is read from one copy only if a write of it was not yet durable at the power loss. `campaigns::clean` and every campaign's reopenings; *flight*, *changes*, *reopened*. Units: `logs_open::a_closed_pool_opens_with_every_log_whole`, `logs_walk::an_intact_tail_is_taken_and_confirmed`, `logs_open::one_read_taken_from_elsewhere_costs_an_opening_nothing`, `logs_open::r2_one_failed_read_of_a_table_copy_holds_the_logs` | The model allows an unjudged tail after any power loss, exit or failed sync since the pool was last opened. W10 allows it only if that fell between the write of the log's newest table entry and the end of that barrier: the narrower condition is not checked. No deliberate bug reports a loss that did not happen |
| **W11** with silent faults, W3, W4 and W6 hold, the pool opens, nothing unverified is returned | `campaigns::silent_faults`: entry writes lost, torn or misplaced and reported done, several a run; `campaigns::flipped_bits`. Units: `logs_walk::a_voided_entry_is_not_taken_for_the_one_a_lost_write_left_out`, `logs_read::a_read_taken_from_elsewhere_is_never_another_entry`, `logs_open::one_read_taken_from_elsewhere_costs_an_opening_nothing`, `logs_area::r7_no_record_copy_and_a_stale_area`. Explorations: *bits*, *stale*. `wal_open`. Bugs: `wal_missing_not_held`, `wal_hold_lost_on_rewrite` | The silent faults fall only on entry writes of an open log with no change in flight, on a disk whose sector is the block, with no power loss, exit or failed sync in the same run. Both copies lost, by a plain `cargo test`: `logs_open::a_pool_that_lost_both_copies_of_its_header_is_no_pool`, `logs_copies::a_table_block_lost_in_both_copies_leaves_its_slots_unreadable`, `logs_copies::a_record_lost_in_both_copies_is_reported_until_one_is_set` (two openings with none, then both copies written by the record set, C8); one copy of each written again by the opening that finds it, `copies::a_*_copy_damaged_*`. In the campaign, both copies of the header are asserted if they happen, and they do not in the 40 default seeds. No exploration has a silent fault; no bug is shown by the campaign |
| **W12** a hold ends only by its user | The model, where holds are left to the run (*holds*, *bits*, *stale*): a log once held is held again, with a prefix no lower, until truncated, reset or removed; held only for missing or unjudged ops and found whole to its target, through two copies of its table block and no chunk named twice, it opens (C7; `checks.rs`, `hold_allowed`). Units: `logs_judge::a_log_marked_short_and_found_whole_opens`, `logs_judge::a_flushed_entry_the_disk_lost_holds_its_log_across_restarts`, `logs_barrier::a_hold_for_a_table_block_survives_the_blocks_rewriting`, `logs_settle::a_marked_logs_table_block_is_written_over_a_copy_lost_since`, `logs_judge::a_log_alone_with_ops_missing_stays_held`, `logs_judge::a_log_found_held_again_keeps_the_lower_prefix_of_its_mark`, `logs_repair::the_last_repair_of_a_log_held_for_its_table_block_too_leaves_it_held`, `logs_judge::r3b_the_next_opening_after_a_conflict`. Bugs: `wal_hold_lost_on_rewrite`, `wal_held_entry_rewritten` | The campaigns resolve every hold at once and never see one twice. A hold across a power loss, a process's exit or a failed sync, kept until its user ends it, is *held*'s (one of each, once, anywhere); among the unit tests `logs_repair::tb_a_repair_and_a_failed_sync` is the one with a hold and a failed sync. The model keeps whether a hold is for a short prefix alone; it does not compare the set of reasons from one opening to the next |

## 3. The contract's tables, row by row

"Campaigns only" or "explorations only" means that no test names the
row: it is met, or may be met, inside those runs, and held by the model's
general checks.

### The set

| State | Row | Tests |
|---|---|---|
| Empty | accepts `create`, `open` | `logs_make::a_pool_is_created_and_closed`; every test that opens. Anything else is `NotOpen`: `close` in the same test and in `logs_make::power_lost_while_creating_leaves_an_empty_set`; an append in `check::refusals` |
| Making | accepts nothing | A second `create`: `logs_make::a_pool_is_created_and_closed`. No other call is tried while a pool is made |
| Making | the last step done → Ready | `logs_make::a_pool_is_created_and_closed`, `logs_make::the_table_and_the_records_are_synced_before_the_header_is_written` (the order of every write and sync of the pool file); *creating* |
| Making | a step failed → Empty, `Failed`, the file closed | `logs_make::a_pool_is_not_created_over_a_file` (the open fails), `logs_make::a_pool_the_disk_has_no_room_for_is_not_created` (the reservation fails). A failed write, sync or directory sync while creating: no test |
| Opening | accepts nothing | No test calls the set while it opens. `logs_events::r13_failed_opens_not_pulled` is the nearest: an `open` is `Busy` while the `Failed` of the last is not taken |
| Opening | → Ready, `Opened` a log and then `Ready` | Every reopening |
| Opening | no readable header → Empty, `Failed` | `logs_make::a_pool_the_disk_has_no_room_for_is_not_created` (`NotAPool`); `logs_open::a_file_that_is_no_pool_is_refused` (a creation cut short by the process's end, before its header); `logs_open::a_pool_that_lost_both_copies_of_its_header_is_no_pool`; a path that does not exist, `logs_open::a_path_with_no_file_is_refused` (`File(NotFound)`); *creating*; `campaigns::silent_faults` where both copies are written over. A header of another plan or format (`WalError::Mismatch`): `logs_open::a_pool_of_another_plan_or_format_is_a_mismatch`, an `open` of each; the codec in `property disk::a_pool_header_is_its_plans_and_its_formats_alone` |
| Opening | a write or the sync failed → Empty, `Failed` | The sync after the writing again, `logs_settle::r5_a_failed_sync_after_openings_writing_again_fails_it`; the sync of opening's barrier, `logs_open::r5b_a_failed_barrier_sync_while_opening_fails_it_and_poisons_nothing`: each `Failed` alone, and the next opening finds the log. A failed write while opening: no test |
| Ready | accepts everything | The unit tests of `log`, `change`, `events` |
| Ready | `close` → Closing | `logs_route::a_close_completes_what_is_in_flight_and_then_reports` |
| Ready | a poisoning failure → Poisoned | `logs_route::a_failed_sync_poisons_every_log`; `campaigns::failed_syncs`, `campaigns::reported_errors`; *syncs*, *torn*, *repair* |
| Poisoned | accepts `close` alone | `logs_route::a_failed_sync_poisons_every_log`: an append is `Poisoned`, `close` is taken. `logs_route::a_poisoned_set_refuses_every_call_but_close_and_read`: every other call is refused, a read is still taken; `logs_route::a_poisoned_set_whose_process_ends_is_empty_and_opens_again`: `lost` from it. The campaigns and explorations close it at once |
| Poisoned | `close` → Closing | The same test; every campaign and exploration that poisons |
| Closing | accepts nothing | An append is `NotOpen`: `logs_route::a_close_completes_what_is_in_flight_and_then_reports`. No other call is tried |
| Closing | → Empty, `Closed` | The same; `logs_events::events_not_pulled_are_kept_across_a_close`; `logs_repair::r6a_a_close_after_a_held_logs_repair`, `logs_repair::r6b_a_close_after_an_open_logs_repair`, `logs_ops::r8_a_resolved_hold_with_a_prefix_above_flushed` (a close confirms) |
| any | `lost` → Empty, nothing reported, every hold released, nothing allocated | From Ready: every test with a power loss. From Making: `logs_make::power_lost_while_creating_leaves_an_empty_set`; *creating*. From Opening: `campaigns::crashes_while_opening`. Under the guard: `wal_alloc`. From Poisoned or Closing: no test |

### A log slot

| State | Row | Tests |
|---|---|---|
| Free | accepts `add` | Every test. `Full` with no free slot, `Range` for a class there is not or an identity twice: `logs_ops::a_log_is_removed_and_its_slot_and_identity_taken_again`, `check::refusals` |
| Free (a slot reported unreadable) | accepts `add` | `logs_area::r1_a_log_added_to_an_unreadable_slot_has_an_empty_record`; `logs_copies::barriers_go_on_above_a_records_born` (both copies of the table lost, logs added and removed until one is born at the earlier log's record's `born`: its record is empty) |
| Adding | accepts nothing | Campaigns and explorations only: an append to a log being added must not be taken (`ops.rs`, `append_spans`). No test asserts the refusal's kind |
| Adding | its entry's barrier done → Open, `Added` | Every test |
| Open | accepts appends, reads, `set_record`, `truncate`, `trim`, `reset`, `remove` | `logs_append::*`, `logs_barrier::*` (once `log`), `logs_area::*`, `logs_barrier::*`, `logs_ops::*`, `logs_read::*`, `logs_route::*` (once `change`); `check::a_log_keeps_what_it_is_given`. `append_sealed` refused, `logs_append::a_sealed_entry_is_taken_only_in_the_chain` and `logs_append::a_sealed_entry_that_does_not_chain_is_refused`; taken, `logs_append::a_sealed_entry_that_chains_is_appended_as_it_is` and `logs_append::a_new_logs_first_sealed_entry_is_op_1_with_parent_0` |
| Open | a removal's barrier done → Free, `Removed` | `logs_ops::a_log_is_removed_and_its_slot_and_identity_taken_again`, `logs_events::a_removed_logs_events_are_its_own`, `logs_ops::trims_resets_and_removals_hold_across_a_restart`; *changes*, *holds*. Only once the log's entry writes in flight have completed: `logs_ops::a_removal_reports_the_write_it_waited_for_as_landed` (a reset: `logs_ops::a_reset_waits_for_the_logs_writes_in_flight`) |
| Held | accepts reads | Through the prefix: every repair test reads the entry before the lost one; the model reads every held prefix. Beyond the prefix, `Range`: no test |
| Held | accepts `set_record` | No test |
| Held | accepts `repair` | `logs_repair::a_held_log_is_repaired_and_the_walk_goes_on_over_what_is_intact`, `logs_repair::an_entry_that_cannot_be_the_lost_one_is_refused_at_the_tables_end`, `logs_judge::*`, `logs_repair::*` (once `marks`), `logs_walk::a_repair_writes_again_what_its_walk_takes`, `logs_repair::ta_repairs_above_flushed`, `logs_repair::a_repair_at_the_target_that_would_end_elsewhere_is_refused` (the right `sum` at the wrong place, refused); *holds*, *stale* |
| Held | accepts `truncate` at or below the prefix; `Range` above | `logs_judge::a_flushed_entry_the_disk_lost_holds_its_log_across_restarts`; every held log of a campaign |
| Held | accepts `reset` at or above the target | `logs_judge::r12_chunks_after_a_claimers_cut_are_free`, `logs_ops::a_held_log_is_reset_only_from_its_target_and_not_trimmed`, which also asserts `Range` below the target, at and above the prefix |
| Held | accepts `remove` | `logs_ops::a_log_added_where_a_held_log_was_removed_bears_no_mark_of_it`, `logs_ops::the_entry_of_a_slot_whose_held_log_was_removed_is_all_zero`; *holds*, *bits*, *stale* |
| Held | refuses appends with `Held` | `logs_judge::a_flushed_entry_the_disk_lost_holds_its_log_across_restarts`, `logs_barrier::a_hold_for_a_table_block_survives_the_blocks_rewriting`, `logs_judge::a_log_alone_with_ops_missing_stays_held`, `logs_judge::two_logs_found_with_one_identity_are_both_held`, `logs_repair::the_last_repair_of_a_log_held_for_its_table_block_too_leaves_it_held` |
| Held | refuses `trim` | `logs_ops::a_held_log_is_reset_only_from_its_target_and_not_trimmed` (`Held`, for a `through` within its beginning and its table's `flushed`) |
| Held | a repair whose prefix reaches the target → Open | `logs_repair::a_held_log_is_repaired_and_the_walk_goes_on_over_what_is_intact`, `logs_repair::a_repair_holds_across_a_power_loss`; *holds*. Not for a log held for its table block too: `logs_repair::the_last_repair_of_a_log_held_for_its_table_block_too_leaves_it_held` |
| Held | a truncation → Open | `logs_judge::a_flushed_entry_the_disk_lost_holds_its_log_across_restarts`, `logs_ops::a_held_log_truncated_above_its_tables_flushed_is_flushed_to_its_end`, `logs_ops::r14_a_resolved_hold_refuses_appends_with_window`; every campaign |
| Held | a reset → Open | `logs_judge::r12_chunks_after_a_claimers_cut_are_free` (the log takes an append after it) |
| Held | a removal → Free | As "accepts `remove`" |
| A change in flight | takes reads and `set_record` | `set_record` during a trim: `logs_route::a_close_completes_what_is_in_flight_and_then_reports`. A read asked while a change is in flight: no test (a read in flight when a truncation is asked: `logs_read::a_read_of_an_entry_its_log_dropped_meanwhile_is_gone`) |
| A change in flight | takes appends during a `trim` | `logs_append::a_log_at_its_quota_is_full_until_it_trims` (refused with `Full`, not `Busy`); *crashes*, *quota*, *reopened*; campaigns |
| A change in flight | takes appends during the repair of an open log | `logs_repair::a_corrupt_entry_of_an_open_log_is_repaired_in_place`; *repair* |
| A change in flight | every other call `Busy` | An append during a truncation: `logs_ops::a_truncated_log_ends_there_and_takes_appends_at_its_new_end`; *flight* must reach it. A second `set_record`: `logs_area::a_record_is_durable_by_a_barrier_and_reads_back`. A second change (`truncate`, `trim`, `reset`, `remove`) while one is in flight: campaigns only, which fail if the set takes it; no test asserts `Busy` |
| A `remove` in flight | takes reads alone | `set_record` is `Busy`: `logs_events::a_removed_logs_events_are_its_own`. An append: explorations only. A read during a removal: no test |

### A chunk

| State | Row | Tests |
|---|---|---|
| Free | taken by a log's append → Owned | `logs_append::entries_are_appended_in_a_chain_and_flushed_by_one_barrier` (seven of eight free) |
| Owned | dropped by a trim → Dropped | `logs_append::a_log_at_its_quota_is_full_until_it_trims`, `logs_judge::the_chunks_after_a_held_logs_cut_are_no_logs_and_not_free`; *quota* |
| Owned | dropped by a truncation, a reset, a removal → Dropped | Campaigns and explorations only (*flight*, *changes*, *holds*). No test asserts the count of free chunks after one of the three |
| Kept | cut from a held log's chain, and no other log's | `logs_judge::the_chunks_after_a_held_logs_cut_are_no_logs_and_not_free`; *stale*; `wal_held_takes_others_chunk` |
| Kept | the set opened again → free or owned | `logs_judge::r3b_the_next_opening_after_a_conflict`: reopened, each log appends into a chunk the other does not own, and the next opening finds both whole. `logs_judge::r12_chunks_after_a_claimers_cut_are_free` counts the free chunks while a cut's chunks are kept |
| Dropped | still its log's, and in its quota, until the barrier completes → Free | `logs_append::a_log_at_its_quota_is_full_until_it_trims`; `logs_barrier::a_chunk_dropped_under_a_barrier_is_freed_by_the_next` (not by the barrier in flight when it was dropped); *quota*; `wal_dropped_chunk_free` |

### An entry of the index

| State | Row | Tests |
|---|---|---|
| Written | the write completes → Landed | `logs_append::entries_are_appended_in_a_chain_and_flushed_by_one_barrier` (`Landed`). A read of an entry not yet landed is `Busy`: `logs_read::an_entry_reads_back_verified_and_a_flipped_bit_is_reported` |
| Written | the write fails → the set Poisoned | `campaigns::reported_errors`; *torn*. No unit test |
| Landed | a barrier whose target reached it completes → Flushed | `logs_append::entries_are_appended_in_a_chain_and_flushed_by_one_barrier`, `logs_barrier::one_sync_covers_every_log` |
| Flushed | trimmed, truncated or reset away | `logs_ops::a_truncated_log_ends_there_and_takes_appends_at_its_new_end`, `logs_ops::a_log_trimmed_through_its_last_op_goes_on_in_a_new_chunk`, `logs_ops::a_reset_log_is_empty_and_continues_after_the_op_given`, `logs_read::a_read_of_an_entry_its_log_dropped_meanwhile_is_gone` |

### What the set does with each outcome of `Files`

| Operation of the set | `Files` outcome | Tests |
|---|---|---|
| Any call | `Full` → `Busy`, or the set's own step tried again | The set's own step tried again: `logs_barrier::*`, `logs_make::*`, `logs_route::*`, `wal_config::*` (once `room`), a backend with room for no more, then for one operation a turn, and every bound the plan names in flight at once. A call of its user's refused `Busy` for it: no test. A walk's write again of what it took, a record's second copy and a copy read once more at opening wait and are tried again too, but cannot meet `Full`: each is submitted as the set routes the completion of the operation it follows, whose slot the file set freed as it gave that event |
| Any call | another refusal → `Unaligned`, `TooLarge`, `BadPath`, `Extent` | `Unaligned` and `TooLarge` are asserted where the set refuses by its own checks: `logs_append::spans_that_are_no_entry_are_refused`, `check::refusals`. `BadPath`: `logs_make::a_path_is_neither_empty_nor_longer_than_the_set_keeps`, and under the guard by `wal_alloc`; `Extent`: `logs_append::a_buffer_given_back_is_refused_as_an_extent` |
| Entry write | done whole → Landed, a barrier due | Every append |
| Entry, record, repair or table write | any error → Poisoned | An entry write and a table write: `campaigns::reported_errors`, by no test's name; a traced run of its 40 seeds had 43 entry writes and 83 table writes fail, each poisoning. *torn* for a torn entry write. A record write, a repair's write: no test |
| Entry, record, repair or table write | done short → Poisoned | No test. `campaigns::reported_errors` places `ShortWrite`, and in the traced run none of the 38 that fell on a write poisoned the set: a block is the disk's sector there, so a one-block write is not cut, and `Files` goes on with the rest of a two-block one |
| Barrier's sync | done → `flushed` rises, changes take effect, records and repairs durable | `logs_append::*`, `logs_barrier::*` (once `log`), `logs_area::a_record_is_durable_by_a_barrier_and_reads_back`, `logs_barrier::*`, `logs_ops::*`, `logs_repair::*` (once `repair`); `logs_barrier::flushed_rises_while_a_later_write_is_in_flight`; a record whose write landed while the sync was in flight is not covered by it, `logs_barrier::a_record_landed_under_a_sync_waits_for_the_next` |
| Barrier's sync | any error → Poisoned | `logs_route::a_failed_sync_poisons_every_log`, `logs_repair::tb_a_repair_and_a_failed_sync`, `logs_area::a_record_under_a_failed_sync_poisons_the_set_and_is_found_whole`; `campaigns::failed_syncs`, `campaigns::reported_errors`; *syncs*, *repair* |
| Read of an entry | done whole and it verifies → `Read` with its length | `logs_read::an_entry_reads_back_verified_and_a_flipped_bit_is_reported`; `check::a_log_keeps_what_it_is_given` |
| Read of an entry | done, does not verify → `Corrupt { op }` | The same unit test; `logs_repair::a_corrupt_entry_of_an_open_log_is_repaired_in_place`; `logs_read::a_read_taken_from_elsewhere_is_never_another_entry` |
| Read of an entry | done, its log dropped it → `Gone` | `logs_read::a_read_of_an_entry_its_log_dropped_meanwhile_is_gone`; `logs_read::a_read_of_an_op_truncated_and_appended_again_meanwhile_is_gone` (an op cut and appended again under the read); *reopened* accepts it |
| Read of an entry | any error → `Read` with the error, nothing poisoned | `logs_walk::r9_an_unreadable_block_takes_the_entry_before_it_too` (the next read is taken); `logs_walk::a_block_beyond_an_entry_does_not_take_the_entry_with_it` |
| Read of an entry | short (the file ended) | No test: no test shortens the pool file |
| Read while opening | error → the bytes do not verify, the place read once more | One read failing once: `logs_open::r2_one_failed_read_of_a_table_copy_holds_the_logs`, `logs_settle::r4b_a_failed_read_in_the_write_again_pass_fails_opening`. A block of an entry that stays unreadable: `logs_walk::a_block_beyond_an_entry_does_not_take_the_entry_with_it`, `logs_walk::r9_an_unreadable_block_takes_the_entry_before_it_too`. A copy of the header, of a table block or of a record that stays unreadable: no test (damaged by a flipped bit: section 4, and `logs_copies::*`, `logs_open::*`, `logs_settle::*` (once `copies`)) |
| Read while opening | no header copy readable → `Failed`, the pool closed, the set Empty | See the set's table. By read errors on both copies: no test |
| Write or sync while opening | any error → `Failed` | The sync after the writing again, `logs_settle::r5_a_failed_sync_after_openings_writing_again_fails_it`; the barrier's, `logs_open::r5b_a_failed_barrier_sync_while_opening_fails_it_and_poisons_nothing`. A write: no test |
| A step of creating | any error → `Failed`, the file left | The open and the reservation only: see the set's table |
| The pool's close | any outcome → `Closed` | A close that succeeds, everywhere. One that fails: no test |

### Bounds

| Bound | Tests |
|---|---|
| Free chunks → `Full` | No test; the contract says it is not reachable while quotas fit the pool |
| A log's chunk quota → `Full`, until a trim's barrier | `logs_append::a_log_at_its_quota_is_full_until_it_trims`; *quota* must reach a full log |
| A log's entries quota → `Full`, until a trim | `logs_append::a_log_at_its_entries_quota_is_full_until_it_trims`: quotas of 1 and 4 entries, the chunk with room left, nothing submitted |
| A log's window → `Window`, until a `Flushed` | `logs_append::an_append_is_refused_beyond_the_window_and_taken_after_a_flush` (exactly at it, and one entry beyond), `logs_append::the_window_counts_the_dead_space_a_chunks_end_leaves`, `check::refusals`, `logs_ops::r14_a_resolved_hold_refuses_appends_with_window` |
| Entry writes in flight (`with_writes`) → `Busy` | `logs_append::entry_writes_in_flight_are_at_most_those_planned` (two planned, over two logs), `wal_config::everything_the_plan_names_is_in_flight_at_once` |
| `Files` operation slots → `Busy` | No test |
| Reads in flight (`with_reads`) → `Busy` | `logs_read::a_read_is_refused_while_as_many_wait_to_be_told`: four reads done and their events not taken, the fifth refused. As many in flight at once: no test |
| Reads: opening walks as many logs at once | Three logs with two reads planned: the explorations with three logs (*bits*, *stale*, *quota*, *three*). No test asserts how many walks run at once |
| Record's user area → `TooLarge` | `logs_area::a_record_takes_an_area_from_empty_to_what_a_block_leaves` (0, 1, 4,047 and 4,048 bytes taken; 4,049 refused), `logs_area::a_record_of_the_whole_area_is_kept_across_a_close`, `logs_area::a_record_is_durable_by_a_barrier_and_reads_back`, `property record::a_record_takes_no_area_larger_than_its_block_leaves` |
| Ops at `u64::MAX` → `Full` | `logs_ops::the_last_op_is_never_the_highest_number`, `property entry::an_entry_with_ops_at_the_edge_is_parsed_without_a_panic`, `property entry::an_entry_with_an_op_no_append_makes_is_no_entry` |
| Barrier numbers | No test; not reached |

### The plan (C2)

| Row | Tests |
|---|---|
| What is planned: the file set, the buffers, the pool's size | `wal_config::the_plan_adds_the_sets_own_buffers_and_file`, `logs_route::a_completion_outside_the_sets_range_of_tokens_is_not_its_own`, `property wal_config::the_plan_refuses_or_plans_what_c2_says` |
| Sizes that are not whole blocks; a block size not the pool's | `wal_config::sizes_off_a_block_are_refused`, the property |
| `entry_max` against a buffer and a chunk | `wal_config::an_entry_must_fit_a_buffer_and_a_chunk`, the property |
| The window at least two largest entries | `wal_config::a_window_holds_dead_space_and_an_entry`, the property |
| Quotas within the pool, each at least 2 | `wal_config::quotas_fit_the_pool`, the property |
| A table entry within a block | `wal_config::a_logs_entry_in_the_table_fits_one_block`, the property |
| No class, more than four, a class of no logs or no entries | `wal_config::classes_are_one_to_four_and_not_empty`, the property |
| Durable writes on macOS | No test: the tests build with the `sim` feature, which lifts the refusal |
| Counts and tokens that overflow | `ConfigError::Tokens`: `wal_config::counts_of_the_sets_own_that_overflow_are_refused`, `wal_config::buffers_a_u32_cannot_name_are_refused`, `wal_config::what_the_file_set_refuses_is_passed_on`. Counts of zero: `wal_config::counts_are_not_zero` |
| `Logs::new` with too few free buffers, or a format whose header is empty or wider than a block | `ConfigError::Extents`: `logs::a_set_is_not_built_from_fewer_buffers_than_it_takes`. `ConfigError::Format`: `logs::a_header_is_at_least_a_byte_and_at_most_a_block`, `logs::a_header_fits_the_largest_entry_of_every_class`, `logs::a_checksum_is_of_one_to_128_bits` |

### The layouts

Each block of the pool as written and read back, over blocks of 512,
4,096 and 8,192 bytes: `property record::a_record_reads_back_with_its_area_and_a_flipped_bit_is_seen`,
`a_table_block_reads_back_at_its_place_and_a_flipped_bit_is_seen`,
`a_logs_entry_reads_back_with_its_chain`, `an_entry_out_of_its_bounds_is_not_taken`
(eleven ways out of bounds), `an_empty_slots_entry_holds_no_log`,
`a_pool_header_is_its_plans_and_its_formats_alone`,
`arbitrary_bytes_are_parsed_without_a_panic`; `wal_blocks`. They test the
codecs against themselves. The byte offsets of *Layouts* are met by the
unit tests that flip or forge a named field: the mark and its prefix
(`logs_judge::*`, `logs_repair::*` (once `marks`), through `probe::mark_written`), `F`'s and `t`'s `sum` and
place (`logs_walk::the_entries_at_the_tables_two_ends_are_taken_only_with_its_sum_and_place`),
a free slot all zero (`logs_ops::the_entry_of_a_slot_whose_held_log_was_removed_is_all_zero`),
`Plain`'s parent (`logs_ops::a_reset_log_is_empty_and_continues_after_the_op_given`),
the beginning's op (`logs_copies::a_table_copy_with_an_entry_out_of_bounds_does_not_verify`:
made 0 in a copy whose checksum still holds, that copy does not verify,
and the log is held through the other, C7), `t`'s place
(`logs_repair::a_repair_at_the_target_that_would_end_elsewhere_is_refused`),
a record's `born` (`logs_copies::barriers_go_on_above_a_records_born`).
No test compares a whole block with the layout tables, magic and
version included.

## 4. Disk and process faults

The last column names deliberate bugs found by an exploration that has
the row's fault in it. As section 1 says, such a bug shows that the
model's checks are live in that scenario, not that one check is.

| Fault | Unit test | Seeded campaign | Exploration | Deliberate bug |
|---|---|---|---|---|
| Power loss with writes no sync covered | `logs_open::what_was_reported_flushed_is_found_after_a_power_loss`, `logs_ops::a_crash_before_a_truncations_barrier_leaves_the_log_as_it_was`, `logs_walk::an_intact_tail_is_taken_and_confirmed`, `logs_ops::trims_resets_and_removals_hold_across_a_restart`, `logs_repair::a_repair_holds_across_a_power_loss`, `logs_barrier::durable_writes_need_no_sync_and_leave_no_tail_unjudged`, `logs_walk::r11_nothing_beyond_the_target_is_read` | `power_losses`; also in `failed_syncs`, `reported_errors`, `crashes_while_opening`, `blocks_torn_within_themselves` | *crashes*, *holds*, *torn*, *quota*, *three*, *creating* | `wal_flushed_past_durable`, `wal_sync_before_tables`, `wal_tail_without_target`, `wal_open_reports_unsynced`, `wal_held_entry_rewritten`, `wal_dropped_chunk_free`, `wal_header_before_table` |
| A write torn across blocks, reported | None | `reported_errors` (`TornReported`; it tears a two-block entry, and loses a one-block write whole) | *torn* | None |
| A write torn across blocks by a power loss | None arranged | `power_losses` and the others with power losses (entries of two blocks) | *torn* | None |
| A block torn within itself (sectors smaller than the block) | None arranged. The unit tests' disk has 512-byte sectors, so a power loss there can tear a block, but no unit test is written to make one or asserts on one | `blocks_torn_within_themselves`, with power losses only | None: the explored disk's sector is the block | None |
| A failed sync | `logs_route::a_failed_sync_poisons_every_log`, `logs_repair::tb_a_repair_and_a_failed_sync`, `logs_area::a_record_under_a_failed_sync_poisons_the_set_and_is_found_whole`; while opening, `logs_settle::r5_…` and `logs_open::r5b_…` | `failed_syncs`; `reported_errors` where the fault falls on a sync | *syncs*, *repair* | `wal_table_flushed_unsynced`, `wal_repair_before_mark` |
| An operation reported failed before it took effect | Reads and one sync while opening: `logs_open::r2_…`, `logs_copies::r2b_…`, `logs_settle::r4b_…`, `logs_open::r5b_…`. A write: none | `reported_errors` (`Fail`, on an entry write, a table write or a sync) | None | None |
| … after it took effect | None | `reported_errors` (`FailAfter`) | None | None |
| … cut short | None | `reported_errors` (`ShortWrite`), where it never reaches the set: section 3 | None | None |
| … lost | None | `reported_errors` (`LostReported`) | None | None |
| A bit flipped on the medium, the pool closed | An entry: `logs_judge::a_flushed_entry_the_disk_lost_holds_its_log_across_restarts`, `logs_barrier::*`, `logs_ops::*`, `logs_repair::*` (once `repair`), `logs_judge::a_log_alone_with_ops_missing_stays_held`, `logs_judge::*`, `logs_repair::*` (once `marks`). A table block: `logs_settle::a_table_block_read_from_one_copy_is_written_over_the_other_by_opening`, `logs_barrier::a_hold_for_a_table_block_survives_the_blocks_rewriting`, `logs_judge::the_chunks_after_a_held_logs_cut_are_no_logs_and_not_free`, `logs_area::r1_…`. A record: `logs_area::r7_…`. The header: none | `flipped_bits`: one bit, anywhere in the pool | *bits* (header, table block, record, an entry's `op`), *stale* (table block) | `wal_missing_not_held`, `wal_hold_lost_on_rewrite`, `wal_held_takes_others_chunk` |
| A bit flipped on the medium, the pool open | `logs_read::an_entry_reads_back_verified_and_a_flipped_bit_is_reported`, `logs_repair::a_corrupt_entry_of_an_open_log_is_repaired_in_place`, `logs_judge::a_damaged_tail_is_unjudged_and_held_for_a_log_with_peers`, `logs_walk::a_repair_writes_again_what_its_walk_takes` | None | *repair* | `wal_repair_before_mark` |
| A bit flipped in what a read returns, the medium whole | `logs_walk::r4_a_flipped_read_is_read_again_and_never_written_back` | None | None | None |
| An entry write lost and reported done | `logs_walk::a_voided_entry_is_not_taken_for_the_one_a_lost_write_left_out` | `silent_faults` | None | None |
| An entry write torn and reported done | None | `silent_faults` (a two-block entry loses its second block; a one-block entry is lost whole) | None | None |
| An entry write put elsewhere and reported done | None | `silent_faults`; a traced run of its 40 seeds had 80 land: on chunks and, in one seed or another, on each copy of the header, of the table block and of the records | None | None |
| Several such faults together | None | `silent_faults`: some five to six a run, judged at openings drawn as often | None | None |
| Damage to one copy of the header | `logs_settle::a_header_copy_damaged_is_written_again_by_the_opening` | `flipped_bits`, `silent_faults`, when the fault falls there | *bits* | None by name |
| Damage to both copies of the header | `logs_open::a_pool_that_lost_both_copies_of_its_header_is_no_pool`. `logs_make::a_pool_the_disk_has_no_room_for_is_not_created` and `logs_open::a_file_that_is_no_pool_is_refused` open files that never had one | `silent_faults` asserts `Failed(NotAPool)` when misplaced writes cover both between two openings. In the traced run of its 40 seeds no run had a write land on both copies, so the branch was not taken | None | None |
| Damage to one copy of a table block | As "a bit flipped", a table block; `logs_copies::a_table_copy_damaged_holds_its_logs_and_is_written_again` | `flipped_bits`, `silent_faults`, `blocks_torn_within_themselves` | *bits*, *stale* | `wal_hold_lost_on_rewrite`, `wal_held_takes_others_chunk` |
| Damage to both copies of a table block | `logs_copies::a_table_block_lost_in_both_copies_leaves_its_slots_unreadable` | Only if `silent_faults` happens on it; in the traced run of its 40 seeds no run did | None | None |
| Damage to one copy of a record | `logs_settle::a_record_copy_damaged_is_written_again_by_the_opening` (the older record read where the newer copy is damaged); `logs_copies::r2b_one_failed_read_of_a_record_copy_keeps_the_record` (a read that fails once: the record kept) | `flipped_bits`, when the bit falls there: the next clean opening must read two copies | *bits* | None |
| Damage to both copies of a record | `logs_area::r7_no_record_copy_and_a_stale_area`, `logs_copies::a_record_lost_in_both_copies_is_reported_until_one_is_set` | Only if `silent_faults` happens on it; in the traced run of its 40 seeds no run did | None | None |
| A read error on an entry | `logs_walk::a_block_beyond_an_entry_does_not_take_the_entry_with_it`, `logs_walk::r9_an_unreadable_block_takes_the_entry_before_it_too` | None | None | None |
| A read error on a copy of the header, a table block or a record | Failing once: `logs_open::r2_…`, `logs_copies::r2b_…`. Lasting: none | None | None | None |
| A read taken from the wrong place | `logs_read::a_read_taken_from_elsewhere_is_never_another_entry`, `logs_open::one_read_taken_from_elsewhere_costs_an_opening_nothing` | None | None | None |
| No room on the disk | `logs_make::a_pool_the_disk_has_no_room_for_is_not_created`. After creation the pool does not grow | None | None | None |
| The process killed | `logs_area::a_process_exit_keeps_a_record_whose_write_landed`; `logs_open::a_file_that_is_no_pool_is_refused` (while creating) | `process_exits`; half of `crashes_while_opening` | *crashes* | Those of *crashes*, whose runs may end the process in place of the power |
| A crash during an opening | None | `crashes_while_opening` | None: a reopening is not explored | None |
| A crash during a repair | Of an open log: `logs_repair::an_opening_writes_again_what_a_repair_of_an_open_log_was_writing`, `logs_repair::tc_the_repairing_mark_found_at_opening`. Of a held log, between repairs: `logs_repair::ta_repairs_above_flushed` | None: no campaign repairs | *holds* (a held log's repair, the power lost); *repair* (an open log's, a failed sync, no power loss) | `wal_held_entry_rewritten`, `wal_repair_before_mark` |
| A table block replaced by a lost write (documented as not detected) | Where it makes two logs name one chunk or one identity, which is found: `logs_judge::two_logs_found_with_one_identity_are_both_held`, `logs_judge::r3_a_conflict_found_in_the_first_pass_empties_both_chains`, `logs_judge::r3b_the_next_opening_after_a_conflict`, `logs_judge::r12_chunks_after_a_claimers_cut_are_free`. The case that is not found: none | Left out: a run of `silent_faults` ends, unjudged, if its fault waits for a table block | None (*stale* reads an older table block because the newer copy is damaged, which is found) | None |
| A record replaced by a lost write (documented as not detected) | None | None | None | None |
| A drive that ignores a flush | None | None | None | None |
| The whole file rolled back | None | None | None | None |
| Two sets on one pool | None (`check::two_sets_share_a_backend` is two pools) | None | None | None |
| Slow or hung I/O | None | None | Completions in any order within bounds, in every exploration; none that never comes | None |

### The simulator's disk faults, kind by kind

`PlacedFault` (`crates/longshore_common/src/sim/simio/disk_types.rs`):

| Kind | Used by this crate's tests |
|---|---|
| `Fail` | `review/opening.rs`, `review/records.rs`, on reads and on both syncs of an opening; `campaigns::reported_errors` |
| `FailAfter` | `campaigns::reported_errors` only |
| `ShortWrite` | `campaigns::reported_errors` only, without effect on the set |
| `TornReported` | `campaigns::reported_errors` only |
| `TornSilent` | `campaigns::silent_faults` only |
| `LostReported` | `campaigns::reported_errors` only |
| `LostSilent` | On an entry write: `walk.rs`, `campaigns::silent_faults`. On a table write: `holds.rs`, `review/conflicts.rs` (three tests) |
| `MisdirectedWrite` | `campaigns::silent_faults` only |
| `MisdirectedRead` | `misread.rs` only |

`DiskFaults`, the rates:

| Rate | Used by this crate's tests |
|---|---|
| `sync_fail` | `change.rs`, `records.rs`, `review/repairs.rs`; `campaigns::failed_syncs`; *syncs*, *repair* |
| `torn_reported` | *torn* |
| `read_error` | `probe::unreadable` (`walk.rs`), `review/opening.rs` (`r9`) |
| `bit_flip` | `review/opening.rs` (`r4`) |
| `short_write`, `torn_silent`, `lost_reported`, `lost_silent`, `misdirected_write`, `reserve_refused`, `punch_refused` | None |

Beside them: `corrupt_medium_bit` in most unit files, `campaigns::flipped_bits`,
*bits*, *stale*, *repair*; `power_loss` throughout; `process_exit` in
`campaigns::process_exits`, `campaigns::crashes_while_opening`,
*crashes*, and the unit tests `logs_area::a_process_exit_keeps_a_record_whose_write_landed`
and `logs_open::a_file_that_is_no_pool_is_refused`.

## 5. What no test reaches

Gathered from sections 2 to 4. The first list is in the order in which
the gaps seem to matter; that order is a judgement.

### No test

1. **A real kernel, beyond the contract suite.** `wal_uring` runs the
   contract suite on `io_uring` and on `epoll`, and no script of this
   repository runs it yet (task 1.7 of `adopt-longshore-wal`). What it runs, `check_all`, has no
   fault and no crash in it, and no allocation guard.
2. **Repairs and `Policy::Alone` outside a few named cases.** No campaign
   repairs; no campaign or exploration opens with `Policy::Alone`. Alone
   has three unit tests: an unjudged tail cut, ops missing, and a held
   log under durable writes; `wal_alloc` opens with it once and asserts
   nothing of it. Alone with a table block read from one copy, or a chunk
   named twice, has none. The fuzz target `wal_open` opens with Alone or
   `Policy::Report` as its input draws, and asks that each log is held
   exactly for the reasons its report gives.
3. **A write done short.** The contract's row is not reached: the file
   layer finishes a transfer the disk cut short before it reports it, so
   the campaign's `ShortWrite` never comes to the set as one. That holds
   for creating too: `logs_make::a_write_of_creating_cut_short_is_finished_whole`
   shows the layer finishing each write of a creation, not the set
   failing it, and creating's `Short` branch (`made_whole` in
   `src/types/logs/logs_make.rs`) runs in no test.
4. **Failures of the set's other writes.** A record write, a repair's
   write, a write while opening, a write or sync while creating, a
   directory sync, a failing close: none is made to fail. (The record
   tests fail the sync after a record's write, not the write.)
5. **One bound.** The file set's operation slots (`Files` answering
   `Full`) are reached only for the set's own steps (`logs_barrier::*`, `logs_make::*`, `logs_route::*`, `wal_config::*` (once `room`)); a call
   of its user's refused `Busy` for it is in no test. (A log's entries
   quota and the entry writes in flight: `logs_append::*`, `logs_area::*`, `logs_make::*`, `logs_ops::*`, `logs_read::*` (once `limits`).)
6. **A closing set lost.** `lost` on a closing set has no test. A
   poisoned set: every call but `close` and `read` refused, and `lost`
   from it, `logs_route::*` (once `poisoned`).
7. **Rows of the log slot's table.** On a held log: `set_record`, a read
   beyond the prefix. A read asked during a change or a removal. `Busy`
   for a second change while the first is in flight, by name (while its
   event waits to be taken: `logs_ops::a_change_waits_for_the_last_ones_event_to_be_taken`).
   Calls during Making and Opening.
8. **Read errors that last, on the set's own blocks.** A copy of the
   header that fails every read is in no test, nor a table block or a
   record that does so at more than one opening; `logs_copies::*`, `logs_open::*`, `logs_settle::*` (once `copies`) damage the
   copies' bytes, the review's tests fail one read once, and
   `logs_area::a_record_set_after_neither_copy_was_read_is_kept` and
   `logs_barrier::a_table_block_healed_after_neither_copy_was_read_is_the_one_found`
   fail every read of both copies of a record, or of a table block, at one
   opening.
9. **Silent faults with anything else.** Not with a power loss, an exit
   or a failed sync in the same run; not on a record's or a repair's
   write; not within a block; not in an exploration. Misdirected reads
   are in two unit tests and no campaign.
10. **A crash during an opening is not explored.** One campaign holds it.
    A record under a disk fault is in no exploration either: *changes*,
    the one that sets records, has a power loss or an exit and no disk
    fault; the campaigns and `logs_area::*` (once `records`) hold it.
11. **W6 has no check of its own**: seven of the deliberate bugs are
    found only by the broad assertion of W10 and of holds (section 1).
    W7's "no hold leaked" is asserted of the caller's extent after
    refusals of `append`, `append_sealed` and `read` (`log`, `limits`,
    `sealed`, `surface`) and of no other call; W9 no run off the simulator,
    W10's narrower condition no check in the model (section 2).
12. **Parts of the API no test takes.** A span of a page of the receive
    area; `WalError::Short`; the plan's refusal of durable writes on macOS.
    (`append_sealed` taken: `logs_append::*` (once `sealed`); a read into too small a buffer:
    `logs_read::a_read_takes_the_ops_from_the_beginning_to_the_last`;
    `WalError::Mismatch` of another plan and another format:
    `logs_open::a_pool_of_another_plan_or_format_is_a_mismatch`.)
13. **Deliberate bugs for the newer faults.** None is found through a
    torn write, a silent fault, a reported error, a read error, a read
    from the wrong place, a block torn within itself or a crash during
    an opening, and none is of a record under a crash. A check added for
    those is not shown to be live by a deliberate bug. The campaigns'
    rules for records were shown live by hand, once, when this list was
    revised: with a record in flight not allowed at an opening, the
    campaigns with power losses, exits, failed syncs and crashes while
    opening each failed within their first ten seeds; with the record
    before the newest not allowed from one copy, `flipped_bits` and
    `silent_faults` failed.

### Out of reach

- **A drive that ignores a flush, or reports a write synced that it
  never keeps.** The simulated disk makes durable whatever a sync that
  succeeds covers. It needs a real drive and a way to cut its power.
- **The whole file rolled back** to an earlier state (a snapshot put
  back). Every block then verifies and agrees with every other; the
  contract does not name the case, and nothing in the pool could show
  it. No test.
- **A table block or a record replaced by a lost write**, where no chunk
  or identity is named twice: documented as not detected. No test pins
  down what the set then reports.
- **Two sets on one pool**: documented as not detected; nothing stops
  the second opener.
- **Damage that leaves a CRC-64 intact**: documented.
- **Slow or hung I/O.** The set reads no clock and has no timeout; an
  operation that never completes holds a `close` for ever. The
  explorations reorder completions; none withholds one.
- **Power lost on a real drive whose atomic unit is smaller than the
  block.** The campaign `blocks_torn_within_themselves` is the
  simulator's account of it.

### Only an exploration, so not a plain `cargo test`

- Completions handed to the set one at a time in every order, with a
  poll before or after any of them. `wal_truncate_in_flight` is found
  only there (three departures).
- A hold left unresolved over later operations and openings (W12 in the
  model): *holds*, *bits*, *stale*.
- A record with removals, additions and resets around it: *changes*.
- A repair of a held log cut by a power loss; a repair of an open log
  under a failed sync, beyond the two unit tests of its mark: *holds*,
  *repair*.
- A pool's creation cut at every point, with what is then on the disk
  judged: *creating*. The unit test cuts it once and looks at the set
  alone.
- A read in flight while its log is trimmed: *reopened*.
- Every one of the twenty-one deliberate bugs: `--mutants`.

### Only one test

| What | The one test |
|---|---|
| `Policy::Alone` cutting an unjudged tail, and ops reported flushed with it | `logs_judge::a_log_alone_ends_at_its_prefix_before_an_unjudged_tail` |
| `Policy::Alone` with ops missing: held, `corrupt()` naming the op | `logs_judge::a_log_alone_with_ops_missing_stays_held` |
| Durable writes: no sync, no tail unjudged | `logs_barrier::durable_writes_need_no_sync_and_leave_no_tail_unjudged` |
| Two logs found with one identity | `logs_judge::two_logs_found_with_one_identity_are_both_held` |
| No room on the disk | `logs_make::a_pool_the_disk_has_no_room_for_is_not_created` |
| The highest op | `logs_ops::the_last_op_is_never_the_highest_number` |
| Reads waiting to be told, as many as planned | `logs_read::a_read_is_refused_while_as_many_wait_to_be_told` |
| A bit flipped in what a read returns | `logs_walk::r4_a_flipped_read_is_read_again_and_never_written_back` |
| A crash during an opening | `campaigns::crashes_while_opening` |
| A block torn within itself | `campaigns::blocks_torn_within_themselves` |
| Operations reported failed before or after they took effect, or lost | `campaigns::reported_errors` |
| Entry writes torn or misplaced and reported done; several silent faults together | `campaigns::silent_faults` |
| An entry in more than one span; two sets on one backend | `check::two_sets_share_a_backend` (`check_all`, in `unit`) |

## 6. Disagreements found

Nothing here was changed.

**Between the scripts, the tasks and the documentation**

- `tasks.md` 4.2 says of the campaigns "3,000 seeds each" and "still to
  come: silent faults, process exits, records and repairs in the model".
  The default is 40 seeds; silent faults and exits are campaigns now,
  and every campaign sets records; repairs are still in no campaign.
- `tasks.md` 4.5 describes property tests of "a chunk's header" and "the
  flush table of the superseded contract". `property` has neither; it has
  the header, a table block, a log's entry and a record.
- `tasks.md` 4.4 says the allocation guard's run on the portable backend
  "comes with task 4.1". `check::the_contract_holds_on_the_portable_backend` installs no guard.
- `model/explored/tests.rs` records 37,451 states for *stale*; it gave
  37,445 here. The table is from an earlier commit.

**Between the contract and the code**

- The outcome table's "done short → Poisoned" has no path a test takes:
  `Files` completes a short write itself, and reports one that ends in
  an error as an error.
- The spec's requirement *Log explored* asks that W1 to W12 be the
  properties. The explorations have one property, the model's checks,
  "W1 to W12, as the model states them" (`model/explored.rs`): W9 is not
  among them, W6 only by its effects, W5 for records only without a
  fault. The same requirement's scenario "it is tried after every step"
  holds for the scenarios that allow a power loss; *changes*, the one
  with records and resets, allows one (or an exit), and *reopened*, the
  one with reads and reopenings, none.
- The model test's own heading (`model/main.rs`) names W1 to W4, W7, W8
  and W10 to W12; the explorations' property string names W1 to W12.
- C8 said `set_record` writes copy 0 "when only copy 1 verifies or
  neither does", and the set wrote copy 1 with neither verifying. A
  review then found that one copy is not enough: a copy that only failed
  to be read may hold a higher number, and a later opening took it over
  the record `RecordSet` had reported. C8 now has both copies written
  when neither verified at the last opening, copy 0 and then copy 1, and
  C7 the same for a table block healed by opening's barrier;
  `logs_area::a_record_set_after_neither_copy_was_read_is_kept` and
  `logs_barrier::a_table_block_healed_after_neither_copy_was_read_is_the_one_found`
  reproduce both, and `logs_copies::a_record_lost_in_both_copies_is_reported_until_one_is_set`
  asserts the two writes and both copies verifying at the next opening.
- C10 has a removal wait for every write of its log in flight, "each
  reporting as its own", and C5 has the holder of a span keep it until
  `Landed { log, op }` names the op. A removal that waited for op 1's
  write reported it as `Landed { op: 0 }`: the removal emptied the log
  at its own `flushed`, 0, and capped what it had yet to report there
  (`src/types/logs/logs_ops.rs`, `change_ready`; `src/types/log_state/mod.rs`, `cap_notes`).
  `logs_ops::a_removal_reports_the_write_it_waited_for_as_landed` holds
  the contract; it found the defect, and the removal now keeps what the
  writes it waited for landed (`src/types/logs/logs_ops.rs`).

**Tests whose name promised more than their body checked**

The review's tests (`r1_…` to `r16_…`, once under `units/review/`, now
in the files of what each holds) are named for the defect each reproduced,
and assert that it is gone: `r2_one_failed_read_of_a_table_copy_holds_the_logs`
asserts that the logs are not held, `r14_a_resolved_hold_refuses_appends_with_window`
that appends are taken. That is their convention, and no disagreement.
Those this list found going further were changed, and `review.rs` was
split by topic into `review/{opening,records,conflicts,holds,repairs}.rs`:

- `r5_a_failed_sync_in_openings_barrier` failed no sync. It fails the
  opening's first sync, the one after its writing again, and is renamed
  `logs_settle::r5_a_failed_sync_after_openings_writing_again_fails_it`,
  since the barrier's sync is `r5b`'s.
- `r5b_failed_barrier_sync_while_opening_reports_poisoned_too` asserted
  one `Failed` and no `Poisoned`, which is what the contract asks, so it
  is renamed for that: `logs_open::r5b_a_failed_barrier_sync_while_opening_fails_it_and_poisons_nothing`.
  Both now assert `Failed(File(SyncFailed))` alone and that the next
  opening finds the log whole.
- `r2b_one_failed_read_of_a_record_copy_reverts_the_record` asserted
  nothing after the failed read. It asserts that the fault fell on that
  copy's read and that the record is kept, from two copies, at that
  opening and the next: renamed `logs_copies::r2b_one_failed_read_of_a_record_copy_keeps_the_record`.
- `logs_judge::r12_chunks_after_a_claimers_cut_are_free` asserts
  the free chunks before and after the held log's reset (one, then
  three) and that its next append goes into one of them, none that the
  other log's entry names.
- `logs_judge::r3b_the_next_opening_after_a_conflict` asserts the
  ops and chunks of the two appends (different chunks, neither the
  other log's) and what the opening after them reports.
- `logs_ops::r8_…` and `logs_ops::r14_…` damage the copy of the
  table block that the set did not write last (`probe::newest_table`),
  and assert what they returned early on before.
- `logs_open::a_file_that_is_no_pool_is_refused` opened a path that does
  not exist. It opens a file a creation left when the process ended
  before the header was written, and asserts `NotAPool`; the missing
  path is `logs_open::a_path_with_no_file_is_refused`, asserting
  `File(NotFound)`.
- `logs_open::what_was_reported_flushed_is_found_after_a_power_loss` appends
  the two entries its comment says are in flight.

**Limits of the replay handles**

- `WAL_EXPLORE` replays within the bounds kept for CI. The deliberate
  bugs are found within smaller ones (two or three operations against
  four or five), so a list of answers a bug's test prints may answer
  other decisions under `replay`. Not tried.
- `WAL_EXPLORE` knows the thirteen scenarios of `explored`; a list from
  *creating* has no replay by hand.

## 7. How this list was made

Read, in full, at `e4a37b7c`: `../docs/add-wal/design.md`
(C1 to C13, the invariants, the state, outcome and bounds tables, the
layouts); of `tasks.md`, group 4 in full and the other tasks by their
first lines; the two spec deltas' requirement lists and the requirement
*Log explored*; every file under `tests/units`, `tests/model` (but
`state_digest.rs`, read in part), `tests/alloc` and `tests/contract`;
`tests/props` (`blocks.rs` and `plan.rs` but for their generators);
`src/check.rs`, `src/life.rs` and `model/log.txt`; both fuzz targets; the part of
`scripts/test-explore.sh` that names the log; `scripts/linux-checks.sh`;
`wal_uring.rs`; the simulator's `disk_types.rs` and how it applies a
placed fault to a read, a sync and a write. Of `docs/wal.md`, the
sections from *A log without peers* to the end. Of the crate's source,
each site of a deliberate bug and the refusals of `append`, `read` and
the changes; the rest of `src/` was not read, so a statement here about
what the code does rests on those places and on the tests.

Every test named in this file was looked up by its `fn`, and its body
read. A row's "no test" comes from reading and from searches of the
tests for the call, the refusal or the fault in question.

Run, on a Mac (Apple silicon, macOS):

- `cargo test -p ultragraphdb_transactions_wal --all-features`: 125 tests passed, 36
  ignored (the explorations and bugs in debug); the times of section 1.
- The campaigns with `WAL_MODEL_SEEDS=400`: passed.
- `WAL_MODEL=Power:17` and `WAL_MODEL=power:17`, for the cautions of
  section 1.
- `campaigns::reported_errors` and `campaigns::silent_faults` with
  `WAL_MODEL_TRACE`, for the counts quoted: 215 reported errors over the
  40 seeds, all of which came to their operation; 223 silent faults
  placed, 80 misplaced writes landed, and in no seed on both copies of
  the header, of the table block or of one record.
- `review::records::r2b`, `r5`, `r8`, `r12`, `r14` with `--nocapture`, to see
  which paths they take.
- Three explorations in release with `--cfg longshore_explore`:
  *creating*, *reopened*, *stale*.

Not run: the other ten explorations; any deliberate bug; the fuzz
targets; `wal_uring`; `wal_bench`; anything on Linux; `replay` and
`measure`. So the table of deliberate bugs is the code's and the
script's account of what finds what, not a result seen here, and whether
`cargo test --release` passes the explorations without `--cfg
longshore_explore` is not known.

**Revised** on branch `add-wal` after `472197ca`, closing five gaps: a
record across a crash (`units/records.rs`, and records in every
campaign), both copies lost and one written again (`units/copies.rs`),
the tests named for more than they checked (above), the replay handles,
and the count of campaign runs that end unjudged. Read for it: C6 to
C8, C10, C11, W5, W10, W11 and the state tables of the design; the
crate's `area.rs`, `record.rs`, `report.rs`, `copies.rs` and the record
and healing parts of `judge.rs`; every file of `tests/model` but the
explorations' own. Run, on a Mac: `cargo test -p ultragraphdb_transactions_wal
--all-features` (190 passed, 36 ignored); the campaigns with
`WAL_MODEL_SEEDS=3000` in release, with and without `WAL_MODEL_TRACE`
(section 1 has the counts); `WAL_MODEL=power:17` and `WAL_MODEL=Power:17`;
the explorations' build (`--cfg longshore_explore`, `--no-run`), not
the explorations.

**Revised again** after `64692df0`, for what an independent review found
by changing `src/` by hand and seeing which changes the fast tests let
pass. The campaigns hold the set to the model after every step
(`check_step`) and after every close (`closed_reported`); a hold held
only for a short prefix and found whole must open; after a flip only a
log the bit fell on may be held, at the beginning the model has and
with W3's ranges; a record is read from one copy where the copy that
holds the newest may have been damaged, or, on a disk of small sectors,
where its write was in flight; a table block where one of its writes
was not yet durable at the loss; and `Run::flipped` lasts until the
opening that writes the damaged copy again. Unit tests were added for
what the changes showed untested: `units/flight.rs`,
`logs_judge::a_log_marked_short_and_found_whole_opens`,
`logs_ops::a_held_log_is_reset_only_from_its_target_and_not_trimmed`,
`logs_copies::a_table_copy_with_an_entry_out_of_bounds_does_not_verify`,
`logs_repair::a_repair_at_the_target_that_would_end_elsewhere_is_refused`,
`logs_copies::barriers_go_on_above_a_records_born`; and
`review::records::r1_…`, which did not reach the collision it was named
for, is renamed for what it asserts. Each was seen to fail with the
change it is for made in `src/`, and to pass without it. Run, on a Mac:
`cargo test -p ultragraphdb_transactions_wal --all-features`; the campaigns with
`WAL_MODEL_SEEDS=3000` in release; the explorations' build, not the
explorations.

**Revised** on `move-wal-from-longshore` (2026-12-11), when the crate
came to this repository and its tests were audited for checks that
checked nothing. The golden drawing of a log's life, `model/log.txt`
and `units/spied.rs` were removed; the coverage run compares its
counters in memory. A campaign's guard on unjudged runs is its own share
(`unjudged_percent_most`), and `WAL_MODEL` is read by `replay_one_seed`
alone, so no variable makes a campaign pass without running it. The
model now judges what it read and wrote, not only that a check passed:
each appended header's op, log and parent (W1); each read's place in the
model's own `Layout`, header and whole body (W4, C4); a held log's whole
body by `adopt`; a reopened table entry's bounds (C6). The checks of the
parent, of the log's identity and of C6 were each seen to fail with the
fault they are for made in `src/` by hand, and to pass without it; the
others were not tried so. The explorations are gated on `--cfg longshore_explore`, not
on the build's profile; each deliberate bug is built into a library of
its own by Bazel and must be found by the check of its rule, and the
explorations behind the bugs must pass on the log as built. The panic
hook and the failure the explorations keep are made outside the
explorer's arena: made inside it, as before, they were overwritten by
the next world, and Bazel's build of `wal_model` crashed at its exit.
The property tests' model of the set takes a truncation as in effect at
its `Truncated` or at the next append the set takes, not at its call:
`HEGEL_SEED=3` with 1,500 cases had found `Landed` reported, as the
contract allows, for an op the truncation was still waiting for. In
`props set::` the model learns of events in batches and cannot tell a
stale `Landed` from one earned before the truncation took effect; two
unit tests hold that (`logs_events::nothing_is_reported_of_an_op_a_truncation_took_away`,
`logs_barrier::a_barrier_raises_nothing_for_a_log_truncated_under_it`), and
fail when the set stops capping what it reports at a truncation. Run, on
a Mac with Apple silicon: `cargo test -p ultragraphdb_transactions_wal
--all-features` (262 passed, 20 ignored); `wal_props` derandomized and at
seeds 3, 5, 6, 7 and 8 with `HEGEL_TEST_CASES=1500`; `make explore`, all
22 targets; the replay handles of section 1; `wal_blocks` over its seeds.

Revised again when the crate's layout was conformed to the repository's
(task 1.14 of `adopt-longshore-wal`). Every test was kept, with its name
and body, and moved: the unit tests and the contract to the target
`unit`, mirroring `src/`, a topic file split test by test among the files
of what each holds, and the rig to `TestRig`
(`src/utils_test/test_rig/`, behind the feature `test-utils`); the
property tests to the target `property`, `tests/property/` mirroring
`src/`; the model and the allocation guard kept their targets. Every test
of `unit`, `property`, `bdd` and `wal_alloc` fails through `TestResult` or
an assertion, none by a panic of its own; the model's checks still panic,
as its explorer finds a broken property by catching one. The references
of sections 1 to 6 were rewritten to the tests' new files by the lists of
the move, each test found once; those above, of earlier revisions, name
the files of their time. The change's scenarios became the target `bdd`.
Run, on a Mac with Apple silicon: the same names before and after in
`unit` (215, the 213 of `wal_units` and the 2 of `wal_contract`),
`property` (29), `wal_model` (15 passed, 20 ignored) and `wal_alloc` (3);
`property` derandomized and at seeds 3, 5, 6, 7 and 8 with
`HEGEL_TEST_CASES=1500`.
