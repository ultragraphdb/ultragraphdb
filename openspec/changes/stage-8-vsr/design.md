## Context
`openspec/designs/UltraGraphDB Distribution Protocol.md` (the note)
designs replication for UltraGraphDB's groups, Viewstamped Replication over
the ordered log's interface (`OrderedLog`); `openspec/designs/vsr-checking.md`
(the checking note) designs how it is checked. This change builds the base
protocol: everything in the note but the fast path. It is built in this
repository because the database is its only user: its partitions, the
system group's metadata group and sequencer, and the config service each
become a group of replicas. The crate is generic over what its entries
mean, so it is tested alone, as `ultragraphdb_transactions_wal` is, and
the database's groups are put on it by a later stage-8 change. It rests
on `ultragraphdb_transactions_wal` for the journal, as stage 6.4 leaves it,
and on `ultrastate_graph`'s `statechart!` for the replica's dispatch and
coverage.

The design was written in carverauto/longshore as `add-vsr`, for a crate
of longshore, and moved here with longshore#96; *Questions settled* records
what the move decided (2026-12-11).

The first draft of this design was evaluated against the elements of
thought and the intellectual standards of Paul and Elder's *Miniature
Guide to Critical Thinking*; *Evaluation* at the end lists the findings
and where each is met.

## What was read for it
- *Viewstamped Replication Revisited* (Liskov and Cowling, 2012,
  MIT-CSAIL-TR-2012-021; `ATTRIBUTION.md`'s `vsr`), in full: sections 4 (the protocol), 5 (logs,
  checkpoints, state transfer, smaller view-change messages), 7
  (reconfiguration) and 8 (why it is correct), which the contract cites by
  number.
- TigerBeetle's `src/vsr.zig`, `src/vsr/replica.zig` (its beginning),
  `message_header.zig`, `superblock.zig` and `docs/internals/vsr.md`,
  `vopr.md`: a production implementation. Taken from it: the replica
  generic over its bus, storage, time and state machine so that a
  simulator drives the real code from one seed; time counted in ticks;
  timeouts with backoff and jitter from a seeded generator; headers that
  chain by a parent checksum; a view change that carries headers; the
  view and the view of the log kept apart. Its reconfiguration is not
  implemented (its header keeps an `epoch` that must be 0), so that part
  rests on the paper.
- "Implementing Viewstamped Replication protocol" (distributed-computing-
  musings.com, 2023): a Go implementation of the basic protocol over real
  processes, without recovery by nonce or a testable core. It confirms
  the shape of normal operation and adds nothing the paper lacks.
- "Understand Viewstamped Replication with Rust, Automerge, and TLA+"
  (Medium) could not be fetched and was not read.

## Goals / Non-Goals
- Goals: groups of replicas that agree on one log of opaque entries by
  Viewstamped Replication; **the whole protocol one deterministic state
  machine**, so that it is model-checked and stress tested as it ships;
  membership that changes while the group serves: replicas joining,
  leaving and being replaced, and the group growing or shrinking;
  acknowledgement from memory under a bound `W`, with `W = 0` the default;
  no acknowledged entry lost while the failure model holds (V2), and no
  loss silent; many groups to a core on one thread; any bus; checked
  against the theorems within stated bounds, with every transition of the
  replica's graph reached.
- Non-Goals: the fast path; latest-state reads; a client table; flexible
  quorums; measuring G1 on real nodes (`verify-vsr`, stage 10);
  protocol-aware recovery beyond what V9 states; putting the database's
  groups on the crate and simulating the database across nodes, which are
  the later stage-8 change's.

## Alternatives considered
| Option | Why not, or why |
|---|---|
| Raft | Raft's safety argument rests on a server persisting a log entry before acknowledging it and its vote before granting it. Acknowledging from memory breaks the first, and Raft has no protocol for a server that restarts without what it acknowledged. |
| Multi-Paxos | The same reliance on durable acceptor state; no recovery for an amnesiac acceptor. |
| VR Revisited (chosen) | No disk write on the normal path, and recovery with a nonce for a replica that restarts without its state: the two things acknowledgement from memory needs. TigerBeetle runs it at speed. |
| A thread a group | Simpler per group, but cores multiply by groups; this repository drives everything of a core from one thread (`AGENTS.md`: thread per core). |
| Whole logs in `DoViewChange` (VR Revisited) | Unbounded messages; replaced by the last `pipeline` headers (V7). |

## Decisions
- **The protocol is one deterministic state machine.** A replica's
  protocol state is a plain value: epoch, view, positions, mode, the
  configuration, the headers it holds, and handles to the entries it
  holds, never the entries' memory, a backend or a file. Everything that
  happens to it is an input to one function, `step`, and everything it
  wants done is an output (V16). It reads no clock and draws no random
  number: time comes in as ticks, a nonce is a counter kept in its
  record, and the jitter of its timeouts comes from a generator seeded by
  its settings. So the same inputs give the same outputs, a run is
  replayed from its seed, and the code that ships is the code that
  stateright explores and the stress simulator drives
  (`vsr-checking.md`). The driver alone touches a bus, an `ultragraphdb_transactions_wal`
  set and `Io`.
