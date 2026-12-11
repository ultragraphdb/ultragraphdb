# Change: A replication crate, ultragraphdb_cluster_vsr

## Why
A database that keeps state on several machines needs its copies to agree
on one order of writes and to survive the loss of some of them. Every
group of UltraGraphDB behind the ordered log (`OrderedLog`,
`ultragraphdb_traits_log`) has one replica today: each partition, the
system group's two state machines (the metadata group and the sequencer)
and the config service. `openspec/designs/UltraGraphDB Distribution
Architecture.md` makes each a group of replicas by Viewstamped Replication
over the log's interface; `openspec/designs/UltraGraphDB Distribution
Protocol.md` designs that protocol, and `openspec/designs/vsr-checking.md`
designs how it is checked. This change builds the base protocol of that
design as a crate of this repository. The database is its only user; the
crate stays generic over what its entries mean, so it is tested alone, as
`ultragraphdb_transactions_wal` is.

The change was written in carverauto/longshore as `add-vsr`, for a crate
of longshore, and arrived here with longshore#96.

## Where it sits
Stage 8 of `ROADMAP.md`, *Clustering with VSR replication in a single
container for the DeepBrain MVP*. The stages run in the order of the
table: it starts once stage 6.4 (the pooled WAL behind `OrderedLog`, on
longshore's I/O) and the stages before 8 (6.5, 6.6, 6.7, 7 and 7.5) are
complete. It builds the crate, its checks and its measurement on one
host. Putting the database's groups on it (the `dev-ha` profile of groups
of three in one container, compute learning a group's view, the open
items of the architecture's stage 8 in *The path*) is a later stage-8
change. Stage 10's `verify-vsr` takes the replicas to separate nodes and
measures gate G1 there.

## What Changes
- New crate `ultragraphdb_cluster_vsr` (`ultragraphdb_cluster/ultragraphdb_cluster_vsr`):
  - **Groups** of `2f + 1` replicas, or of one, many groups to a core,
    driven from the core's one thread over longshore's `Io`, planned at
    build (`VsrConfig::plan`) and driven like longshore's `Files` and
    `Net`.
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
    `ultragraphdb_transactions_wal`'s `Format` with the protocol's fields; a state machine
    the replica hands committed entries to in order; checkpoints the
    application reports and transfers in chunks; no I/O in any of them.
  - **The journal** is an `ultragraphdb_transactions_wal` log per replica, one set of logs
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
- **Checks** (`vsr-checking.md`, planned in `vsr-verification.md`): the
  protocol's rules on the replica's statechart checked when the crate
  compiles, and types that leave wrong states unrepresentable; a stress simulator that drives the real
  replicas from a seed; stateright's actor model over the real
  replicas, in small bounded models, with the theorems as properties and
  the replica's statechart as the coverage map; longshore's explorer for
  the driver; deliberate bugs each found; `scripts/mutants.sh` over the
  crate; the allocation guard; a real-kernel self-check (`vsr_uring`).
- **Deterministic performance properties**, held as tests on the
  simulator: messages and bytes per entry, round trips to an
  acknowledgement, syncs per barrier, no copy of a body, no allocation.
- **Measured** (X4 of the protocol note) by the benchmark crate
  `ultragraphdb_bench/ultragraphdb_cluster_vsr_bench`: the protocol's cost in CPU and bytes
  per entry, disk acknowledgement against memory acknowledgement, on one
  host over Unix sockets with injected delay; a first latency figure on a
  DGX Spark pair, deciding nothing. The crate's guide, `docs/vsr.md`.
- **Not in this change:** the fast path after CURP (gate G2, its own change
  after G1); a latest-state read on a primary (by a round of messages
  when a user needs it, never a lease); flexible quorums; putting the
  database's groups on the crate and the Round frame's group, commit and
  epoch fields (a later stage-8 change); measuring G1 on real nodes
  (`verify-vsr`, stage 10); a client table for exactly-once, which stays
  the application's.

## Impact
- Affected specs: `replication` (ADDED); `model-checking` (ADDED:
  replication model-checked).
- Prerequisite: stage 6.4, which makes `ultragraphdb_transactions_wal` the
  database's log behind `OrderedLog` on longshore's `Io`.
- Amends `ultragraphdb_transactions_wal` (the journal) with a log identity
  the user gives, shared by a group's replicas, and `reset`, which
  continues a log after a checkpoint it never held. Both were asked of
  the log before the move and are in it now (`docs/wal.md`: `add(class,
  identity)`, `reset`); task 0.6 holds them to V3 and V9 and adds what is
  missing.
- Builds on `ultrastate_graph`'s `statechart!`, already a dependency; its
  coverage counters sharded per thread are a change to ultrastate (task
  0.4).
- Affected code: new `ultragraphdb_cluster/ultragraphdb_cluster_vsr` with
  its `docs/vsr.md`; new `ultragraphdb_bench/ultragraphdb_cluster_vsr_bench`;
  new fuzz package `fuzz/ultragraphdb_cluster_vsr`; `[workspace.dependencies]`
  in the root and `fuzz/Cargo.toml`: `longshore_tcp` (and `longshore_tls`
  if the bus's TLS takes it) at longshore's pinned `rev`, and `stateright`,
  development only, the fork `longshore_explore` builds on;
  `scripts/explore.sh` (the models and the deliberate bugs);
  `.cargo/mutants.toml`; `AGENTS.md`'s crate table and external dependency
  table; `ATTRIBUTION.md` if code is ported.
- Not changed here: `specification/binary_protocol/PROTOCOL.md` §12 and
  every crate of the database's groups, which the later stage-8 change
  takes.
