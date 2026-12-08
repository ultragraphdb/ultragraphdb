## Context
`openspec/design/VSR Distribution Protocol.md` (the note) designs
replication for longshore; `openspec/design/vsr-checking.md` (the checking
note) designs how it is checked. This change builds the base protocol:
everything in the note but the fast path. It rests on `add-wal` for the
journal and on `add-statechart` for the replica's dispatch and coverage.

The first draft of this design was evaluated against the elements of
thought and the intellectual standards of Paul and Elder's *Miniature
Guide to Critical Thinking*; *Evaluation* at the end lists the findings
and where each is met.

## What was read for it
- *Viewstamped Replication Revisited* (Liskov and Cowling, 2012;
  `ctx/vr-revisited.pdf`), in full: sections 4 (the protocol), 5 (logs,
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
  quorums; measuring G1 on real nodes (`verify-vsr`); protocol-aware
  recovery beyond what V9 states; multi-node simulation of a database,
  which stays with UltraGraphDB.

## Alternatives considered
| Option | Why not, or why |
|---|---|
| Raft | Raft's safety argument rests on a server persisting a log entry before acknowledging it and its vote before granting it. Acknowledging from memory breaks the first, and Raft has no protocol for a server that restarts without what it acknowledged. |
| Multi-Paxos | The same reliance on durable acceptor state; no recovery for an amnesiac acceptor. |
| VR Revisited (chosen) | No disk write on the normal path, and recovery with a nonce for a replica that restarts without its state: the two things acknowledgement from memory needs. TigerBeetle runs it at speed. |
| A thread a group | Simpler per group, but cores multiply by groups; longshore drives everything of a core from one thread (first principle 1). |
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
  (`vsr-checking.md`). The driver alone touches a bus, a `longshore_wal`
  set and `Io`.
- **The replica is a statechart.** Its states, transitions and branches are
  one `statechart!` declaration (`add-statechart`), which gives the
  dispatch, the coverage marks and the drawing that is reviewed. If
  `add-statechart` is not done when this change starts, the replica is
  written as hand-written dispatch with the same states and marks, and
  moves to the declaration when it lands; the protocol does not wait.
- **One journal set a core.** Every replica on a core keeps its log in the
  core's one `Logs` set, so one sync covers every group of the core. The
  same set's poisoning takes every replica of the core down together,
  which is one replica of each group (V2).
- **`W = 0` by default.** Memory acknowledgement ships as a setting and
  becomes a default only when `verify-vsr` passes G1.

## The contract

### V1 Layer and plan
`VsrSizes` names the groups a core hosts, each with its replicas'
endpoints, `f`, `W` (bytes), pipeline depth, largest entry, and timers.
`VsrConfig::plan(limits, sizes)` plans the bus's share, the `Logs` set
(`add-wal`), the replicas' tables, the held entries, the buffers for
fetches, view changes and checkpoint chunks, and refuses at plan time what
does not fit. `Replicas::new`, `on_completion`, `poll`, `next_event`, as
`Files` and `Net`. Nothing is allocated after build. The crate offers no
API across threads: an application on another core reaches a replica
through its own `longshore_mailbox` queue, which `mailbox_model` already
checks with loom, so this change adds no loom model.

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
(`add-wal`, a given identity), so a backup appends its primary's entry as
it is. The primary stamps the protocol's fields and seals the entry with
the format, then appends it with `append_sealed`, as every backup does.

### V4 Positions and the exposure bound
`prepared`, `flushed`, `committed`, `durable` as the note defines them;
each only rises within a view's history. `durable` is computed by the
primary from the `flushed` every `PrepareOk` carries. The primary reports
op `p` acknowledged only once it is committed and the bytes of the log from
`durable`'s end to `p`'s end are at most `W`.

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
4. With `f + 1` holding an entry, counted as a set of replicas, the primary
   advances `committed`, hands the entry to its application, and reports
   it acknowledged under V4.
5. A backup hands an entry to its application once a `Prepare` or `Commit`
   names it committed. An idle primary sends `Commit` at each heartbeat.
6. `Apply` lends the entry from memory while held, or reads it from the
   journal into a planned buffer, and the application releases it.

### V6 Modes and the marker
A mode is each replica's own, decided by which peers it has heard from
within the peer-missed timeout: fast with more than `f + 1` of the group
reachable, itself counted, guarded with exactly `f + 1`; a primary with
fewer commits nothing. A replica that misses a peer starts flushing before
it sends anything else. The marker ("fast from `p`", "guarded from `p`",
"clean") lives in the replica's record area (`set_record`): "guarded from
`p`" is written once everything through `p` is flushed, "fast from `p`"
before the first `PrepareOk` sent from memory, "clean" at a planned stop
after a flush; each is durable before the replica acts under it.

### V7 View change
As VR Revisited 4.2 and 5.3. A replica that hears nothing from the
primary within the view-change timeout, or that sees a `StartViewChange`
or `DoViewChange` of a later view, advances its view, takes status
`view_change`, and sends `StartViewChange`; from then on it accepts no
`Prepare` of an earlier view, which is what keeps two primaries from
both committing (8.1). On `StartViewChange` from `f` other replicas it
sends `DoViewChange` to the new primary (the view number modulo the
group's size) with its log view (the last view in which it was normal),
op, commit number and the headers of its last `pipeline` entries, the
only ones that can be uncommitted. Both rounds are kept: the first is
what lets a replica that restarts without its state learn that a view
change was under way (8.2). The
new primary takes the log of the highest log view, then the highest op,
and the highest commit number, from `f + 1` `DoViewChange`s, its own
among them; fetches the bodies it
lacks; truncates any divergent suffix of its own; and sends `StartView`
with the same headers. A backup truncates to the new primary's log where
the parent chain shows it diverges and fetches what it lacks. A replica
with an unresolved corrupt entry among those headers sends no
`DoViewChange` (V9).

### V8 Recovery
On restart a replica opens its log (`add-wal`, policy `Report`) and reads
its marker.
- **Guarded or clean, and the log's report has no corrupt hole:** it
  rejoins from its disk as a replica out of touch, catching up (V9). Any
  entry it lost in the log's unjudged range counts as a disk failure of
  this replica under V2.
- **Fast, or a corrupt hole:** it takes status `recovering`, sends
  `Recovery` with a fresh nonce (a counter in its record, raised and made
  durable at each start: the paper's second way, since the core reads no
  clock) and the op of its application's checkpoint (5.1), and waits for `f + 1` `RecoveryResponse`s
  with its nonce from replicas whose status is normal in the latest view,
  the primary among them; it neither votes nor answers until then, and
  then repairs or truncates its log to the primary's.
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
checkpoint's op (`add-wal`, `reset`).

### V10 Trimming
A replica trims its log below both `committed` and its application's
synced checkpoint.

### V11 A declared loss
A `recovering` replica that has not recovered within the recovery timeout,
retried, reports `Stopped` with its highest flushed op and `W`. Its group
serves nothing while `f + 1` of its replicas are recovering. An operator
declares the loss with `declare_loss(group, from)` on the replica chosen as
the source, normally the one with the highest flushed op: it starts a new
view as primary with its own log, and the others recover from it, truncating
what it lacks. Each replica's application is told the op the group
continues from. What else depended on the lost entries is the
application's to repair.

### V12 The bus and retransmission
As the note's *I/O*: send from registered memory or refuse; lend received
messages in place; hold and release; report reachability. Messages may be
lost, duplicated, reordered or delayed; never altered unnoticed. A refused
send is a lost message. So every message the protocol waits on is sent
again on a timer until it is answered or no longer needed: `Prepare` until
`PrepareOk` from every backup or commit, `Commit` at each heartbeat, the
view-change messages until the view starts, `Recovery` until recovered,
fetches until filled. Every message is handled idempotently, and one of an
older view is ignored. `NetBus<T: Transport>` and `LocalBus` pass one
conformance suite.

### V13 Timers
Heartbeat, view-change timeout, peer-missed timeout, retransmission and
recovery timeouts are settings of each group (first principle 6), read from
the driver's clock.

### V14 Messages
| Message | From → to | Carries |
|---|---|---|
| `Prepare` | primary → backups | an entry |
| `PrepareOk` | backup → primary | op, `flushed` |
| `Commit` | primary → backups | commit number |
| `RequestPrepare` | any → peer | op range |
| `StartViewChange` | any → all | new view |
| `DoViewChange` | any → new primary | log view, op, commit, last `pipeline` headers |
| `StartView` | new primary → all | op, commit, last `pipeline` headers |
| `Recovery` | recovering → all | nonce |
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
| A journal completion: appended, flushed through an op, a record durable, an entry read, the log opened with its report | `longshore_wal` |
| A peer reachable or unreachable | the bus |
| A call: `submit`, `checkpointed`, a checkpoint chunk, `reconfigure`, `declare_loss` | the application |

| Output | To |
|---|---|
| A message to a replica, or to all | the bus |
| A journal request: append, read, set the record, truncate, trim, reset, repair, remove | `longshore_wal` |
| An event (V15) | the application |

`step` does nothing else: no I/O, no clock, no allocation, no source of
randomness. Timeouts are counted in ticks inside the replica, as
TigerBeetle counts them, with backoff and with jitter from a generator
seeded by the group's settings and the replica's index. Outputs go into a
buffer of planned size; when it is full the replica drops what the
protocol resends (V12) and keeps what it does not. Two replicas given
the same inputs in the same order are in the same state, byte for byte,
which the stress simulator checks by running each replica twice.

### V17 Membership
As VR Revisited section 7. A group's **configuration** is its replicas'
endpoints in order; its **epoch** numbers its configurations from 0. Both
are in every replica's record, and every message carries the epoch.

- **Asking.** `reconfigure(group, next)` on the primary, where `next` has
  at least three replicas, or exactly one, and at most the largest
  configuration planned. The new threshold is the largest `f'` with
  `2f' + 1` at most its size. The primary seals a `Reconfigure` entry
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
  state transfer from old replicas and new ones, then takes status normal
  in view 0 of the new epoch and sends `EpochStarted` to the replicas
  that leave. The new epoch starts in view 0 whatever view the old one
  ended in, or two primaries could arise from `StartEpoch`s of different
  views (8.3).
- **Leaving.** A replica that is not in the next configuration answers
  state transfer until `f' + 1` replicas of the new group have sent
  `EpochStarted`; then it reports `Retired`, and its log is removed
  (`add-wal`, `remove`). Until then it resends `StartEpoch` on a timer to
  the new replicas it has not heard from.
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

## The driver's contract (checked by the explorer)
1. In guarded mode a `PrepareOk` leaves only after the sync covering its
   entry has completed.
2. A fast `PrepareOk` leaves only after the marker "fast from `p`" is
   durable.
3. `flushed`, as reported, never exceeds what a power loss keeps.
4. A replica missing a peer starts its flush before it sends anything else.
5. Every bus keeps the bus's promise (the conformance suite).

## Risks / Trade-offs
- Protocol-aware recovery is partial: a replica with a corrupt entry it
  cannot repair withholds its view-change vote (V7, V9), which keeps the
  group safe but can stall it when `f` other replicas are down.
  TigerBeetle's answer, replicas telling a never-received entry from a
  corrupt one, is the next step if that stall is seen.
- A generated dispatch must read well for a protocol this size;
  `add-statechart` shows it first, and the fallback is hand-written dispatch.
- One sync per core couples the guarded latency of every group on it.
- `W > 0` before G1 is the operator's risk; the default is 0 and
  `docs/vsr.md` says so.
- A large change: five groups of tasks, each reviewed.

## Migration Plan
New crate. UltraGraphDB adopts it at its stage 8, in its own repository;
its Round frame needs the group and commit fields the note lists, a change
to its PROTOCOL.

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
   (V16), its timers its own settings (first principle 6), and correctness
   comes before latency. A round costs one exchange for every read waiting
   when it starts. UltraGraphDB's reads at a closed epoch need neither,
   and reads at backups (6.3.2) need only the commit number a replica
   already has. When a user needs it, it comes as `confirm`; a lease could
   follow only as a setting of a deployment that can bound its drift,
   justified by a benchmark (first principle 7).
3. **A client table in the crate: no.** VR's client table (4.1) makes a
   retried request take effect once. Here an entry is opaque: only its
   application can tell a retry from a new request, and its table of
   sessions belongs in its state machine, where it is replicated because
   it is built from applied entries, and sized by the application, not by
   the crate's plan (first principle 2). The crate gives what that needs:
   every replica applies the same entries in the same order, each once
   (T6). `docs/vsr.md` says how an application gets exactly-once.
4. **Flexible quorums: no; majorities.** A smaller replication quorum buys
   latency only in groups of five or more, at the price of a larger
   quorum for a view change. In a group of three there is nothing to
   take, and with acknowledgement from memory it would leave an
   acknowledged entry in one machine's memory. Majorities keep the
   paper's argument (8.1) as it is and `f` the one setting of a
   configuration.

## Evaluation against the Miniature Guide to Critical Thinking

| Element or standard | Finding on the first draft | Where it is met |
|---|---|---|
| Information, accuracy | The log's identity was drawn at random per log, but a group's replicas must share one | V3; `add-wal` amended: a given identity |
| Completeness | State transfer "resets the log" with no such operation in `add-wal` | V9; `add-wal` amended: `reset` |
| Logic | The bus may lose messages, and nothing was resent | V12 |
| Accuracy, precision | `DoViewChange` carried "headers after the commit", unbounded when a backup's commit number lags | V7: the last `pipeline` headers |
| Precision | `W` mixed ops and bytes | V4: bytes |
| Clarity, accuracy | Modes were stated per group; each replica decides its own | V6 |
| Logic, depth | The log's corrupt holes and unjudged range did not reach recovery, so a replica could vote with a promised entry missing | V2, V8, V9 |
| Assumptions | The protocol core must be a cheap value for stateright to clone and hash | *Decisions*: the protocol core is a value |
| Assumptions | `add-statechart` is not yet proposed | *Decisions*: the fallback |
| Fairness, accuracy | Raft was dismissed as needing "the disk on every step" | *Alternatives considered* |
| Completeness | No list of messages, no word on duplicates or stale views | V5, V12, V14 |
| Clarity | `Apply` did not say where the entry comes from once released | V5 step 6 |
| Precision | A declared loss had no mechanism | V11 |
| Concepts | "Linearizable" without its sequential object | T7 |
| Implications | A failed sync takes every replica of a core down | *Decisions*, V8 |
| Relevance | loom was promised for submissions across threads, which the crate does not offer | V1: none here; `mailbox_model` covers the queue |
| Implications | UltraGraphDB's frame lacks two fields | *Migration Plan* |
