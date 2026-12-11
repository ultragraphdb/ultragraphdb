Each group ends with a review of its own diff; its findings are fixed before
the next group starts. The no-mistakes gate runs once, at the end of the
change. Stage 6.4 is complete first (task 0.5); `ultrastate_graph`'s
`statechart!` is a dependency already. Tests are written before the code
they hold, in the order of `openspec/designs/vsr-verification.md`, *The
order of work*, and every group runs `openspec/protocols/tdd-protocol.md`'s
five phases in order: (1) its surface compiling with `unimplemented!()`
bodies; (2) its suite written and seen to fail for that reason: the
change's scenarios verbatim as Gherkin in the crate's `features/`, run by
its `bdd` target, unit tests mirroring `src/` in `unit`, laws as Hegel
property tests in `property`, every test returning
`ultragraphdb_tool_bdd::TestResult`; (3) the suite's inputs reviewed;
(4) the code, judged by the suite alone; (5) `scripts/mutants.sh
ultragraphdb_cluster_vsr --diff <base>` and, for a group decoding bytes
from a peer or the disk, its fuzz targets. Bazel is the build of record: a
group is done when `make test` passes. `make test` runs the fast checks:
`unit`, `property`, `bdd`, the allocation guard, and the models' and the
stress simulator's short seeded runs within the per-pull-request budget of
`vsr-verification.md`; `make explore` (`scripts/explore.sh --mutants`) runs
the rest: the models' full runs, the driver's exploration, the deliberate
bugs and the long stress campaigns (decided 2026-12-11).

## 0. The contract
- [ ] 0.1 `design.md`: the replica's statechart in full; each message's header fields and body; the state tables of a replica and of a group; an answer for every bound that can be reached, completing V1 to V17, T1 to T11 and the driver's contract
- [ ] 0.2 Independent review of the contract, V7 to V9 above all; corrections made there first, and in `openspec/designs/UltraGraphDB Distribution Protocol.md` and `vsr-checking.md` where the review changes the contract (both already brought in line with this proposal on Loom, and with the second review against VR Revisited, F1 to F16)
- [ ] 0.3 `vsr-verification.md` reviewed: the replica's chart as the contract's, its compile-time rules, the order of work, the budgets B1 to B3 (accepted as starting budgets, set again relative to the first measurements if those diverge), the time budgets of the checks on CI
- [ ] 0.4 Before group 4, a change of its own to `ultrastate_graph` (in ultrastate, group 1 of `add-core-generation`): coverage counters sharded per thread, and no counting in explored builds (`vsr-verification.md`, *The cost of checking at scale*)
- [ ] 0.5 The prerequisite complete: stage 6.4 of `ROADMAP.md`, `ultragraphdb_transactions_wal` the database's log behind `OrderedLog` on longshore's `Io`, and stages 6.5 to 7.5 before this one
- [ ] 0.6 `ultragraphdb_transactions_wal`'s log identity given by its user and `reset` held to V3 and V9 by tests of their own (a group's replicas sharing one identity; a log continued after a checkpoint it never held); anything missing added to the log test first, with its scenario in its `features/`

## 1. The crate
- [ ] 1.1 `ultragraphdb_cluster/ultragraphdb_cluster_vsr`, a member through the `ultragraphdb_cluster/*` glob: `AGENTS.md`'s layout (errors as `FooError(pub FooErrorEnum)` in `src/errors/`, one type a module in `src/types/`, traits in `src/traits/`, tests mirroring `src/`), the Apache header of `AGENTS.md` *Attribution*, the workspace lints, no `unsafe` and no macros in `src/`; its `BUILD.bazel` with `unit`, `property` and `bdd`; `longshore_tcp` (and `longshore_tls` if the bus's TLS takes it) at longshore's pinned `rev` and `stateright` in `[workspace.dependencies]`; its rows in `AGENTS.md`'s crate table and external dependency table
- [ ] 1.2 `VsrSizes`, `VsrConfig::plan` over the bus's and `Logs`' plans, with typed refusals
- [ ] 1.3 `vsr::Format`, the default format, checks of every message before use
- [ ] 1.4 The bus trait, `LocalBus` with drops, duplicates, reordering and delay, and the conformance suite
- [ ] 1.5 Review of group 1

