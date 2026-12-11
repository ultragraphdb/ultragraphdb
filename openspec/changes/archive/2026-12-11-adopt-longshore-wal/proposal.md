## Why

carverauto/longshore#96 moves the write-ahead log that longshore built (`longshore_wal`, OpenSpec change `add-wal`,
archived there on 2026-12-07) and the VSR plan written on it (`add-vsr`) out of longshore, which keeps only generic I/O.
Both belong to UltraGraphDB: the ordered-log interface of `write-ahead-log` has the WAL as its local implementation and
VSR as its stage-8 one. They arrive with their history, built on longshore's generic crates, which UltraGraphDB takes for
the first time.

A draft: its name and its place in the stage scheme are the maintainer's.

## What Changes

- `ultragraphdb_transactions/ultragraphdb_transactions_wal`: the WAL, as `longshore_wal` was at the move, with its tests,
  explorations, 21 deliberate bugs, property tests, fuzz targets (`fuzz/ultragraphdb_transactions_wal`) and real-kernel
  program (`wal_uring`). Its contract is its
  `docs/add-wal/design.md`; its requirements as longshore held them are `docs/requirements.md`.
- `ultragraphdb_bench/ultragraphdb_transactions_wal_bench`, a group folder of its own: the log's benchmark, `wal_bench` as
  it was, named for its crate, since `ultragraphdb_tool_bench` builds a `wal_bench` of its own; its measurements
  (`bench/results/`) and the script that took them (`bench/spikes/batch.sh`).
- Edition 2024, the workspace's lint set, its rustfmt style, a `BUILD.bazel`; nothing it does changes.
- The first dependencies on longshore: `longshore_common`, `longshore_crc`, `longshore_file` and `longshore_explore` (the
  explorer, never published), as git dependencies on carverauto/longshore `main`, pinned in `Cargo.lock`; and
  `ultrastate_graph` from ultrastate.
- `scripts/explore.sh` and `make explore`: the WAL's explorations and its deliberate bugs. `.cargo/mutants.toml`: the
  WAL's equivalent mutants, with their arguments.
- `openspec/changes/add-vsr` and the notes `openspec/designs/VSR Distribution Protocol.md`, `vsr-checking.md`,
  `vsr-verification.md`, with `longshore_vsr` named `ultragraphdb_cluster_vsr` and `longshore_wal`
  `ultragraphdb_transactions_wal`.
- Not in this change: replacing `ultragraphdb_transactions_log` (compio) with the WAL behind the ordered-log interface.

## Impact

- Specs: `pooled-log` (new).
- Code: a new crate and fuzz package; root and fuzz `Cargo.toml`, `Cargo.lock`, `.cargo/mutants.toml`, `makefile`,
  `ATTRIBUTION.md`.