- **The replica is a statechart.** Its states, transitions and branches are
  one `statechart!` declaration (`ultrastate_graph`'s, built by ultrastate's
  `add-statechart`, done), which gives
  the dispatch, the coverage marks and the drawing that is reviewed. The
  declaration proposed for task 0.1, the rules of the protocol checked on
  its graph when the crate compiles, and how the chart and the types keep
  wrong states unrepresentable, are in
  `openspec/designs/vsr-verification.md`.
- **One journal set a core.** Every replica on a core keeps its log in the
  core's one `Logs` set, so one sync covers every group of the core. The
  same set's poisoning takes every replica of the core down together,
  which is one replica of each group (V2).
- **`W = 0` by default.** Memory acknowledgement ships as a setting and
  becomes a default only when `verify-vsr` passes G1.
- **Membership changes replace fixed members.** The architecture note
  states that a group's members are fixed. V17 replaces that rule: a
  group's replicas join, leave and are replaced while it serves. The
  architecture note is brought in line by its owner, not by this change.

## The contract

### V1 Layer and plan
`VsrSizes` names the groups a core hosts, each with its replicas'
endpoints, `f`, `W` (bytes), pipeline depth, largest entry, and timers.
`VsrConfig::plan(limits, sizes)` plans the bus's share, the `Logs` set
(`ultragraphdb_transactions_wal`), the replicas' tables, the held entries,
the buffers for fetches, view changes and checkpoint chunks, and refuses at
plan time what does not fit. `Replicas::new`, `on_completion`, `poll`,
`next_event`, as longshore's `Files` and `Net`. Nothing is allocated after
build. The crate offers no API across threads: an application on another
core reaches a replica through its own queue to the replica's core, which
that application checks with Loom (`tdd-protocol.md`: a type sharing state
across threads has a Loom model), so this change adds no Loom model.

