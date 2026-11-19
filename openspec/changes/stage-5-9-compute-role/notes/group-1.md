# Group 1: the wire, `ultragraphdb_protocol_wire`

## Two bodies landed early

`is_advertised_address` and `is_tag` (`src/utils/node_text.rs`) got their bodies before checkpoint A, at the
coordinator's request (2026-11-19). Group 2's Compute check calls both. While they were stubs, the config service and
the CLI panicked on every target that has a compute instance. Every integration run that starts the config service
failed, and group 2's gate was blocked.

No phase-2 failure was observed for these two functions. Their bodies landed as soon as their tests existed, and the
coordinator ruled out restoring the stubs, even briefly, while group 2 gated against them in the same tree.

The tests that pin them:

- `tests/utils/node_text_tests.rs`: 8 unit tests covering C1.1 to C1.16 and the cases from settled items 3 and 9.
- `tests/property/utils/node_text_property_tests.rs`: L1.8 and L1.9.

All 10 pass.

### Two more, for the running cluster

The rule since 2026-11-19: until phase 4, existing behaviour stays as it was, and a phase-1 stub may break only a new
path. Two stubs broke paths the cluster takes, and both were given their bodies at once:

- **`JoinView::state`, `advertised` and `tags`.** `SystemSession::joined` calls `state()` on every Join, so the system
  group panicked on each storage Join, and 15 of the 16 storage integration targets failed. The bodies are plain
  matches over the decoded parts. The storage group then passed, 15 of 15 by its tag.
- **Code 33 in `ErrorCode`.** `number`, `from_number`, `retryable` and `runs_again` (as Busy, at once). `ALL` holds
  `Draining`, so `client_core`'s tests that iterate it reached the stub, and numbering by position read `Draining` as 32.

The stub run below was taken before these bodies landed. Its failures in those tests were the stubs' and the
positional number's.

## Phase 1: the surface

Every body below is `unimplemented!()` unless the column says otherwise. The plain data holders, constructors and
getters of owned values, are written out: callers in other crates build them, and their tests would otherwise
panic in code that has nothing to test. The command and code tables are written out too, since they hold no
algorithm. Behaviour that predates this change (a storage Join, Members without a compute member, an EpochClose
without `nodes`) keeps its stage 5.8 code until phase 4 rewrites it.

| Item | File | Body |
|---|---|---|
| `is_advertised_address(&str) -> bool`, `is_tag(&str) -> bool` | `src/utils/node_text.rs` | landed early, see above |
| `NodeState` (`Serving` 1, `Draining` 2), `number`, `from_number` | `src/types/node_state.rs` | table |
| `ComputeNode::new(address, tags, state)`, getters | `src/types/compute_node.rs` | data |
| `NodeList<'a>`: `len`, `is_empty`, `address`, `state`, `tag_count`, `tag`, `to_nodes` | `src/types/node_list/mod.rs` | stub |
| `Nodes::new(version, self_index, nodes)`, getters | `src/types/nodes/mod.rs` | data |
| `BodyBuilder for Nodes`: `command_header`, `body`, `frame` (refuses what the view refuses, flags included) | `src/types/nodes/nodes_body_builder.rs` | stub |
| `NodesView`: `version`, `self_index`, `nodes`; `from_frame`, `to_body` | `src/types/nodes_view/` | stub |
| `Roster::request()`, `Roster::reply(version, nodes)`, getters | `src/types/roster/mod.rs` | data |
| `BodyBuilder for Roster` | `src/types/roster/roster_body_builder.rs` | stub |
| `RosterView`: `version`, `nodes`; `from_frame`, `to_body` | `src/types/roster_view/` | stub |
| `Join::compute(state: NodeState, advertised: impl Into<String>, tags: Vec<String>)`; `state`, `advertised`, `tags` | `src/types/join/mod.rs` | data |
| `JoinView::state`, `advertised`, `tags`; a compute Join's decode | `src/types/join_view/` | getters landed early (above); decode stub |
| `EpochClose::with_nodes`, `nodes` | `src/types/epoch_close/mod.rs` | data |
| `EpochCloseView::nodes`, `EpochCloseView::continues(&self, before)` | `src/types/epoch_close_view/mod.rs` | stub |
| `Command::Nodes` (27), `Command::Roster` (537) | `src/types/command/mod.rs` | table |
| `ErrorCode::Draining` (33); `number`, `from_number`, `retryable`, `runs_again` for it | `src/types/error_code/mod.rs` | landed early (above) |
| `NODES_MAX` 1,024, `TAGS_MAX` 256, `NODE_TAGS_MAX` 8 | `src/utils/constants.rs` | constants |
| `RoleKind::Frontend` removed; `Members::push_compute` removed | `src/types/role_kind.rs`, `src/types/members/mod.rs` | removed |

