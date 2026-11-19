# Group 2: settings of a node

## Checkpoint A: phases 1 to 3 (2026-11-19, base `d8b2cfc5`)

Group 1 ran beside this group in the same tree.

### Decided before phase 1

- **Arrays in the TOML subset** (user, 2026-11-19, option A). The subset refused every array, so no file could hold
  `compute.tags`. It now reads arrays of basic strings that open and close on one line. Such an array may be empty and
  may end with a comma. Three kinds of array stay refused by name: nested arrays, arrays holding any other value, and
  arrays spanning lines. The spec came first: `specs/settings-toml/spec.md` is a new delta that modifies both of the
  capability's requirements. The restated array scenario now uses `peers = [1, 2]`. `ultragraphdb_tool_toml` joined
  the group, and the corner cases gained C2.18 to C2.27 and the laws gained L2.6.
- **Dependency.** `ultragraphdb_common_config_check` now depends on `ultragraphdb_protocol_wire` (approved, with
  `AGENTS.md`'s row). It already reached the wire crate through `cluster_metadata` and `protocol_transport`, so the
  edge adds no cycle. The Compute check calls group 1's `is_advertised_address` and `is_tag`, so each rule is written
  once (`notes/feasibility.md` B4).
- **Absent tags and empty tags.** A file naming no tags reads as `query` alone, through `ComputeTable::TAGS_DEFAULT`. A
  file writing `[]` reads empty, and the check refuses it.
- **The order of tags.** The check accepts tags in any order (C2.10). The node-discovery delta says a node's Join
  names its tags in the order of their bytes, so sorting them is the job of group 3's Join. L2.5 sorts the tags before
  building the Join.
- **L2.1's bound.** One to four instances carry at most 36 tags, so they cannot reach the 256-tag bound. The bound is
  therefore drawn on a separate wide target: 31 to 34 instances of eight tags each. `notes/laws.md` says so.

### Phase 1: the surface

- `ultragraphdb_tool_toml`:
  - new variants `TomlValue::Strings` and `TomlKind::Strings` ("an array of strings");
  - `TomlFeature::Arrays` renamed to `ArraysOfOtherValues`, and two new variants, `NestedArrays` and `MultiLineArrays`;
  - `TomlInvalid::MalformedArray`;
  - `TomlDocument::strings`, whose body is `unimplemented!()`.

  The parser still refuses every array, now under the name `ArraysOfOtherValues`. The display names are written with
  their variants.
- `ultragraphdb_common_service_config`: `ComputeTable` holds `advertised_address` and `tags`, with
  `TAGS_DEFAULT = "query"`. The getters `advertised_address()` and `tags()` are `unimplemented!()`. `read` is left
  unchanged, so a file naming either setting is still refused as an unknown setting.
- `ultragraphdb_common_config_check`: no public item changes. The Compute check is internal to `check_target`, and it
  is not wired in until phase 4. The manifest takes the wire crate. `merge`'s rendering of `TomlValue::Strings` is
  `unimplemented!()`, and nothing reaches it while the parser refuses arrays.

The behaviour that changes stays the base's until phase 4: the parser, the reader and the check. Group 1's runs of the
binaries meet the same settings code they met before. This follows group 6's checkpoint B, whose new tests failed by
the base's behaviour. The Clippy aspect over the three packages passes with the stubs, and rustfmt is clean.

### Phase 2: the suite failing for the stated reason

The run was made once against the phase-1 surface. Logs are in the session's scratchpad, under `phase2/group2/`.

| Target | Failed of run | Why |
|---|---|---|
| `tool_toml` unit | 13 of 77 | an array refused by the base, or refused under `ArraysOfOtherValues` where its own feature is expected; the 39th valid document refused |
| `tool_toml:property` | 1 of 1 | L2.6: a drawn array refused |
| `tool_toml:bdd` | 4 of 14 scenarios | the four array scenarios |
| `service_config` unit | 7 of 38 | an array refused at parse, `compute.advertised_address` refused as unknown, or `tags()` unimplemented |
| `service_config:property` | 2 of 7 | L2.3 refused as unknown; L2.4 at `tags()` unimplemented |
| `service_config:bdd` | 0 of 4 | no scenario of this group |
| `config_check` unit | 36 of 81 | the 14 tests of `compute_check_tests.rs`, the merge test, and 21 existing tests whose fixtures now advertise an address the base refuses as unknown |
| `config_check:property` | 9 of 12 | L2.1, its bound, L2.2 and L2.5, plus five laws of groups 6 and 7 whose drawn targets now advertise an address |
| `config_check:bdd` | 11 of 31 scenarios | the four Compute scenarios, plus seven over fixtures that advertise an address |

Each failure's reason was read: the base parser's array refusal, the base reader's unknown setting, an assertion that
the base's verdict contradicts, or a getter's `unimplemented!()` panic. No test failed for any other reason.

Six new or restated tests passed against the phase-1 surface:
- the display names of the feature, kind and invalid variants;
- `TomlValue::Strings`' kind;
- `TAGS_DEFAULT`;
- the unsupported-feature line test, restated as `peers = [1]`, which the base already refuses.

Each pins a name written in phase 1, not behaviour.

L2.5 first passed vacuously. It read only the defects naming a `compute.` setting, but the base refused each drawn file
whole, at its array, so that defect named no setting. Group 1's stub `Join` builder, meanwhile, built every pair. Two
changes fixed it, and it now fails against the base:
- every law reads all of a target's defects;
- L2.5 also asserts that a pair the hand-labelled lists accept is accepted.

L2.5 cannot pass until group 1's phase 4 lands `is_advertised_address`, `is_tag` and the Join builder's checks.

### Corner cases and laws, by test

- C2.1 to C2.16: `config_check/tests/utils/compute_check_tests.rs`, one test each, or grouped by outcome.
- C2.17: `ultragraphdb_config_cli` over every profile, at checkpoint B.
- C2.18 to C2.26: `tool_toml/tests/types/toml_document/toml_document_arrays_tests.rs` and
  `toml_document_unsupported_tests.rs`.
- C2.27: `toml_document_read_tests.rs`.
- The reading side of C2.4 to C2.10: `service_config/tests/types/compute_table_tests.rs`.
- L2.1, its bound, L2.2 and L2.5: `config_check/tests/property/utils/compute_check_property_tests.rs`.
- L2.3 and L2.4: `service_config/tests/property/types/compute_table_property_tests.rs`.
- L2.6: `tool_toml/tests/property/types/toml_document_property_tests.rs`, a `property` target new to the crate.

Scenarios:
- the four config-service scenarios are in `config_check/features/config-service/validation.feature`;
- the delta's settings-toml scenarios are in `tool_toml/features/settings_toml/settings_toml.feature`: three new ones,
  and the array scenario restated.

The shared step "the revision is refused naming the address and both instances" now reads what its When step names.

### Phase 3: the inputs against the corner cases

Coincidences looked for:
- **Advertised address versus endpoint.** The config_check fixtures advertise their endpoint's own address, and
  `compute_check_tests.rs` advertises other hosts (C2.14). Both pass, so an advertised address takes no part in the
  Addresses check either way.
- **Tag order.** Tags are tested out of their bytes' order (C2.10, and L2.3 draws any order) and in order.
- **Distinct tags versus tags written.** The bound is tested at 256 and at 257 distinct tags, and with 33 instances
  sharing two tags. The 33 instances write 66 tags but hold 2 distinct, and they pass. Phase 3 added
  `test_the_bound_counts_query_for_a_node_naming_no_tags`. It is the one case where the tag a node carries and the
  tags it writes differ: 256 distinct tags and a 33rd node naming none, which carries `query`, make 257.
- **An instance's tags versus its role file's.** In the merge test the instance's list replaces the role file's whole.
  `compute_check_tests.rs` also passes tags shared through the role file.
- **The parser.** Arrays are tested with and without spaces and tabs, and with and without a trailing comma. Strings
  hold the array's own syntax (`,`, `]`, `#`, `"`) and escapes. A comment after the array is ignored. L2.6 draws all
  of these, plus a control character and a multi-byte character.

## Phase 4 (2026-11-19, in progress: waiting on group 1's phase 4)

### What changed

- **`ultragraphdb_tool_toml`.**
  - `utils/array.rs` scans an array in one bounded pass. It refuses, by name:
    - an array the line ends inside, a comment counting as the end: multi-line arrays;
    - a `[` inside an array: nested arrays;
    - any value other than a basic string, a `"""` string among them: arrays of values other than basic strings.
  - A comma missing, doubled or before the first string is refused as a malformed array.
  - `TomlDocument::strings` reads an array of strings.
- **`ultragraphdb_common_service_config`.** `ComputeTable::read` takes `compute.advertised_address` and `compute.tags`.
  `tags()` gives the strings in the order written, or `query` alone when the file names none.
- **`ultragraphdb_common_config_check`.**
  - `utils/compute_check.rs` holds the Compute check, called from `cross_checks` after the Tables check. It reports each
    broken rule once per instance.
  - Two instances advertising one address are compared only when the address is well formed. An address no Join takes
    identifies no node.
  - The 256-tag bound counts every tag an instance carries, `query` included, and is reported on the instance from which
    the target passes it.
  - `merge` renders an array on one line, and the parser's refusal names arrays of strings in its text.
- **Profiles.** Each profile's compute instance names `compute.advertised_address`:
  - `dev` and `dev-net`: `tcp://127.0.0.1:7080`;
  - the chart's `kube`: `tcp://compute-0.compute.ultragraphdb.svc.cluster.local:7080`. The chart's `profile.yaml`
    replaces the namespace and domain in it, as it does in every address.
- **Harnesses.**
  - `ultragraphdb_tests`' `compute_on_one_host` advertises its client address. That reaches `compute_tests`,
    `storage_tests` and `ultragraphdb_tests`' own battery. `one_host_tests` now names `compute.role_address`, instead
    of every `compute.` setting, as what compute does not hold.
  - The compute fixtures of `ultragraphdb_config_tests` and of `ultragraphdb_common_config`'s tests advertise an address.
  - `scripts/bench_cluster.sh` advertises `tcp://$F:7080`.
  - `supervisor_tests` and `cluster_local.sh` take their settings from the profiles and the chart.
- **Phase 5.**
  - `fuzz/ultragraphdb_tool_toml/fuzz_targets/document.rs` reads and rewrites arrays.
  - `testdata/fuzz_seeds/document/settings-compute-arrays.toml` is the array seed. The seeds test counts the valid
    documents and that seed.
  - `cargo +nightly fuzz build --fuzz-dir ultragraphdb_tool_toml document` builds.
  - `fuzz/Cargo.lock` gains the wire edge.
- **`AGENTS.md`.** The rows of `tool_toml`, `common_service_config` and `common_config_check` now describe the arrays,
  `ComputeTable` and the Compute check.

### One test restated

`compute_table_tests::test_every_problem_of_the_table_is_listed` listed the two wrong-kind refusals alone. The reader
lists a setting of the wrong kind a second time as unread. It does so for every setting of every table, so the test
now pins that the first two entries are the two wrong-kind refusals.

That double listing is the crate's behaviour from before this group, and it is left as found.

### Status

| Target | Status |
|---|---|
| `tool_toml` unit, `property` and `bdd` | pass |
| `service_config` unit, `property` and `bdd` | pass |
| `config_check` | waits on the wire's `is_advertised_address` and `is_tag`, still `unimplemented!()` |
| `ultragraphdb_common_config` | waits on the same |
| `ultragraphdb_tests:unit` | 37 of 38 pass; `test_a_config_folder_passes_the_config_check` waits on the same |

Every `check_target` over a compute instance reaches those predicates. Until group 1's phase 4 lands, the config
service and its CLI panic on any target, so no battery that starts the config service can pass.

## Checkpoint B (2026-11-19): the gate once group 1 landed `is_advertised_address` and `is_tag`

| Gate | Result |
|---|---|
| `tool_toml` unit, `property` and `bdd` | pass |
| `service_config` unit, `property` and `bdd` | pass |
| `ultragraphdb_common_config` unit and `bdd` | pass |
| `ultragraphdb_tests:unit` | 38 of 38 pass |
| `config_check` unit and `bdd` | pass |
| `config_check:property` | 11 of 12 pass. L2.5 fails: group 1's `Join::frame` for a compute Join still checks nothing, so it builds `tcp://h:0`, which the Compute check refuses |
| `ultragraphdb_config_cli` over `dev`, `dev-net` and the chart's `kube` | each passes |
| `make build` | passes |
| the Clippy aspect over the changed packages, and rustfmt | clean |
| `config-integration-test` | passes (`ultragraphdb_config_tests:bdd`) |
| `storage-integration-test` | 15 of 16 targets fail, all for one reason (below) |
| `compute`, `supervisor` and `cluster` groups | not run: each starts a storage process, which meets the same stub |

**Why the storage group fails.** Every storage process fails its readiness wait. Its log shows `JoinView::state` panicking with
`not implemented` (`ultragraphdb_protocol_wire/src/types/join_view/mod.rs:51`), once per attempt to join. Group 1's edit to
`ultragraphdb_common_system/src/types/system_session/mod.rs`, `joined`, calls `join.state()` on every Join, a storage
Join's included, so the system group's session panics, closes the connection, and the storage process retries.
`bdd_quad_reads_read_kernel`'s timeout is the same wait, repeated. This group does not work around it: it waits on group 1.

### The gate after group 1 fixed `JoinView::state` (2026-11-19)

Group 1 gave `JoinView::state`, `advertised` and `tags` their bodies.

The integration groups were run by tag in `make test`'s order.

- **storage:** 15 of 15 targets pass.
- **compute:** 20 of 21 pass.
  - `bdd_role_binaries_role_binaries` failed in "A lost dependency exits with its code": compute exited with code 69 before its `/ready`.
  - It passed on its one rerun, run alone.
  - The scenario gives compute an 800 ms `join_deadline_ms`, and the first run shared the machine with the group's 20 other targets. That timing under load is the likely cause.
  - It does not involve this group's settings: compute reads its `[compute]` table and uses neither setting before group 3. The flake is recorded here, not fixed.
- **supervisor:** `image_bdd` failed in "The same frames cross TCP".
  - Cause: this group's profile change. The harness's `over_three_hosts` rewrites every `tcp://127.0.0.1:` in `dev-net` to `tcp://0.0.0.0:`, which made compute advertise the wildcard. The Compute check rightly refused it, and the config service stopped.
  - Fix, in `ultragraphdb_supervisor_tests/tests/images.rs`: the rewrite now maps compute's advertised `tcp://127.0.0.1:7080` to its container's alias, `tcp://compute:7080`, as it already maps the storage container's addresses to `storage`.
  - The group then passed, 2 of 2.
- **cluster:** 40 of 40 targets pass.

The Clippy aspect over every changed package is clean, and so is rustfmt.

`config_check:property` passes 12 of 12 once group 1 landed the five-section Join and its compute builder's refusals (L2.5).