## 2. The protocol core, a value
- [ ] 2.0 `step`: the inputs and outputs of V16, ticks, timeouts with backoff and seeded jitter, the nonce in the record; a test that two replicas given the same inputs agree byte for byte
- [ ] 2.1 The replica's states and dispatch (`statechart!`), its drawing rendered on demand from the declaration and kept as no file, the protocol's rules on its graph as `const` checks with a refused fixture each; normal operation, the cumulative rows, the pipeline, `Apply`, the exposure bound in bytes, a rising `flushed` reported
- [ ] 2.2 Modes, each replica's own, and the marker in the record area
- [ ] 2.3 Retransmission on timers; idempotence; older views ignored
- [ ] 2.4 View change with the last `pipeline` headers; the vote withheld over a corrupt entry
- [ ] 2.5 Recovery by the marker and the log's report; the three ways a replica's log is made
- [ ] 2.6 Catching up, `repair`, state transfer with `reset`, trimming
- [ ] 2.7 A declared loss
- [ ] 2.7b Membership (V17): `Reconfigure`, epochs in every message, `transitioning`, `StartEpoch` and `EpochStarted`, the new epoch in view 0, replicas retiring and their logs removed, learners, the view change and recovery during a reconfiguration
- [ ] 2.8 Review of group 2

## 3. The driver
- [ ] 3.1 The turn: completions (storage first), journal requests to the core's `Logs` set, timers from the driver's clock; a poisoned set reopened
- [ ] 3.2 `NetBus<T: Transport>`: framing from the format, one connection per endpoint pair, the lower identity connecting, receive mode and TLS per peer
- [ ] 3.3 Review of group 3

## 4. Checks
- [ ] 4.1 The actor models of `vsr-checking.md` over the protocol core (`vsr_model`, run by `scripts/explore.sh`), with T1 to T11, each model's reachability properties, and coverage of the statechart by their union; the models of a reconfiguration among them (`replace`, `grow_shrink`, `reconfigure_view_change`, `learner`)
- [ ] 4.1b The stress simulator: the real replicas of several groups driven from one seed, with messages lost, duplicated, reordered and delayed, crashes with and without memory, disk faults and membership changes; T1 to T11 after every step; each replica run twice to check it is deterministic; a failing run replayed from its seed; fuzz targets for every message's parser in `fuzz/ultragraphdb_cluster_vsr`, run by `scripts/fuzz.sh`, seeded from the crate's `testdata/fuzz_seeds/`
- [ ] 4.1c The deterministic performance properties P1 to P9 of `vsr-verification.md` as tests on the simulator
- [ ] 4.2 The driver's exploration on the simulator (longshore's explorer, `--cfg longshore_explore`), items 1 to 4, 6 and 7 of the driver's contract; item 5 by the conformance suite on `SimIo`, `PosixIo` and `UringIo`
- [ ] 4.3 Deliberate bugs (`--cfg longshore_mutant`), each built into a library of its own and found by its target `vsr_mutant_<bug>`, as the WAL's `wal_mutant_<bug>`, in `scripts/explore.sh --mutants`; `scripts/mutants.sh ultragraphdb_cluster_vsr --diff <base>` over the crate, equivalent mutants recorded in `.cargo/mutants.toml`
- [ ] 4.4 The allocation guard (`vsr_alloc`, `longshore_common`'s `alloc_guard`); `vsr_uring`, a static `aarch64-unknown-linux-musl` binary Bazel builds, run on a Linux kernel as `wal_uring` was, its io_uring use confirmed by the kernel's tracepoints: three replicas over TCP and Unix-domain sockets on one host, on `io_uring` and `epoll`
- [ ] 4.5 Review of group 4

## 5. Measurement and documentation
- [ ] 5.1 X4 of the note, by the benchmark crate `ultragraphdb_bench/ultragraphdb_cluster_vsr_bench`: CPU and bytes per entry, `W = 0` against `W > 0`, on one host over Unix-domain sockets with injected delay; a first latency figure on the Spark pair, stated as deciding nothing; results in its `bench/results/`
- [ ] 5.2 The crate's `docs/vsr.md`: the API, sizing, the format, the failure model and what it promises, modes and `W` with its default and why, recovery, membership changes and how an operator runs one, a declared loss, how an application gets exactly-once, how it keeps applying deterministic (VR Revisited 4.4: values it would read from a clock or a random source are chosen before the entry is submitted and carried in it), what the crate does not do
- [ ] 5.3 Review of group 5