Command 523 is not retired yet. Removing `Command::ComputeRead` removes ComputeRead's builder and view with it, which
is task 1.5 and waits for approval. Until then `src/types/command/mod.rs` and `src/types/compute_read/mod.rs` keep their
entries in `scripts/frontend_leftovers.txt`. The eight role-kind entries are gone.

### Callers, smallest change each

| Crate | Change |
|---|---|
| `ultragraphdb_protocol_transport` | Nodes and Roster in two exhaustive matches: Nodes unexpected, Roster opens a stream. Test: the role commands number 26, Roster among them |
| `ultragraphdb_client_core` | the test server ignores Nodes and Roster, and its request match takes Execute through a helper to stay within 70 lines. Test: the role commands number 26 |
| `ultragraphdb_common_system` | `Membership` lists storage alone, and a compute node's Join registers no member; `joined` echoes a compute Join's new fields; the retired kind's arm gone. Tests: compute Joins built with the new constructor; `test_members_come_in_the_protocols_order` and `test_a_join_from_a_holder_replaces_its_registration` expect no compute member; the handle test expects Members empty after a compute Join; two tests of Members and an unparsed address use a storage Join; the endpoint-table property sends a storage Join, so it reaches no stub before phase 4 |
| `ultragraphdb_common_compute` | the retired kind's arm; the played system group lists no compute member and echoes a Join's own fields (`list_compute` and `forget_compute`, which nothing called once Members holds no compute, removed with it); `role_links_tests` builds a compute Join with the new constructor |
| `ultragraphdb_common_role` | the Members of the answer tests hold storage members; a refused request is a storage Join |
| `ultragraphdb_common_storage` | the played peer's Members holds no compute member |
| `ultragraphdb_compute_tests`, `ultragraphdb_tests` | the played group echoes a Join's fields; the harness test's Members holds two storage members |

## Specification fixed first

- **§13.26 Roster.** The text said the system group answers "with the command header ... of Nodes" and "`self`
  `ABSENT`", but its Order line had "unused bytes 8–127 zero", which refuses the `self` it requires (C1.58 and C1.63
  contradicted each other). Corrected: every Roster holds Nodes' command header with `self` `ABSENT`, the request
  included, so a reply before any change is still the request's bytes. Order: unused bytes 12–127; `self` `ABSENT`
  (`FieldValue` `"self"`); sections; the request's emptiness; a reply as §5.4 from `version` on. C1.58 now names
  bytes 12 and 127. Please confirm.
- **§5.4 and §13.1 counts.** Each `CountMismatch` now states its numbers: `"nodes"` against 1 or 1,024,
  `"addresses"` against the nodes, `"tag strings"` against 256, `"tags"` the references against the sum of
  `tag_count`, a compute Join's `"address"` and a storage Join's `"advertised"` their length against 0. A Join's
  section 2 is UTF-8 (`NotUtf8`) before its form is checked.
- **C1.44** named `tcp://B:1`, which settled item 3 refuses. It now uses `tcp://[::1]:1` before `tcp://a:1`.

## Phase 2: the suite

### Corner cases and the tests that cover them

Unit tests are under `ultragraphdb_protocol/ultragraphdb_protocol_wire/tests/`.

