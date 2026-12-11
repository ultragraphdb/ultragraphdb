## 1. Arrival

- [x] 1.1 Merge the WAL's history (`--allow-unrelated-histories`), its paths renamed to their places here
- [x] 1.2 The crate builds in the workspace: name, git dependencies on longshore and ultrastate, edition 2024, the lint
  set, rustfmt
- [x] 1.3 Its suites pass: units, properties, model, allocation, contract
- [x] 1.4 Its explorations (`scripts/explore.sh`) on macOS: 14 explorations, every state count as in longshore before the move. The deliberate bugs and the Linux container were not run again: the move changed no behaviour, and they passed in longshore
- [x] 1.5 `.cargo/mutants.toml` excludes the same mutants as longshore's did (the comm check)
- [x] 1.6 Both fuzz targets build and run briefly (`scripts/fuzz.sh ultragraphdb_transactions_wal`)
- [x] 1.7 `wal_uring` on a Linux kernel: `ok wal_uring (the log's contract on io_uring and epoll)` with `--posix`,
  2026-12-11, in an OrbStack machine (Ubuntu, kernel 7.2.12-orbstack, aarch64, 8 cores, its pools on btrfs), the binary
  built by Bazel as a static `aarch64-unknown-linux-musl` (`-c opt`). The kernel's io_uring tracepoints saw 3 rings and
  166 requests complete (opens, `FALLOCATE`, `WRITE_FIXED`, `READ_FIXED`, `WRITEV`, 33 `FSYNC`s, closes). A virtual disk
  says nothing of power loss, which the contract does not test; x86_64 was not run
- [x] 1.8 `BUILD.bazel` builds and its tests pass under Bazel (`bazel test //ultragraphdb_transactions/ultragraphdb_transactions_wal/...`: five targets, since 1.14 `unit`, `property`, `bdd`, `wal_model` and `wal_alloc`; `bazel build //...`), with no Cargo-only variable in the crate: `CARGO_BIN_NAME` replaced by each program's `PROGRAM`, the drawing test and `model/log.txt` removed (a snapshot of the declaration, checking no behaviour), the coverage run reading the counters in memory and writing nothing
- [x] 1.9 No `[patch]` table: the longshore crates pinned by `rev` at carverauto/longshore `dab7974f` (its `main`, holding `longshore_explore`) and `ultrastate_graph` at `285bc921`, in the root and fuzz workspaces, as compio is; `MODULE.bazel.lock` refreshed

- [x] 1.10 The incoming tests audited for checks that check nothing, and each finding closed (`tests/README.md`, section 7,
  its last revision): no variable makes a campaign pass without running it; the model judges each appended header, each
  read's place, header and body, a held log's body and a reopened table entry's bounds (C6); the explorations gated on
  `--cfg longshore_explore`; the panic hook and the failures kept made outside the explorer's arena; the property
  tests' model of a truncation
- [x] 1.11 `make explore` through Bazel (`scripts/explore.sh --mutants`, `bazel test --config=explore`): the explorations,
  and each of the 21 deliberate bugs built into a library of its own and found by the check of its rule; all 22
  targets pass on macOS
- [x] 1.12 The benchmark a crate of its own, `ultragraphdb_bench/ultragraphdb_transactions_wal_bench`, its binary named
  as the crate, with its measurements and `bench/spikes/batch.sh`
- [x] 1.13 Seeds for `wal_blocks` (`testdata/fuzz_seeds/wal_blocks/`), written with the crate's own writers by the fuzz
  package's example `wal_blocks_seeds`
- [x] 1.14 The crate's layout conformed to `AGENTS.md`: errors, types and traits one a module, `WalError` and
  `ConfigError` as `FooError(pub FooErrorEnum)`, tests mirroring `src/`, property tests as the target `property`, the
  contract's scenarios as BDD features, tests returning `TestResult`. Also `RefusedError` and `CheckError` in the same
  shape; `raw`, `check` and `machine` private, their items exported from the root (`check_all`, `LIFE_GRAPH`,
  `LIFE_COVER`); the self-check returning `CheckError` in place of panicking, its backend's maker fallible; the rig the
  test targets share as `TestRig` behind the feature `test-utils`. The change's two process scenarios replaced by three
  of behaviour on the simulator (`features/pooled-log.feature`), the process claims kept by `make test` and
  `make explore`. The model's checks still panic, as its explorer catches a panic as a finding

## 2. The VSR plan

- [x] 2.1 `add-vsr` and its three notes moved, with the crates' names changed; `openspec validate add-vsr --strict`
- [x] 2.2 Its place in the stage scheme, decided by the maintainer on 2026-12-11: VSR is built in this repository, as
  `openspec/changes/stage-8-vsr` (renamed from `add-vsr`, rewritten for this repository), in stage 8; a new stage 6.4 puts
  the pooled WAL behind `OrderedLog` on longshore's I/O first; the two protocol notes are one,
  `UltraGraphDB Distribution Protocol.md`