### V2 The failure model
A replica fails by crashing, losing its memory, or by its disk losing or
corrupting what it held; it never lies. Messages may be lost, duplicated,
reordered or delayed (V12). A replica whose disk lost an entry it had
reported flushed counts as failed until that entry is repaired. The
guarantees hold while at most `f` replicas of a group have failed at once
in this sense, and, for acknowledgement from memory, while no `f + 1`
lose their memory before reacting (the note's *The exposure*).

### V3 The format
`vsr::Format: wal::Format` adds where the command, cluster, group, epoch
(the number of the group's configuration, V17), view, commit number and
preparing replica lie. Every message starts with this
header, and its checksum is checked before anything in it is used. A
`Prepare` is an entry, header and body. The log identity of a group's
entries is the group's, given to every replica's log when it is created
(`ultragraphdb_transactions_wal`'s given identity), so a backup appends its primary's entry as
it is. The primary stamps the protocol's fields and seals the entry with
the format, then appends it with `append_sealed`, as every backup does.

### V4 Positions and the exposure bound
`prepared`, `flushed`, `committed`, `durable` as the note defines them;
each only rises within a view's history. A replica's `prepared` in a view
counts only entries that chain to a header of that view's primary (V9),
and its `flushed` only entries of its log as it now stands: a truncation
after op `t` lowers `flushed` to `t` at most, and a `PrepareOk` reports a
`flushed` no higher than its op.

The primary keeps one row for each voting replica of the configuration,
itself among them: the highest op the replica has reported prepared in the
view, and the highest it has reported flushed, each only ever raised. A
`PrepareOk` is cumulative, as in VR Revisited (4.1, step 4): op `n` means
every op up to `n`. `committed` is the `(f + 1)`-th highest prepared op of
the rows, `durable` the `(f + 1)`-th highest flushed one. So a duplicate or
a reordered `PrepareOk` changes nothing, and a learner, which has no row,
is counted in nothing. The rows are cleared when a view starts. In guarded
mode a row's prepared op counts only up to its flushed op (V6).

The primary reports op `p` acknowledged only once it is committed and the
bytes of the log from `durable`'s end to `p`'s end are at most `W`.

### V5 Normal operation
1. `submit(group, entry)` on the primary stamps, seals and appends the
   entry; on any other replica it is refused with `NotPrimary`, naming the
   view's primary as this replica knows it.
2. The primary holds the entry, and sends `Prepare` to every backup; at
   most `pipeline` prepares are uncommitted at once, beyond which `submit`
   refuses with `Full`.
3. A backup takes a `Prepare` of the current view in op order, checks its
   chain, holds it, appends it, and answers `PrepareOk` with its `flushed`;
   in guarded mode only once the entry is flushed. A gap makes it ask the
   primary for what it lacks (`RequestPrepare`); a duplicate is answered
   again; a prepare of an older view is ignored, of a newer view starts
   catching up (V9).
4. A backup whose `flushed` rises past what it last reported sends
   `PrepareOk` again with the new `flushed`, once for each barrier that
   raised it, and answers every `Commit` with a `PrepareOk`. Without the
   first, an entry at `W = 0` that no later prepare follows would wait for
   its acknowledgement for ever, since nothing else carries a backup's
   `flushed`; without the second, an idle primary would hear from no
   backup and take guarded mode (V6), and a lost report would never be
   repaired.
5. When `committed` (V4) passes an entry, the primary hands it to its
   application, and reports it acknowledged under V4.
6. A backup hands an entry to its application once a `Prepare` or `Commit`
   names it committed. An idle primary sends `Commit` at each heartbeat.
7. `Apply` lends the entry from memory while held, or reads it from the
   journal into a planned buffer, and the application releases it.

### V6 Modes and the marker
The primary decides its group's mode by the backups it has heard from
within the peer-missed timeout: fast with more than `f + 1` of the group
reachable, itself counted, guarded otherwise. It names the mode in every
`Prepare` and `Commit`. When it goes guarded it starts its flush and then
sends `Commit` naming the mode to every backup at once, rather than at the
next heartbeat, so the time from a backup's failure to the other backups'
flush is the peer-missed timeout and one one-way delay, with no heartbeat
added. A backup takes the mode its primary names, and
takes guarded mode on its own when it misses the primary. A backup cannot
judge the other backups, which send it nothing, and the bus's link to a
peer core says nothing of one group's replica on it; so the group's mode
is the primary's to decide.

In guarded mode a replica answers `PrepareOk` for an entry only once the
entry is flushed, and the primary counts a row, its own among them, only
through the `flushed` it reported (V4). A guarded commit is therefore on
`f + 1` disks whatever mode a backup believes itself in. With fewer than
`f + 1` reachable nothing commits. A replica that misses a peer starts
flushing before it sends anything else.

The marker ("fast from `p`", "guarded from `p`", "clean") lives in the
replica's record area (`set_record`): "guarded from `p`" is written once
everything through `p` is flushed, "fast from `p`" before the first
`PrepareOk` sent from memory, "clean" at a planned stop after a flush.
A replica acts fast only while its durable marker says fast: it starts
every view guarded, and goes fast only when its primary names fast and
"fast from `p`" has become durable, and only if the primary still has more
than `f + 1` reachable when it does. A group of one is always guarded and
never writes "fast": it acknowledges from its disk.

### V7 View change
As VR Revisited 4.2 and 5.3. A replica that hears nothing from the
primary within the view-change timeout, or that sees a `StartViewChange`
or `DoViewChange` of a later view, advances its view, takes status
`view_change`, and sends `StartViewChange`; from then on it accepts no
`Prepare` of an earlier view, which is what keeps two primaries from
both committing (8.1). On `StartViewChange` from `f` other replicas it
sends `DoViewChange` to the new primary (*Who is primary*, below) with its log view (the last view in which it was normal),
op, commit number and the headers of its last `pipeline` entries, the
only ones that can be uncommitted. Both rounds are kept: the first is
what lets a replica that restarts without its state learn that a view
change was under way (8.2). The
new primary takes the log of the highest log view, then the highest op,
and the highest commit number, from `f + 1` `DoViewChange`s, its own
among them; truncates any divergent suffix of its own, found by the
parent chain; fetches the headers and bodies it lacks from the replica
whose log it chose (`RequestHeaders`, `RequestPrepare`), which holds them,
since a replica that does not sends no `DoViewChange`; and sends
`StartView` with the same headers only once it holds every entry of that
log after its commit number. If it cannot fetch them, the view-change
timeout starts the next view. A backup that takes `StartView` truncates to
the new primary's log where the parent chain shows it diverges, fetches
what it lacks, and sends `PrepareOk` for the entries after the commit
number (4.2, step 5), so the new primary can commit them. The new primary
sends `StartView` again to each backup that has not answered in the view.
A replica with an unresolved corrupt entry among those headers sends no
`DoViewChange` (V9).

**Who is primary.** The primary of view `v` of group `g` is the replica
at index `(v + g) mod n` of its configuration of `n` replicas, where `g` is
the group's number, which every replica's configuration gives it alike.
VR Revisited takes the view number alone (4); the group's number added to
it spreads the groups' primaries over the replicas. A core hosting a
replica of many groups is then primary for about `1/n` of them, not for
all, and the loss of one node pauses only the groups it led, not every
group at once, which taking the view alone would do wherever the
application lists one node first in every group. A new epoch starts in
view 0 (V17), so its primary is the replica at index `g mod n'`.

**The pause.** The primary is a role, not a single point of failure:
whichever replica holds it, `f` failures lose no acknowledged entry (T1,
T4), and a view change gives the role to the next replica in turn. A group
whose primary crashes, with `f + 1` other replicas up and in touch,
commits again within the view-change timeout with its largest jitter and
one tick, three record writes in sequence (the view before
`StartViewChange`, the new primary's log view before `StartView`, a
backup's before its `PrepareOk`), and four one-way delays, six when the new
primary must fetch the log it chose. Only the groups the crashed replica
led pause; the others keep their primary. The simulator holds the bound
as a test (`vsr-verification.md`, P8).

**The view on disk before a message of it.** A replica makes its view
durable in its record before it sends `StartViewChange`, and its view
and log view before it sends `StartView` or its first `PrepareOk` of a
view it has just entered. VR Revisited lets a replica that "records its
state on disk before sending messages" rejoin from its disk (4.3); a
replica that rejoins from its disk here (V8) is such a replica only if its
view is among that state. Without it: a replica sends `StartViewChange`
and `DoViewChange` for view `v + 1`, crashes, rejoins from its disk in
view `v` and answers `PrepareOk` to the old primary, which commits an
entry its delayed `DoViewChange` does not hold; that message then helps
start view `v + 1` without the entry. A `DoViewChange` is sent after the
`StartViewChange` that needed the same record, so it waits for no write
of its own. The cost is two record writes on each replica a view change,
the view and then the log view, off the normal path.

### V8 Recovery
On restart a replica opens its log (`ultragraphdb_transactions_wal`, policy `Report`) and reads
its marker.
- **Guarded or clean, and the log's report has no corrupt hole:** it
  rejoins from its disk as a replica out of touch, in the view and log view
  its record holds (V7), catching up (V9). It trusts its log only up to its
  application's checkpoint and as far as the log chains to a header of its
  view's primary, and reports nothing above that prepared until it has
  verified it, since its record does not hold the commit number and a
  later view may have replaced its suffix (5.2). Any entry it lost in the
  log's unjudged range counts as a disk failure of this replica under V2.
- **Fast, or a corrupt hole:** it takes status `recovering`, sends
  `Recovery` with a fresh nonce and the op of its application's checkpoint
  (5.1), and waits for `f + 1` `RecoveryResponse`s with its nonce from
  replicas whose status is normal in the latest view, the primary among
  them; it neither votes nor answers until then, and then repairs or
  truncates its log to the primary's.
- **The nonce** has two parts: an incarnation, drawn by the driver when the
  replica's log is made and kept in its record, and a counter in the
  record, raised at each start (the paper's second way, 4.3, since the core
  reads no clock). Both are durable before `Recovery` is sent. A
  replacement's log is made anew, so its incarnation differs from its
  predecessor's, and a response to the predecessor's `Recovery` still in
  flight is never taken for one to its own (8.2). The driver's draw is an
  input of the core like any other, so `step` stays deterministic; the
  simulator draws it from its seed.
- A set poisoned by a failed sync is reopened; each of its replicas then
  restarts as above.
- A replica that would be the primary of a view being changed to while it
  recovers answers no `DoViewChange`; that view change fails and the next
  one passes it by (4.3).

A replica's log is made in one of three ways, and its caller says which;
a replica that finds no log and was not told refuses to start:
- **with its group**, on every first replica: empty, normal, epoch 0;
- **as a replacement** for a lost replica of the same index: `recovering`,
  since as its predecessor it may have promised entries it does not hold;
- **joining**, as a replica a reconfiguration adds (V17): it holds
  nothing, promised nothing, and follows without a vote until its epoch
  starts.

### V9 Catching up, repair and state transfer
A replica behind in its own view fetches the entries after its op
(`RequestPrepare`). A replica that learns of a later view first drops
every entry after its commit number, since a view change may have
replaced them (5.2), and then fetches from a replica that is normal in
that view; where its log leaves the other's is found by the parent
chain. A corrupt
entry is fetched from a peer and written back with `repair`; until it is,
the replica sends no `DoViewChange` and no `RecoveryResponse` covering it.
A replica behind the primary's trimmed log asks for state (`GetState`),
receives the application's checkpoint in chunks (`NewState`), which its
application installs, and resets its log to continue after the
checkpoint's op (`ultragraphdb_transactions_wal`, `reset`).

**Trust by the chain, not by the sender.** A replica answers
`RequestPrepare`, `RequestHeaders` and `GetState` from what it holds in
any status but `starting`, `recovering` and `stopped`, and a checkpoint
only at or below its commit number. A requester takes a fetched header or
entry only where it chains to a header it already trusts: one of its own
log at or below its commit number, or one a `Prepare`, `StartView` or
`RecoveryResponse` of its view's primary carried, or, for a new primary,
the `DoViewChange` whose log it chose. So the sender's status never
matters, and a new primary can fetch while every other replica is still
in `view_change`, where VR Revisited answers state transfer only from a
normal replica (5.2) and leaves the new primary's own fetch unspecified
(5.3).

### V10 Trimming
A replica trims its log below both `committed` and its application's
synced checkpoint, and keeps at least `retain` entries below `committed`,
a setting of the group, so a replica out of touch for a short time catches
up from the log without a state transfer (5.1).

### V11 A declared loss
A `recovering` replica that has not recovered within the recovery timeout,
retried, reports `Stopped` with its highest flushed op and `W`, and keeps
recovering: `f + 1` normal responses still end it. Its group serves
nothing while `f + 1` of its replicas are recovering. An operator declares
the loss with `declare_loss(group, from)` on the replica chosen as the
source, normally the one with the highest flushed op. The source truncates
its log after `from`, takes the next view it would lead above every view
it knows, makes that view and its log view durable, and starts it as
primary, sending `StartView` marked as declared. A `stopped` or
`recovering` replica of the group takes a declared `StartView` of a view
above its own as the end of its recovery: it truncates to the source's log
by the parent chain, records the view, and becomes a backup. Without the
mark it could not, since recovery needs `f + 1` normal replicas and the
source is the only one. Each replica's application is told the op the
group continues from (`LossDeclared`). What else depended on the lost
entries is the application's to repair. Declaring is the operator's act:
one declaration a stop, on one replica; two on different replicas would
start two logs, which no protocol can prevent, and `docs/vsr.md` says so.

### V12 The bus and retransmission
As the note's *I/O*: send from registered memory or refuse; lend received
messages in place; hold and release; report reachability. Messages may be
lost, duplicated, reordered or delayed; never altered unnoticed. A refused
send is a lost message. So every message the protocol waits on is sent
again on a timer until it is answered or no longer needed: `Prepare` until
`PrepareOk` from every backup or commit, `Commit` at each heartbeat (each
answered by a `PrepareOk`, which repairs a lost report of `flushed`), the
view-change messages until the view starts, `StartView` until each backup
has answered in the view, `Recovery` until recovered, fetches until filled,
`StartEpoch` until answered (V17). Every message is handled idempotently,
and one of an older view is ignored. `NetBus<T: Transport>` and `LocalBus`
pass one conformance suite.

### V13 Timers
Heartbeat, view-change timeout, peer-missed timeout, retransmission and
recovery timeouts are settings of each group, chosen by its application, read from
the driver's clock. The plan refuses a peer-missed timeout that is not
shorter than the view-change timeout, and a heartbeat that is not shorter
than the peer-missed timeout: a replica must start its flush before it
starts a view change, and an idle primary must hear from its backups
before it would judge them missing.

### V14 Messages
| Message | From → to | Carries |
|---|---|---|
| `Prepare` | primary → backups | an entry; the group's mode (V6) |
| `PrepareOk` | backup → primary | op, cumulative, and `flushed`; sent for a prepare, when `flushed` rises, and in answer to `Commit` |
| `Commit` | primary → backups | commit number; the group's mode |
| `RequestPrepare` | any → peer | op range |
| `RequestHeaders`, `Headers` | any → peer, back | op range; the headers in it, newest first, so a requester walks the chain back to where its log leaves the other's |
| `StartViewChange` | any → all | new view |
| `DoViewChange` | any → new primary | log view, op, commit, last `pipeline` headers |
| `StartView` | new primary → all | op, commit, last `pipeline` headers; marked declared for a declared loss (V11) |
| `Recovery` | recovering → all | nonce (incarnation, counter); checkpoint op |
| `RecoveryResponse` | normal → recovering | nonce, view; from the primary: op, commit, last `pipeline` headers |
| `GetState`, `NewState` | lagging or joining → a normal replica, back | checkpoint op; a chunk |
| `Reconfigure` | an entry, as `Prepare` | the next configuration |
| `StartEpoch` | old replicas → joining replicas | epoch, the op the old epoch ends at, the old and new configurations |
| `EpochStarted` | new replicas → replicas leaving | epoch |
| `NewEpoch` | a replica → the sender of a message of an older epoch | the epoch and its configuration |

### V15 Events and refusals
Events: `Acknowledged`, `Apply`, `ViewChanged`, `Mode`, `Stopped`,
`CheckpointWanted`, `CheckpointChunk`, `LossDeclared`, `EpochStarted`,
`Retired`. Refusals at once, typed: `NotPrimary`, `Full`, `Busy`,
`Stopped`, `Recovering`, `Reconfiguring`, `Configuration`.

### V16 The step
```rust
fn step(&mut self, input: Input<'_>, out: &mut Outputs)
```
| Input | From |
|---|---|
| A message, its header checked | the bus |
| A tick | the driver's clock, at a fixed period |
| A journal completion: appended, flushed through an op, a record durable, an entry read, the log opened with its report | `ultragraphdb_transactions_wal` |
| A peer reachable or unreachable | the bus |
| A call: `submit`, `checkpointed`, a checkpoint chunk, `reconfigure`, `declare_loss` | the application |

| Output | To |
|---|---|
| A message to a replica, or to all | the bus |
| A journal request: append, read, set the record, truncate, trim, reset, repair, remove | `ultragraphdb_transactions_wal` |
| An event (V15) | the application |

`step` does nothing else: no I/O, no clock, no allocation, no source of
randomness. Timeouts are counted in ticks inside the replica, as
TigerBeetle counts them, with backoff and with jitter from a generator
seeded by the group's settings and the replica's index. Outputs go into a
buffer of planned size; when it is full the replica drops what the
protocol resends (V12) and keeps what it does not. The plan sizes the
buffer for the most journal requests and events one step can give, so a
full buffer only ever drops messages, and a step never fails for want of
room. Two replicas given
the same inputs in the same order are in the same state, byte for byte,
which the stress simulator checks by running each replica twice.

### V17 Membership
As VR Revisited section 7. A group's **configuration** is its replicas'
endpoints in order; its **epoch** numbers its configurations from 0. Both
are in every replica's record, and every message carries the epoch.

- **Asking.** `reconfigure(group, next)` on the primary, where `next` has
  `2f' + 1` replicas for some `f' ≥ 1`, or exactly one, no endpoint twice,
  and at most the largest configuration planned; its threshold `f'` is
  given by its size. A configuration of even size is refused. VR Revisited
  allows one, with quorums of `K − f` (2.2), but every quorum here counts
  `f + 1`, and two sets of `f + 1` in four replicas need not meet; an even
  group tolerates no more failures than the odd one below it. The primary
  seals a `Reconfigure` entry
  holding `next` and from that moment refuses every other submission with
  `Reconfiguring`: it is the last entry of its epoch.
- **Committing.** The entry is prepared and committed as any other. It is
  not handed to the application as an entry; the application is told with
  `EpochStarted`. When it commits, each old replica raises its epoch,
  records both configurations, and takes status `transitioning`; the
  primary sends `Commit` to the old replicas and `StartEpoch` to those
  that join.
- **The new group.** A replica of the next configuration, old or joining,
  that learns of the epoch records it, sets its view to 0, and takes
  status `transitioning`. It brings its log up to the epoch's last op by
  state transfer from old replicas and new ones, flushes its log through
  that op, and makes the epoch, both configurations and view 0 durable in
  its record; only then does it take status normal in view 0 of the new
  epoch and send `EpochStarted` to the replicas that leave. The flush is
  what lets those replicas remove their logs: before it, the new group
  might hold the old epoch's last entries in memory alone, and the
  exposure bound, which counts a view's `durable`, says nothing of them.
  A replica of the new group that receives `StartEpoch` again once it has
  started answers `EpochStarted` again (7.1.1). The new epoch starts in
  view 0 whatever view the old one ended in, or two primaries could arise
  from `StartEpoch`s of different views (8.3).
- **Leaving.** A replica that is not in the next configuration answers
  state transfer until `f' + 1` replicas of the new group have sent
  `EpochStarted`; then it reports `Retired`, and its log is removed
  (`ultragraphdb_transactions_wal`, `remove`). Every old replica, leaving or staying, resends
  `StartEpoch` on a timer to the joining replicas it has not heard
  `EpochStarted` from, so joining replicas learn of the epoch when no
  replica leaves, as when a group grows.
- **Old epochs.** A replica accepts no message of an earlier epoch and
  answers its sender with `NewEpoch`. A message of a later epoch makes it
  learn that epoch first.
- **With a view change.** A new primary whose last entry is a
  `Reconfigure` accepts no submission; if the entry is committed it sends
  `StartEpoch`. A `Reconfigure` that is not the last entry has already
  taken effect and is ignored. The old group can still change views
  while the new one serves; it accepts nothing, so it cannot disturb the
  new one's order.
- **With recovery.** A replica that recovers while a reconfiguration is
  under way is told the next epoch; if it is not in it, it retires;
  otherwise it recovers from the new group.
- **Warm joining.** A replica can be added as a **learner** first: it is
  sent the checkpoint and the log and follows `Prepare`s without a vote
  and without being counted in any quorum. `reconfigure` then names
  replicas that are already nearly up to date, so the time in which the
  group accepts nothing is short (7.5). A learner that is never named
  leaves by `retire`.
- **Knowing it is done.** `EpochStarted` is reported on a replica of the
  new group when it is normal in the new epoch. An entry submitted to the
  new group and acknowledged shows that `f' + 1` of it are up to date,
  the paper's `CheckEpoch`; only then may the machines that left be shut
  down.
- **Memory.** Tables are planned for the largest configuration a group
  may take (`VsrSizes`); a bus keeps a link a peer of the old and of the
  new configuration while both are needed.

## Theorems (checked by stateright)
- **T1** An acknowledged entry is lost only if `f + 1` replicas lose their
  memory before reacting, or more than `f` replicas fail at once under V2;
  a loss of the first kind is at most `W` bytes.
- **T2** A group with `f + 1` amnesiac replicas serves nothing until a loss
  is declared.
- **T3** A `recovering` replica's vote is never counted.
- **T4** The committed log is a prefix on every replica in every view.
- **T5** A view has at most one primary.
- **T6** A replica applies only committed entries, in op order, each once.
- **T7** Acknowledged entries form an append-only log: an entry
  acknowledged before another was submitted precedes it in every
  replica's committed log (linearizable against a sequential log).
- **T8** Every entry committed in an epoch is in the log of the next, in
  its place, before anything the next epoch commits.
- **T9** After a `Reconfigure` entry no other entry is prepared in its
  epoch, and no two replicas are primary in the same epoch and view.
- **T10** A replica that left reports `Retired` only after `f' + 1`
  replicas of the new group are normal in the new epoch; a learner's
  answer is counted in no quorum.
- **T11** A replica given the same inputs in the same order reaches the
  same state and gives the same outputs.

## Liveness (checked by stateright and the stress simulator)
Each is an `Eventually` property on the paths of a model that end with no
fault left to inject, and is checked by the stress simulator once its
faults stop.

- **L1** With `f + 1` replicas, the primary among them, up and in touch,
  every submitted entry is committed, applied on every replica in touch,
  and acknowledged, at `W = 0` too, with no later submission.
- **L2** With `f + 1` replicas up and in touch, a view change that has
  started ends in a view with a primary, within the bound V7 states
  (*The pause*).
- **L3** A recovering replica with `f + 1` normal replicas in touch, the
  primary among them, recovers.
- **L4** A backup whose `StartView` was lost takes the view.
- **L5** A `Reconfigure` committed is followed by `f' + 1` replicas normal
  in the new epoch, and every replica that leaves retires.
- **L6** A declared loss ends with every replica of the group in touch
  normal in the source's view.

## The driver's contract (checked by the explorer)
1. In guarded mode a `PrepareOk` leaves only after the sync covering its
   entry has completed.
2. A fast `PrepareOk` leaves only after the marker "fast from `p`" is
   durable.
3. `flushed`, as reported, never exceeds what a power loss keeps, nor
   covers an entry truncated away.
4. A replica missing a peer starts its flush before it sends anything else.
5. Every bus keeps the bus's promise (the conformance suite).
6. A message of a view leaves only after that view, and for `StartView` and
   `PrepareOk` its log view, are durable in the record (V7); `Recovery` only
   after its nonce is (V8).
7. `EpochStarted` leaves only after the log through the epoch's last op and
   the record of the epoch are durable (V17).

## Risks / Trade-offs
- Protocol-aware recovery is partial: a replica with a corrupt entry it
  cannot repair withholds its view-change vote (V7, V9), which keeps the
  group safe but can stall it when `f` other replicas are down.
  TigerBeetle's answer, replicas telling a never-received entry from a
  corrupt one, is the next step if that stall is seen.
- A generated dispatch must read well for a protocol this size;
  `ultrastate_graph` showed it first, and the fallback is hand-written dispatch.
- One sync per core couples the guarded latency of every group on it.
- A view on disk before a message of it (V7) adds two record writes on
  each replica to every view change, and a fast marker one to every return
  to fast mode: all off the normal path.
- `W > 0` before G1 is the operator's risk; the default is 0 and
  `docs/vsr.md` says so.
- A large change: five groups of tasks, each reviewed.

## Migration Plan
New crate, built and checked before any group of the database uses it;
nothing of the database changes in this change. A later stage-8 change,
specified once the open items of the architecture's stage 8 (*The path*)
are settled, puts the database's groups on it: each group behind
`OrderedLog` becomes a group of replicas, in the `dev-ha` profile of groups
of three in one container, and the Round frame
(`specification/binary_protocol/PROTOCOL.md` §12) takes the group, commit
and epoch fields the note lists. Stage 10's `verify-vsr` takes the replicas
to separate nodes and measures G1; `W` stays 0 until it passes.

## Questions settled
The questions this design left open, answered and folded into the
contract above. None is open.

1. **Membership changes: in this change** (V17), as VR Revisited section 7
   gives them, by the user's decision: replicas join, leave and are
   replaced, and a group grows or shrinks, while it serves. Replacing a
   lost replica by a new machine of the same index needs no change of
   membership: it starts `recovering` (V8). Learners keep the time in
   which a group accepts nothing short.
2. **Latest-state reads: by a round of messages, never by a lease; and not
   in this change.** A lease is safe only while clocks on different
   machines drift within a bound (the paper says so of Harp's leases,
   6.3.1), and this protocol reads no clock at all: its time is ticks
   (V16), its timers settings its application chooses (V13), and
   correctness comes before latency (`AGENTS.md`: correctness, speed and
   scale, in that order). A round costs one exchange for every read waiting
   when it starts. UltraGraphDB's reads at a closed epoch need neither,
   and reads at backups (6.3.2) need only the commit number a replica
   already has. When a user needs it, it comes as `confirm`; a lease could
   follow only as a setting of a deployment that can bound its drift,
   justified by a benchmark.
3. **A client table in the crate: no.** VR's client table (4.1) makes a
   retried request take effect once. Here an entry is opaque: only its
   application can tell a retry from a new request, and its table of
   sessions belongs in its state machine, where it is replicated because
   it is built from applied entries, and sized by the application, not by
   the crate's plan, which allocates everything at build (V1; Ultra Style,
   rule 3). The crate gives what that needs:
   every replica applies the same entries in the same order, each once
   (T6). `docs/vsr.md` says how an application gets exactly-once.
4. **Flexible quorums: no; majorities.** A smaller replication quorum buys
   latency only in groups of five or more, at the price of a larger
   quorum for a view change. In a group of three there is nothing to
   take, and with acknowledgement from memory it would leave an
   acknowledged entry in one machine's memory. Majorities keep the
   paper's argument (8.1) as it is and `f` the one setting of a
   configuration.

Decided by the maintainer on 2026-12-11, when the plan moved from
carverauto/longshore (longshore#96):

5. **A generic crate here.** `ultragraphdb_cluster_vsr`, at
   `ultragraphdb_cluster/ultragraphdb_cluster_vsr`, a member through the
   `ultragraphdb_cluster/*` glob. It stays generic over what its entries
   mean (its `Format` extending `ultragraphdb_transactions_wal`'s, the
   state machine committed entries are handed to, checkpoints) and is
   tested alone. Its one user is the database: each group behind
   `OrderedLog` (partitions, the metadata group, the sequencer, the config
   service) becomes a group of its replicas.
6. **Membership changes stay in stage 8** (V17), with learners. The
   architecture note's rule that a group's members are fixed is replaced
   by V17; the note's owner changes it.
7. **Order.** Stage 6.4, the pooled WAL behind `OrderedLog` on longshore's
   I/O, comes first. This change follows stages 6.5, 6.6, 6.7, 7 and 7.5,
   in `ROADMAP.md`'s order. It builds the crate, its checks and its
   measurement on one host; the database's groups go on it in a later
   stage-8 change; `verify-vsr` is stage 10's, and `W` defaults to 0 until
   it passes G1. The fast path stays a change after G1.
8. **One protocol note.** `openspec/designs/UltraGraphDB Distribution
   Protocol.md` is the one protocol note, holding the second review's
   revision of the design (Dec 9, 2026); every reference to the note here
   is to it.

## Evaluation against the Miniature Guide to Critical Thinking

| Element or standard | Finding on the first draft | Where it is met |
|---|---|---|
| Information, accuracy | The log's identity was drawn at random per log, but a group's replicas must share one | V3; the log (`ultragraphdb_transactions_wal`, then `add-wal`) amended: a given identity |
| Completeness | State transfer "resets the log" with no such operation in the log | V9; the log amended: `reset` |
| Logic | The bus may lose messages, and nothing was resent | V12 |
| Accuracy, precision | `DoViewChange` carried "headers after the commit", unbounded when a backup's commit number lags | V7: the last `pipeline` headers |
| Precision | `W` mixed ops and bytes | V4: bytes |
| Clarity, accuracy | Modes were stated per group; each replica decides its own | V6 |
| Logic, depth | The log's corrupt holes and unjudged range did not reach recovery, so a replica could vote with a promised entry missing | V2, V8, V9 |
| Assumptions | The protocol core must be a cheap value for stateright to clone and hash | *Decisions*: the protocol core is a value |
| Assumptions | `add-statechart` is not yet proposed | *Decisions*: the fallback, no longer needed once `add-statechart` was done |
| Fairness, accuracy | Raft was dismissed as needing "the disk on every step" | *Alternatives considered* |
| Completeness | No list of messages, no word on duplicates or stale views | V5, V12, V14 |
| Clarity | `Apply` did not say where the entry comes from once released | V5 step 6 |
| Precision | A declared loss had no mechanism | V11 |
| Concepts | "Linearizable" without its sequential object | T7 |
| Implications | A failed sync takes every replica of a core down | *Decisions*, V8 |
| Relevance | loom was promised for submissions across threads, which the crate does not offer | V1: none here; the application's queue to a replica's core is its own, with its Loom model |
| Implications | UltraGraphDB's Round frame lacks fields the note lists | *Migration Plan*: the later stage-8 change |

## Second review, against VR Revisited (2026-12-09)

The contract read again beside the paper, section by section, and against
itself, while writing its verification plan
(`openspec/designs/vsr-verification.md`, which holds the failure each gap
allowed). Each gap is closed in the contract.

| # | Gap | Paper | Where it is met |
|---|---|---|---|
| F1 | At `W = 0` an entry no later prepare followed was never acknowledged: nothing carried a backup's rising `flushed`; an idle primary heard from no backup | 4.1 (`Commit` gets no answer there) | V5 step 4, V12, V14 |
| F2 | Each replica was to judge its mode by the peers it heard from, but a backup hears from no other backup | SAUCR, not the paper | V6: the primary decides and names it; guarded counts by `flushed` |
| F3 | "Counted as a set" left open what a cumulative or duplicate `PrepareOk` counts | 4.1, step 4 (`PrepareOk` is cumulative) | V4: one row a voter, raised only |
| F4 | Even configurations were allowed, with quorums of `f + 1` that need not intersect | 2.2 (`K − f`) | V17: `2f' + 1` or one |
| F5 | A replica that voted in a view change and rejoined from its disk could act in the old view: 8.2's lost-commit scenario, which the round of `StartViewChange`s prevents only under the recovery protocol | 4.3, 8.2 | V7: the view durable before a message of it; driver's contract 6 |
| F6 | A replacement's nonce counter started again, and could match a response to its predecessor's `Recovery` | 4.3, 8.2 | V8: incarnation and counter |
| F7 | `StartView` was resent only "until the view starts"; a backup that lost it stayed in `view_change`; backups did not answer `StartView` with `PrepareOk` | 4.2, step 5 | V7, V12 |
| F8 | The new primary's fetch during a view change had no one to answer it; no message walked headers back to a divergence | 5.2, 5.3 | V9: trust by the chain; V14: `RequestHeaders` |
| F9 | Replicas could retire while the new group held the old epoch's last entries in memory alone | 7.1.2 | V17: flush and record before `EpochStarted`; driver's contract 7 |
| F10 | Only leaving replicas resent `StartEpoch`, so a group that grew could leave a joiner uninformed; a duplicate `StartEpoch` had no answer | 7.1.1, 7.1.2, 8.3 | V17 |
| F11 | A declared loss had others "recover from" a source that recovery, needing `f + 1` normal replicas, cannot use | 4.3 | V11: a declared `StartView` |
| F12 | `flushed` could still count entries truncated away; a rejoining replica trusted a suffix a later view may have replaced | 5.2 | V4, V8; driver's contract 3 |
| F13 | A group of one had a fast marker and a recovery it can never complete | 2.2 | V6 |
| F14 | Timers were unordered, so a view change could start before the flush; a full output buffer could drop a journal request | 4.2 | V13, V16 |
| F15 | No liveness property was stated, so a model could pass while the group stalled | 8.1, 8.2, 8.3 (liveness) | *Liveness*, L1 to L6 |
| F16 | Trimming kept nothing beyond the checkpoint, so every short absence cost a state transfer | 5.1 | V10: `retain` |
| F17 | Every group's primary was the replica of index `v mod n`: in view 0 one node could lead every group, carry all their primary work, and pause them all when lost | 4 (primary by view number) | V7: *Who is primary*, by view and group |
| F18 | Guarded mode reached the other backups only with the next `Prepare` or heartbeat, widening the window before a second failure | SAUCR | V6: `Commit` naming guarded at once |
| F19 | No bound stated on the pause a primary's failure causes | 8.1 (liveness) | V7: *The pause*; L2 |