| Cases | Test |
|---|---|
| C1.1–C1.12, C1.14–C1.16, settled 3 and 9 | `utils/node_text_tests.rs`, all eight |
| C1.13 | `types/join_view/join_view_tests.rs::test_a_compute_join_advertises_one_address`; `types/nodes_view/nodes_view_tests.rs::test_the_string_lists_are_read_as_section_4_3_states` (tags' text) |
| C1.17, C1.51 | `nodes_view_tests::test_an_unused_byte_is_refused_first` |
| C1.18, C1.19 | `nodes_view_tests::test_the_version_is_an_epoch_of_at_least_one` |
| C1.20 | `nodes_view_tests::test_a_body_of_another_section_count_is_refused` |
| C1.21 | `nodes_view_tests::test_the_string_lists_are_read_as_section_4_3_states` |
| C1.22 | `nodes_view_tests::test_section_0_holds_whole_nodes` |
| C1.23, C1.24, C1.52 | `nodes_view_tests::test_a_list_holds_one_to_1024_nodes` |
| C1.25 | `nodes_view_tests::test_one_and_1024_nodes_are_read` |
| C1.26 | `nodes_view_tests::test_each_node_has_one_address` |
| C1.27, C1.28 | `nodes_view_tests::test_a_list_holds_at_most_256_tags` |
| C1.29, C1.30 | `nodes_view_tests::test_self_names_a_node_or_none` |
| C1.31, C1.32 | `nodes_view_tests::test_each_reference_names_a_tag` |
| C1.33 | `nodes_view_tests::test_a_nodes_padding_is_zero` |
| C1.34, C1.35 | `nodes_view_tests::test_a_nodes_address_and_tags_follow_the_node_before` |
| C1.36, C1.38 | `nodes_view_tests::test_a_node_holds_one_to_eight_tags_within_section_1` |
| C1.37 | `nodes_view_tests::test_one_and_eight_tags_are_read` |
| C1.39, C1.40 | `nodes_view_tests::test_a_node_is_serving_or_draining` |
| C1.41–C1.43 | `nodes_view_tests::test_each_address_is_well_formed_and_above_the_one_before` |
| C1.44 | `nodes_view_tests::test_addresses_are_ordered_by_their_bytes` |
| C1.45–C1.47 | `nodes_view_tests::test_a_nodes_tags_ascend_by_their_bytes` |
| C1.48 | `nodes_view_tests::test_the_references_end_with_the_last_nodes` |
| C1.49, C1.50 | `nodes_view_tests::test_each_tag_is_well_formed_and_referenced` |
| C1.53, C1.54 | `nodes_view_tests::test_an_earlier_rule_is_named_first` |
| C1.55 | `nodes_view_tests::test_the_interning_order_is_the_senders` |
| C1.56 | `types/nodes/nodes_tests.rs::test_a_list_at_its_bounds_fits_one_frame` |
| C1.57 | `nodes_view_tests::test_the_golden_nodes_reads_its_list`, `nodes_tests::test_the_builder_lays_out_the_golden_nodes` |
| settled 15 (flags) | `nodes_view_tests::test_a_flagged_nodes_is_refused`, `nodes_tests::test_the_builder_refuses_what_the_view_refuses` |
| C1.58, C1.63 | `types/roster_view/roster_view_tests.rs::test_unused_bytes_then_self_are_checked` |
| C1.59, C1.66 | `roster_view_tests::test_the_golden_rosters_read_their_lists`, `types/roster/roster_tests.rs::test_the_builder_lays_out_the_golden_rosters` |
| C1.60 | `roster_view_tests::test_a_request_holds_nothing` |
| C1.61 | `roster_view_tests::test_a_list_has_a_version` |
| C1.62, C1.64 | `roster_view_tests::test_a_reply_may_hold_no_node_and_no_tag` |
| C1.65 | `roster_view_tests::test_a_reply_is_read_as_nodes_are` |
| C1.67, C1.68 | `join_view_tests::test_unused_bytes_then_the_kind_are_checked` |
| C1.69 | `join_view_tests::test_the_state_fits_the_kind` |
| C1.70 | `join_view_tests::test_a_compute_join_names_no_role_address_and_no_partition` |
| C1.71 | `join_view_tests::test_a_compute_join_advertises_one_address` |
| C1.72–C1.74 | `join_view_tests::test_a_compute_join_carries_one_to_eight_ascending_tags` |
| C1.75 | `join_view_tests::test_the_golden_joins_read_their_values`, `types/join/join_tests.rs` (both goldens) |
| C1.76 | `types/epoch_close_view/epoch_close_view_tests.rs::test_unused_bytes_epoch_and_more_are_checked_in_order` |
| C1.77, C1.79 | `epoch_close_view_tests::test_nodes_is_a_boolean_checked_after_more` |
| C1.78 | `epoch_close_view_tests::test_a_continuing_frame_holds_its_predecessors_fields` |
| C1.80 | `epoch_close_view_tests::test_the_golden_close_naming_a_change_reads_nodes`, `types/epoch_close/epoch_close_tests.rs::test_nodes_is_laid_out_at_offset_17` |
| C1.81 | `types/members_view/members_view_tests.rs::test_each_member_is_checked_in_order` |
| C1.82 | `members_view_tests::test_the_golden_members_read_their_values` |
| C1.83 | `types/command/command_tests.rs::test_nodes_is_27_and_answered_by_nothing`, `test_the_system_groups_commands_are_role_commands_and_540_is_unknown` |
| C1.84 | waits for task 1.5 (523 retired with ComputeRead's removal) |
| code 33 | `types/error_code/error_code_tests.rs::test_codes_keep_their_numbers`, `test_draining_runs_the_same_request_again_elsewhere` |

### Laws

Property tests are under `tests/property/`.

| Law | Test |
|---|---|
| L1.1, L1.7, L1.11, L1.16 (Nodes), L1.17 (Nodes), L1.18 | `types/nodes_view_property_tests.rs` |
| L1.2, L1.12, L1.16 (Roster), L1.17 (Roster) | `types/roster_view_property_tests.rs` |
| L1.3, L1.4, L1.13, L1.16 (Join), L1.17 (Join) | `types/join_view_property_tests.rs` |
| L1.5, L1.14 | `types/epoch_close_view_property_tests.rs` |
| L1.6, L1.15 | `types/members_view_property_tests.rs` |
| L1.8, L1.9 | `utils/node_text_property_tests.rs` |
| L1.10 (27, 537) | `types/command_property_tests.rs`; its 523 half waits for task 1.5 |

L1.16 draws two rules from a ranked set whose edits touch disjoint bytes: unused byte, `version`, `self`, a node's
`state`, an address made malformed by a trailing `/`, a node's two references swapped, a reference left over, and a tag
made malformed by a trailing `-`. A trailing `/` or `-` keeps the order of addresses or tags by their bytes, since every
byte that may follow in a well-formed text is above it, so neither edit breaks an earlier rule.

### Scenarios

| Scenario | Bound in |
|---|---|
| The six of "The node list's frames are bodies of the protocol" | `features/wire-protocol/node_list.feature`, `tests/nodes_steps.rs` |
| "Command 523 is refused as unknown" | not yet: waits for task 1.5 |
| "An Entries frame past its credit ends every read its connection carried" | not yet: compute's behaviour, see the questions |
| The other scenarios of the two modified requirements | already bound, with the delta's text (`ultragraphdb_storage_tests`, `ultragraphdb_compute_tests`, `ultragraphdb_common_role`, the clients) |

### The failing run against the stubs

The run was on 2026-11-19, with `bazel test` of `//ultragraphdb_protocol/ultragraphdb_protocol_wire:ultragraphdb_protocol_wire_tests`, `:property` and `:bdd`.

| Target | Tests | Failed | Unimplemented panic | Other reason |
|---|---|---|---|---|
| unit | 1,054 | 64 | 48 | 16 |
| property | 65 | 18 | 11 | 7 |
| bdd | 79 scenarios, 155 steps | 6 scenarios | 4 | 2 |

The unimplemented panics are in the Nodes and Roster views and builders, `EpochCloseView::continues` and `nodes`, a compute Join's decode, and `ErrorCode::runs_again` for code 33.

Every other failure is an assertion or a refusal from stage 5.8 code that this group rewrites in phase 4. That code
still runs because callers in other crates depend on it until then:

- **Join.** The stage 5.8 view reads two sections where the new body has five, and its builder writes neither `state`
  nor the advertised address and tags. This accounts for 9 unit tests, 5 laws and the scenario "A compute Join names
  no role address".
- **Members.** The stage 5.8 decode accepts kind 2. This accounts for `test_each_member_is_checked_in_order`, L1.15 and
  the scenario "Members holds no compute node".
- **EpochClose.** Byte 17 is still an unused byte. This accounts for 3 unit tests and L1.14.
- **ErrorCode.** The number is still taken by position, so `Draining` reads as 32. This accounts for 3 unit tests.

No failure is a compile error or a panic in a harness. Before this run, three harness tables did not yet know command
27, code 33 or Roster: `body_view_tests` (sections and used bytes of 27), `command_tests::test_exactly_the_registry_is_known`
and the retired-number step. Those tables were updated, along with the stage 5.8 golden step, whose `Then` text the new
scenario shares and which now dispatches to the stage 5.9 step.

The tests that pass against the stubs are those of stage 5.8 behaviour this group leaves alone, plus these new ones:

- the address and tag rules, which have bodies (above);
- `NodeState`, `RoleKind` and the command table's 27 and 537, which are tables;
- the data getters of `ComputeNode`, `Nodes`, `Roster` and `Join`.

## Phase 3: the inputs reviewed

The review checked the suite's inputs against C1.1 to C1.84 for values that coincide. It found two such cases, and
both are now separated:

- **The golden list holds three nodes and three tags.** A check of a reference against the nodes' count, or of `self`
  against the tags' count, would pass C1.32 and C1.29 unnoticed. `test_each_reference_names_a_tag` and
  `test_self_names_a_node_or_none` gain a list of one node with two tags.
- **The laws.** They draw 1 to 16 nodes over 1 to 12 tags with independent counts, so a drawn list separates the two
  counts in most cases. L1.11's `self` rule draws past the count by 0 to 5.

Other inputs already differ where it matters:

- The golden list's version 42, `self` 1 and three nodes are distinct, and the empty Roster's version is 30.
- Node 2's references [2, 1] descend by index while its tags ascend by bytes, which tells the two orders apart.
- The golden addresses cover all three host forms.
- The states are mixed: serving, serving, draining.
- The EpochClose golden holds epoch 43, placement 7 and `nodes` 1; the stage 5.8 golden holds `nodes` 0.
- Members' partitions 2, 5 and 9 sit against address indices 0, 0 and 1.
- The Join's tag counts are tested at 0 and 1, and at 8 and 9.

### Callers' suites with the stubs

The non-integration tests of `ultragraphdb_protocol_transport`, `ultragraphdb_client_core`, `ultragraphdb_common_system`,
`ultragraphdb_common_compute`, `ultragraphdb_common_role` and `ultragraphdb_common_storage` pass: 29 of 29 targets,
with no test added or removed. The storage integration group passes 15 of 15. The Clippy aspect passes over the wire
and every package changed.

## Phase 4: the implementation

The user answered the checkpoint A questions on 2026-11-19: §13.26 is confirmed as corrected, task 1.5 runs inside
phase 4, and the past-credit scenario is bound in `common_compute`. There was no separate commit for checkpoint A.

- **Join first** (group 2's L2.5 waited on it): a five-section view, `JoinView::read`, checked in §13.1's Order line,
  and a builder that refuses what the view refuses through `checked_frame`. A storage Join's bytes change with it,
  and the storage builder and the system group's view changed together.
- **Nodes and Roster:**
  - `NodeList::read` (`src/types/node_list/node_list_read.rs`) runs §5.4's Order line from the string lists on, one
    pass for each item, and both views call it.
  - `write_list` lays out the sections: addresses in node order, and tags interned at their first use.
  - The Nodes view and builder refuse any flag. The Roster view takes `self` `ABSENT`, then a request's emptiness,
    then a reply as Nodes.
- **EpochClose:** `nodes` at byte 17 in the view and the builder, and `continues` naming this frame's value of the
  first field that differs.
- **Members:** kind 3 alone, partitions ascending.
- **The suite, untouched against the implementation:** 1,054 unit tests, 65 laws and 79 scenarios passed on the first
  run.

## Task 1.5: ComputeRead removed (approved 2026-11-19)

The following were removed by `git rm`:

- `src/types/compute_read/` and `src/types/compute_read_view/`;
- `tests/types/compute_read/` and `tests/types/compute_read_view/`;
- `testdata/golden/roles/compute_read.frame` and `compute_read_rw.frame`.

The following were removed by edit:

- **Wire:**
  - `Command::ComputeRead`, its arms and docs; `RETIRED_COMMANDS` is now `[523]`;
  - the generator's two frames and their rows in `golden_roles.rs`;
  - the scenario "ComputeRead carries the client's limits" with its steps;
  - the `ComputeRead` arm of `fuzz/.../body.rs`.
- **Transport:**
  - `Endpoint::Compute`, `RequestKind::ComputeRead`, `ServerConnection::compute_read` and `Outbound::open_with_credit`;
  - the tests `test_a_compute_read_opens_its_stream_with_its_credit` and
    `test_a_stream_opened_with_its_credit_holds_it_and_its_limit`.
- **Elsewhere:**
  - the ComputeRead case of `common_system`'s endpoint-table property;
  - the `Endpoint::Compute` arm of `common_compute`'s `played_cluster`;
  - the test server's arm in `client_core`.

The following changed to keep their meaning:

- **The resume key's refusals.** `ResumeKeyView::read(command, bytes)` names the request that carries the read: Read,
  Execute or Query. The executor's `ReadPattern` and `ReadRequest` carry the command, and an Execute is marked by
  `ReadPattern::executed`. A new unit test checks all three numbers.
- **`read_view_tests`.** Its pattern-hash oracle was a ComputeRead. It is now the hash of the frame's sections 0 to 2,
  as §11.8 states it.
- **`common_role` serve tests.** These served `Endpoint::Compute`. They now serve a partition. The test of a refusal
  ending an open stream uses a Begin and an unclean Read at the client endpoint, because a Bind's body is not read
  when it arrives.
- **`scripts/frontend_leftovers.txt`.** It holds no task 1.2 entry and no task 1.2 legend. "Check retired names" passes.

Bound for 523: C1.84 (`test_523_is_retired_and_unknown`), L1.10's half (the command laws), and the scenario "Command
523 is refused as unknown" (`wire_protocol_bodies.feature`). The scenario "An Entries frame past its credit ends every
read its connection carried" is bound in `common_compute` (`features/wire-protocol/past_credit.feature` and
`tests/past_credit_steps.rs`) over the `apart` tap. `Told::Closed` is the stream's close, which the core answers with
code 17.

Two items were left for a decision; neither was in the approved list:

- `ultragraphdb_common_role`'s `COMPUTE_WELCOME_CREDIT`: no code reads it, and its doc still describes ComputeRead.
- The fuzz seeds `fuzz_seeds/body/role_compute_read*.frame`: they stay valid inputs, refused as an unknown command.

## Phase 5: fuzz targets and seeds

- **Targets:** `fuzz/ultragraphdb_protocol_wire/fuzz_targets/nodes.rs` and `roster.rs`. Each seals any bytes into a
  frame. The view never panics. An accepted list keeps its rules, and it reads back to a body whose rebuilt frame reads
  to the same body. Nodes' tag interning is the sender's convention, so the targets compare bodies, not bytes.
- **The `body` target** gains arms for Nodes and Roster.
- **Seeds:**
  - `testdata/fuzz_seeds/nodes/nodes.bin` and `fuzz_seeds/roster/{roster,roster_reply,roster_reply_empty}.bin`, taken
    from the golden frames;
  - the `body` seeds of the new and changed golden frames, added or refreshed.
- **Build:** `cargo +nightly fuzz build --fuzz-dir fuzz/ultragraphdb_protocol_wire` builds every target. A run of 2,000
  inputs from each seed corpus passed. The runs of `scripts/fuzz.sh` belong to the stage's final verification.

## Checkpoint B: the gate (2026-11-19)

| Check | Result |
|---|---|
| `make build` | passes |
| Clippy aspect over wire, transport, `client_core`, `common_system`, `common_compute`, `common_role`, `common_storage`, `compute_tests`, `ultragraphdb_tests` | passes |
| rustfmt over every changed file | clean |
| `bazel test //... --test_tag_filters=-integration_test` | 179 of 179 targets |
| Integration groups by tag, in `make test`'s order | config 1/1, storage 15/15, compute 21/21, supervisor 2/2, cluster 40/40 |
| "Check retired names" | passes, with no task 1.2 entry left |
| `cargo +nightly fuzz build --fuzz-dir fuzz/ultragraphdb_protocol_wire` | builds |

Test counts after phase 4 and task 1.5:

- Wire: 1,045 unit tests (1,054 written in phase 2, less the 11 ComputeRead tests, plus 2 new: 523 retired, and the
  resume key's command), 65 laws, 79 scenarios.
- Transport: 184 unit tests, after the 2 ComputeRead tests were removed.
- `common_compute`: 39 scenarios in its `bdd` target, with the past-credit scenario added.
- `common_role`, `common_system` and `client_core`: unchanged, at 71, 105 and 216.
