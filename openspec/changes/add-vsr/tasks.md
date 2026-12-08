Each group ends with a review of its own diff; its findings are fixed before
the next group starts. The no-mistakes gate runs once, at the end of the
change. `add-wal` is done first, with the given identity and `reset` this
change needs. `add-statechart` is done first if it can be; if not, the
replica starts as hand-written dispatch with the same states and marks
(design, *Decisions*) and moves to the declaration when it lands.

## 0. The contract
- [ ] 0.1 `design.md`: the replica's statechart in full; each message's header fields and body; the state tables of a replica and of a group; an answer for every bound that can be reached, completing V1 to V17, T1 to T11 and the driver's contract
- [ ] 0.2 Independent review of the contract, V7 to V9 above all; corrections made there first, and in `openspec/design/VSR Distribution Protocol.md` and `vsr-checking.md` where the review changes the contract (both already brought in line with this proposal on loom)

## 1. The crate
- [ ] 1.1 `crates/longshore_vsr` (Apache headers, workspace lints, `publish = false`, not in the facade); `openspec/project.md`'s crate list
- [ ] 1.2 `VsrSizes`, `VsrConfig::plan` over the bus's and `Logs`' plans, with typed refusals
- [ ] 1.3 `vsr::Format`, the default format, checks of every message before use
- [ ] 1.4 The bus trait, `LocalBus` with drops, duplicates, reordering and delay, and the conformance suite
- [ ] 1.5 Review of group 1

## 2. The protocol core, a value
- [ ] 2.0 `step`: the inputs and outputs of V16, ticks, timeouts with backoff and seeded jitter, the nonce in the record; a test that two replicas given the same inputs agree byte for byte
- [ ] 2.1 The replica's states and dispatch (`statechart!`, or the fallback); normal operation, the pipeline, `Apply`, the exposure bound in bytes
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
- [ ] 4.1 The actor models of `vsr-checking.md` over the protocol core, with T1 to T11, each model's reachability properties, and coverage of the statechart by their union; the models of a reconfiguration among them (`replace`, `grow_shrink`, `reconfigure_view_change`, `learner`)
- [ ] 4.1b The stress simulator: the real replicas of several groups driven from one seed, with messages lost, duplicated, reordered and delayed, crashes with and without memory, disk faults and membership changes; T1 to T11 after every step; each replica run twice to check it is deterministic; a failing run replayed from its seed; fuzz targets for every message's parser
- [ ] 4.2 The driver's exploration on the simulator, items 1 to 4 of the driver's contract; item 5 by the conformance suite on `SimIo`, `PosixIo` and `UringIo`
- [ ] 4.3 Deliberate bugs (`--cfg longshore_mutant`), each found; `cargo-mutants` over the crate in `scripts/test-mutants.sh`
- [ ] 4.4 The allocation guard; `vsr_uring` in `scripts/test-linux.sh`: three replicas over TCP and Unix-domain sockets on one host, on `io_uring` and `epoll`
- [ ] 4.5 Review of group 4

## 5. Measurement and documentation
- [ ] 5.1 X4 of the note: CPU and bytes per entry, `W = 0` against `W > 0`, on one host over Unix-domain sockets with injected delay; a first latency figure on the Spark pair, stated as deciding nothing; results in `bench/results/`
- [ ] 5.2 `docs/vsr.md`: the API, sizing, the format, the failure model and what it promises, modes and `W` with its default and why, recovery, membership changes and how an operator runs one, a declared loss, how an application gets exactly-once, what the crate does not do
- [ ] 5.3 Review of group 5
