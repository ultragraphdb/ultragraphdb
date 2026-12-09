# Change: A replication crate, longshore_vsr

## Why
A program that keeps state on several machines needs its copies to agree
on one order of writes and to survive the loss of some of them. UltraGraphDB
needs it for its partitions, metadata group and sequencer (stage 8), and
nothing in longshore offers it. Building it inside the database would tie
a general mechanism to one user and test it only through the database.
`openspec/design/VSR Distribution Protocol.md` designs it as a crate of
longshore, generic over what its entries mean, and
`openspec/design/vsr-checking.md` designs how it is checked. This change
builds the base protocol of that design.

## What Changes
- New crate `longshore_vsr`, `publish = false` and not re-exported by the
  `longshore` facade until gate G1 passes (`verify-vsr`, a later change):
  - **Groups** of `2f + 1` replicas, or of one, many groups to a core,
    driven from the core's one thread over `Io`, planned at build
    (`VsrConfig::plan`) and driven like `Files` and `Net`.
  - **One deterministic state machine**: the whole protocol is one
    function from a replica's state and an input (a message, a tick, a
    journal completion, a call) to outputs (messages, journal requests,
    events), with no I/O, no clock and no source of randomness, so the
    code that ships is the code that is model-checked and stress tested
    from a seed.
  - **Viewstamped Replication** as VR Revisited specifies it: normal
    operation, view change, recovery with a nonce, state transfer, and
    **reconfiguration**: replicas joining, leaving and being replaced, and
    a group growing or shrinking, while it serves, with learners to keep
    the pause short;
    with prepares pipelined, the commit number carried in every prepare,
    a view change carrying headers rather than whole logs, and a lagging
    replica fetching only what it lacks, found by the parent chain.
  - **Acknowledgement from memory, bounded.** The primary acknowledges op
    `p` only while the log from `durable`'s end to `p`'s end holds at most
    `W` bytes; `W = 0` acknowledges from a quorum's
    disks. Fast and guarded modes after SAUCR, a mode marker synced before
    a replica acts under a mode, and recovery chosen by that marker. `W`
    defaults to 0 and stays there until `verify-vsr` passes G1.
  - **The application's seam:** an entry format extending
    `longshore_wal`'s `Format` with the protocol's fields; a state machine
    the replica hands committed entries to in order; checkpoints the
    application reports and transfers in chunks; no I/O in any of them.
  - **The journal** is a `longshore_wal` log per replica, one set of logs
    a core, so one sync covers every group of the core. A restart's report
    from the log decides recovery: a replica with a corrupt entry recovers
    and repairs it before it votes.
  - **The protocol core is a value**, with no I/O, so stateright clones
    and checks the same replicas the kernel runs.
  - **The bus**: a trait that promises only that messages may be lost,
    duplicated, reordered or delayed, never altered unnoticed, so every
    message the protocol waits on is resent on a timer;
    `NetBus<T: Transport>` over `longshore_tcp` with any of its
    transports, and `LocalBus` for replicas on one thread; one conformance
    suite for every bus.
  - **A declared loss**: a group that cannot recover stops, reports what it
    knows, and serves again only when an operator declares the loss on the
    replica chosen as the source.
- **Proofs** (`update-statechart-proofs`): the replica's chart written in
  Lean and its declaration generated; T1 to T11 proved in Lean over a model
  of the group, for every run and size; the protocol's rules proved of the
  chart's rows; every step the checks take replayed against the model.
- **Checks** (`vsr-checking.md`, planned in `vsr-verification.md`): types
  that leave wrong states unrepresentable; a stress simulator that drives the real
  replicas from a seed; stateright's actor model over the real
  replicas, in small bounded models, with the theorems as properties and
  the replica's statechart as the coverage map; longshore's explorer for
  the driver; deliberate bugs each found; `cargo-mutants` over the crate;
  the allocation guard; a real-kernel self-check (`vsr_uring`).
- **Deterministic performance properties**, held as tests on the
  simulator: messages and bytes per entry, round trips to an
  acknowledgement, syncs per barrier, no copy of a body, no allocation.
- **Measured** (X4 of the design note): the protocol's cost in CPU and bytes
  per entry, disk acknowledgement against memory acknowledgement, on one
  host over Unix sockets with injected delay; a first latency figure on a
  DGX Spark pair, deciding nothing; `docs/vsr.md`.
- **Not in this change:** the fast path after CURP (gate G2, its own change
  after G1); a latest-state read on a primary (by a round of messages
  when a user needs it, never a lease); flexible quorums; measuring G1 on
  real nodes (`verify-vsr`); a client table for exactly-once, which stays
  the application's.

## Impact
- Affected specs: `replication` (ADDED); `model-checking` (ADDED:
  replication model-checked).
- Depends on: `update-statechart-proofs` (charts in Lean, the emitter,
  refinement, counting at scale); `add-wal` (the journal), amended by this change with a log
  identity the user gives, shared by a group's replicas, and `reset`, which
  continues a log after a checkpoint it never held; and `add-statechart`
  (the `statechart!` declaration of the crate `longshore_statechart`, done
  and archived on 2026-12-08).
- UltraGraphDB, outside this repository: its Round frame needs the group,
  commit and epoch fields the note lists.
- Affected code: new `crates/longshore_vsr`; the workspace `Cargo.toml`;
  `scripts/test-explore.sh`, `scripts/test-linux.sh`,
  `scripts/test-mutants.sh`; `crates/longshore-bench`; `docs/vsr.md`;
  `openspec/project.md` (the crate list).
