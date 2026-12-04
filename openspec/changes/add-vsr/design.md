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

## Goals / Non-Goals
- Goals: groups of replicas that agree on one log of opaque entries by
  Viewstamped Replication; acknowledgement from memory under a bound `W`,
  with `W = 0` the default; no acknowledged entry lost while the failure
  model holds (V2), and no loss silent; many groups to a core on one
  thread; any bus; checked against the theorems within stated bounds, with
  every transition of the replica's graph reached.
- Non-Goals: the fast path; membership changes; latest-state reads; a
  client table; measuring G1 on real nodes (`verify-vsr`); protocol-aware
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
- **The protocol core is a value.** A replica's protocol state is a plain
  value: views, positions, mode, the headers it holds, and handles to the
  entries it holds, never the entries' memory, a backend or a file. It
  takes messages, timer events and journal completions, and returns
  messages and journal requests. The driver binds them to a bus, a
  `longshore_wal` set and `Io` timers. stateright clones and hashes the
  same value, with an entry store of one-byte bodies and tiny planned
  sizes (`vsr-checking.md`).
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
`vsr::Format: wal::Format` adds where the command, cluster, group, view,
commit number and preparing replica lie. Every message starts with this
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
As VR Revisited 4.2: a backup that hears nothing from the primary within
the view-change timeout sends `StartViewChange`; on `f + 1` of them a
replica sends `DoViewChange` to the new primary (the view number modulo
the group's size) with its log view, op, commit number and the headers of
its last `pipeline` entries, the only ones that can be uncommitted. The
new primary takes the log of the highest log view, then the highest op,
from `f + 1` `DoViewChange`s, its own among them; fetches the bodies it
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
  `Recovery` with a fresh nonce, and waits for `f + 1` `RecoveryResponse`s
  with its nonce from replicas whose status is normal in the latest view,
  the primary among them; it neither votes nor answers until then, and
  then repairs or truncates its log to the primary's.
- A set poisoned by a failed sync is reopened; each of its replicas then
  restarts as above.

### V9 Catching up, repair and state transfer
A replica behind fetches entries by op from the primary (`RequestPrepare`),
found where its log leaves the primary's by the parent chain. A corrupt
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
| `GetState`, `NewState` | lagging → primary, back | checkpoint op; a chunk |

### V15 Events and refusals
Events: `Acknowledged`, `Apply`, `ViewChanged`, `Mode`, `Stopped`,
`CheckpointWanted`, `CheckpointChunk`, `LossDeclared`. Refusals at once,
typed: `NotPrimary`, `Full`, `Busy`, `Stopped`, `Recovering`.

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

## Open Questions
- Membership changes (VR Revisited section 7).
- Latest-state reads: a lease or a round of messages.
- Whether the crate should keep VR's client table.
- Flexible quorums.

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
