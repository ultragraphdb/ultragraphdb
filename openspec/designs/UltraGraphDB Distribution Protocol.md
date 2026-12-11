# UltraGraphDB Distribution Protocol

Nov 4, 2026 · @Marvin Hansen · revised Dec 4, 2026: made general-purpose, with UltraGraphDB as its first user · revised
Dec 9, 2026: the gaps a second reading of VR Revisited found, closed (the design of `stage-8-vsr`, then `add-vsr`,
*Second review*) · revised Dec 11, 2026: developed in UltraGraphDB (longshore#96); the two notes merged

UltraGraphDB's replication, built in this repository as the crate `ultragraphdb_cluster_vsr`. Groups of replicas agree
on one log of opaque entries by Viewstamped Replication, acknowledging from memory with a bounded exposure and no silent
loss, and with an optional fast path after CURP that only an experiment can admit. The crate knows nothing of the
database: what an entry means, how a store applies it and which entries commute are the application's. The database is
its one application. Its partitions, the system group's two state machines and the config service each become a group
of replicas behind `OrderedLog`: Viewstamped Replication over the log's interface, as
`UltraGraphDB Distribution Architecture.md` says. *How the database uses the crate* says how it fits. This is a design:
nothing here is built, and every performance figure in it comes from another system or from UltraGraphDB on one node.
*Experiments* says where each claim is measured and what each result decides.

Stage 6.4 comes first: the pooled write-ahead log, `ultragraphdb_transactions_wal`, behind `OrderedLog` on longshore's
I/O, so the log a replica journals to is the database's own. Stage 8 builds replication in two changes.
`openspec/changes/stage-8-vsr` builds the crate, its checks and its measurement on one host, reconfiguration included.
A later stage-8 change puts the database's groups on it, on the single container's `dev-ha` profile of groups of three,
with `W` as its one acknowledgement setting. Stage 10 takes the replicas to separate nodes, measures them, takes gate G1
there (`verify-vsr`) and sets the defaults; a group stays at `W` = 0 until G1 passes. The fast path is a later change
after G1.

Trade-offs are decided in AGENTS.md's order: correctness, speed, scale (Ultra Safe, Ultra Speed, Ultra Scale), then
developer experience. Each part is checked against AGENTS.md's core directives.

## What each part rests on

| Part | Source | What was taken |
|---|---|---|
| Normal operation, view change, recovery | VR Revisited (Liskov, Cowling, 2012) | The whole protocol; no disk write on the normal path, recovery from peers with a nonce |
| Reacting to failure, fast and guarded modes | SAUCR (OSDI 2018) | Memory while many replicas are up, disk once only a bare majority is; recovery by the pre-crash mode |
| Hash-chained entries, core-to-core replicas | TigerBeetle | Parent checksums; one thread driving its replicas. TigerBeetle itself persists its VSR state, so this design parts from it on the disk |
| The fast path | CURP (NSDI 2019) | Witnesses, the commutativity check, one round trip for operations that commute |

## The crate

Two crates, one for each component (Rust names crates in lower case):

- `ultragraphdb_transactions_wal` (`ultragraphdb_transactions/ultragraphdb_transactions_wal`), a write-ahead log on
  `longshore_file`: entries in order, checksummed and chained, synced in groups, checked on restart. It is useful
  without replication, to any part of the database that keeps a log of its own, and stage 6.4 makes it the database's
  log.
- `ultragraphdb_cluster_vsr` (`ultragraphdb_cluster/ultragraphdb_cluster_vsr`, a member through the
  `ultragraphdb_cluster/*` glob, its Bazel package its path), replication, whose journal is a
  `ultragraphdb_transactions_wal` log.

```
  ultragraphdb_cluster_vsr      replicas, views, modes, recovery, witnesses
     |                                |
  ultragraphdb_transactions_wal      the log          the bus: NetBus over longshore_tcp,
     |                                |        LocalBus, or the application's
  longshore_file     files            |
     |                                |
  longshore_common   Io: io_uring, kqueue/epoll, the simulator
```

`ultragraphdb_cluster_vsr` depends on `longshore_common` for `Io` and the simulator, `longshore_tcp` for the bus to
peers (*I/O*), `longshore_crc` for the default checksum and `ultrastate_graph` for its chart, each pinned once in
`[workspace.dependencies]`, the longshore crates at the one `rev` the log already uses. It names no crate of the
database. Like the log, it is generic over what its entries mean and tested alone, and the database reaches it only
through `OrderedLog` (*What this asks of the layers below*). The database uses neither before it is done: the log once
stage 6.4 has put it behind `OrderedLog`, replication from a later stage-8 change on, at `W` = 0 until gate G1 has
passed on real nodes in stage 10.

```
  core thread
  +--------------------------------------------------------------+
  |  application     what entries mean, its store, its clients   |
  +----------- submit / committed / apply / checkpoint -----------+
  |  protocol        replicas as state machines: messages,        |
  |  (no I/O)        timers and journal completions in;           |
  |                  messages and journal writes out              |
  +----------- submit(token, op) / completions --------------------+
  |  driver          peers over a bus, the journal on             |
  |                  ultragraphdb_transactions_wal, timers from Io                |
  +--------------------------------------------------------------+
  |  Io              io_uring, kqueue/epoll, or the simulator     |
  +--------------------------------------------------------------+
```

The protocol does no I/O, as the transport and the client core do none, so the same replicas run on the kernel, in the
simulator and in the explorer. All memory, the journal's buffers and the replicas' tables included, is allocated when
the replicas are built (Ultra Speed: allocation minimization). Timeouts and heartbeats are settings of the application,
never of a peer.

## The model

A group is `2f + 1` replicas, with `f` a setting of the group and `f = 1` the common case, or a group of one. Each view
has one primary, the replica at index `(v + g) mod n` for view `v` of group `g`, so the groups' primaries spread over
the replicas and one node's loss pauses only the groups it led; the role passes to the next replica in turn by a view
change, so the primary is a role, not a single point of failure. A core hosts replicas of many groups and drives them
from one thread. Replicas talk core to core: a core reaches each peer core that hosts a replica of one of its groups over
one link of its bus, and every group between those cores shares it. Which groups exist and where their replicas sit is
the application's configuration, given at build. A group's membership changes while it serves, as VR Revisited's
section 7 gives it: replicas join, leave and are replaced, and a group grows or shrinks (*Membership*).

A replica fails by crashing or by losing messages; it never lies. A disk may lose or corrupt what it holds, which
checksums detect. Replicas are assumed failure independent, the condition VR Revisited names, and *The exposure* states
what happens when they are not.

A group of one has no other copy, so it acknowledges from disk, always. With the same code, the database gets a durable
log on one node and a replicated one on many.

## What the application supplies

Three things, as traits without I/O.

**The entry format.** Every message between replicas starts with a fixed-size header whose layout the format declares:
where the size, command, cluster, group, view, op number, commit number, preparing replica, checksum and parent
checksum lie. It also says how a checksum is computed and how a body is verified. A `Prepare` is an entry, header and
body, and its bytes are what the primary sends, what a backup journals and what a recovering replica reads, with no
serialization between them. The header names who prepared the entry, not who last sent it, so a retransmit is the same
bytes and its checksum holds. The format names the range of its command space the protocol's messages take. The size's
place feeds `longshore_tcp`'s header framing as it is, and a body can arrive at a block boundary for a direct write
from where it lies. The crate's `Format` extends `ultragraphdb_transactions_wal`'s (*The write-ahead log*).

The crate ships a default format, with a checksum from `longshore_crc` that covers the header and, through a body
checksum in the header, the body. An application with its own framing declares its own format, so its frames travel and
land unchanged. Bodies are never run through a cryptographic hash (Ultra Speed).

**The state machine.** The application builds an entry in registered memory and submits it on the primary; the
replica stamps the view, op, commit and parent and seals the checksum in place. Each replica hands committed entries
to its application in op order, and the primary then reports which are acknowledged. The application tells its
replica the highest op its own store has synced, which bounds trimming. It also reads and installs checkpoints in
chunks, for a replica behind what the journals still hold.

The crate pipelines several prepares and syncs everything ready at once. Batching requests into an entry is the
application's, since an entry is its unit of work.

**What commutes.** Used only by the fast path: from an entry, its conflict keys as 64-bit numbers, or none if it may
not take the fast path.

## Positions

Each replica tracks four op numbers in its group's log, each only ever rising within a view's history:

| Position | Meaning |
|---|---|
| `prepared` | The entries this replica holds in memory, in order |
| `flushed` | The entries this replica has synced to its disk |
| `committed` | The highest op `f + 1` replicas have prepared |
| `durable` | The highest op `f + 1` replicas have flushed, which every `PrepareOk` lets the primary compute |

`durable` is what a restart of the whole group can count on: any `f + 1` replicas that restart intersect the `f + 1` that
flushed it, so at least one holds it.

## The write-ahead log

`ultragraphdb_transactions_wal` keeps one log of entries in op order. It knows an entry only as bytes with a header,
through a format like the one above but smaller: where the size, the op number, the parent checksum and the checksum
lie, and how a checksum is computed and a body verified. `ultragraphdb_cluster_vsr`'s format is that format plus the
protocol's fields, so one declaration serves both, and an entry is the same bytes on the wire, in memory and on disk.
What an application keeps in its entries, and its store, stay the application's.

**On disk.** A set of logs, one set a core, keeps them in one pool file of fixed-size chunks, reserved and written
through when the pool is created. Each log owns a chain of chunks and frees whole chunks when it trims. One sync of the
pool therefore covers every log of the core, where a file per log would cost a device flush per group per batch. Writing
into extents that already hold data spares the file system an extent conversion on every write, and a deep queue of
writes in flight fills a fast drive. Each entry starts at a block and fills whole blocks, so it is written with direct
I/O from the memory it was received or built in, with no copy.

**The table.** The set keeps one small entry for every log, and that entry is the authority on the log's extent: where
it begins, the chunks it owns in order, and where it ends, as `flushed` and as the target of the barrier that wrote the
entry, each with the checksum of the entry there. An entry lies in one block, kept in two copies and replaced whole, so
everything about a log's extent changes in one step. Nothing else on disk describes a log: chunks carry no headers.

**Writing.** `append` submits an entry's write at once, or refuses it. The set keeps many writes in flight and runs
barriers in the background: the table blocks that changed, then one sync covering every write completed before it, of
every log, and the only sync of the pool. `flushed` is an op at or below which every entry is durable, since writes may
complete out of order. What a log has appended and not yet flushed is bounded by its window.

**The record.** Beside its entries each log has a small record of fixed size, an area its user owns, written in two
copies in turn, each with a sequence number and a checksum, its operation complete only once a barrier has made it
durable. `ultragraphdb_cluster_vsr` keeps there the replica's epoch and configuration, its view, the view its log was
last made in, its mode marker and the op its application last checkpointed. The record takes no part in where the log
begins or ends. A group's replicas give their logs the group's identity, so a backup appends its primary's entries as
they are.

**Shortening.** `truncate` ends a log after an op by one change of its table entry: nothing is zeroed or overwritten,
and nothing beyond is read as the log's again, because a restart reads only what the table names. That is what a
replica needs for a divergent suffix its parent chain finds. `trim` drops a prefix through an op, freeing chunks;
`ultragraphdb_cluster_vsr` trims only below both `committed` and the application's synced checkpoint. `reset` continues
a log after an op it never held, as a replica does after installing a checkpoint. Adding and removing a log are changes
of its entry too.

Both are in `ultragraphdb_transactions_wal` already: a log takes the identity its user gives when it is added
(`add(class, identity)`), and `Logs::reset` continues it after a checkpoint. `stage-8-vsr` holds them to its contract
(V3, V9; its task 0.6) before the crate relies on them.

**Reading and restarting.** `read` reads an entry, verified, for replay or for a lagging replica. On restart the set
reads the table and walks each log from its beginning through the places its entry names, taking an entry only where it
expects one, with the op, parent and checksums it expects: one by one up to `flushed`, then to the target only if the
chain arrives at the checksum the table holds there, and nothing beyond. It reports the valid prefix; the ops missing,
when the prefix ends before what the table shows flushed, which only a loss by the disk explains; and the unjudged
range, what the log's last barrier alone can have reported, where a loss by the disk looks like a write the power loss
cut. A log with either is held, across barriers and restarts, until its user resolves it. Before it reports, opening
writes again what it cannot know to be durable, and syncs. The log never cuts itself short of what was promised: a
replica repairs a missing entry from its peers, and a program without peers opens with a policy that accepts an
unjudged tail and holds a log with ops missing. The log's `docs/add-wal/design.md` holds the contract, and its
`docs/wal.md` is its guide.

**Memory.** Buffers for writes in flight, the chunk table, the indexes and the records are allocated when the set is
built. Entries `ultragraphdb_cluster_vsr` holds in memory until flushed take registered buffers sized at build from the
exposure bound `W` and the pipeline depth. A replica out of them refuses `Prepare` rather than allocating, and catches up
later as a replica out of touch does.

**Checked** as it is today (`wal_model`, `wal_alloc`, `make explore`): explored on the simulator with power losses, torn
writes, corrupt bits and process exits, against a model log, and under `alloc_guard` past setup.

## I/O

Everything runs over `longshore_common`'s `Io` trait, the database's I/O from stage 6.4, so replicas run with the same
code on `io_uring`, on `kqueue` and `epoll`, and in the simulator. Three parts share the core's one `Io`, each in its
own range of tokens: the log through `Files`, the bus to peers, and timers.

**The turn.** The driver takes the completions of one `tick`, storage before network as `longshore_tcp` already orders
them, so a `PrepareOk` built in this turn carries the newest `flushed`. It hands them to the log and the bus, steps the
replicas with what happened and the time, submits what they asked for, and waits once, until a completion or the
earliest deadline, its replicas' timeouts and its bus's together.

**The bus.** The protocol sends and receives messages through one trait, the bus, and names nothing of what carries
them. A bus:

- sends a message to a peer endpoint, a node and a core, from where it lies in registered memory, or refuses when it
  has no room;
- lends each message it receives in place: its header, and its body where it lies, in one run of memory or in pages;
- holds a lent message while asked to, so a `Prepare`'s body goes to the log from where it arrived, and takes it back
  when released;
- says when a peer endpoint becomes reachable or unreachable.

A bus promises less than TCP gives, and the protocol assumes no more: a message may be lost, duplicated, reordered or
delayed, but never altered unnoticed, since the format's checksums catch what a transport damages, and a refused send
is a lost message. That is the network the model checks give the protocol (`vsr-checking.md`), so the protocol is
correct over any bus that keeps the promise, ordered or not, stream or datagram. A bus out of room drops rather than
queueing without bound, and the protocol's retransmissions repair the loss: a full queue neither allocates nor blocks the
core.

| Bus | What carries the messages | For |
|---|---|---|
| `NetBus<T: Transport>` | `longshore_tcp`'s `Net` over any of its transports: kernel TCP and Unix-domain sockets, TLS from any provider or none, receive modes `Ring`, `Direct` and `ZeroCopy`, and user-space transports behind the same trait | Nodes, and processes on one host |
| `LocalBus` | Queues in memory between replicas driven by one thread | Examples, tests, a group whose replicas share a thread |
| The application's own | Anything that is not a byte stream: datagrams, memory shared between processes, RDMA | A transport that frames its own messages implements the trait directly |

`NetBus` takes its framing from the entry format: the size's place becomes `Net`'s header framing, and the largest entry
its largest frame. It keeps one connection per peer endpoint. Of two endpoints the one with the lower identity connects,
so a pair never holds two connections, and `Net` reconnects with its backoff. Like a `Transport` with its driver, it
borrows its `Net` on every call and owns none, so the application's own connections on that core share one `Net` and one
`Io`. Plain or TLS, and which receive mode, are settings per peer: plain inside a cluster and mutual TLS across a public
network; `Direct` or `ZeroCopy` on links that carry prepares, so an entry lands where the log writes it as it lies, and
otherwise the one move `longshore_tcp` makes per payload byte puts it there.

**Conformance.** Every bus passes one suite, `ultragraphdb_cluster_vsr::check`, as every transport passes
`longshore_tcp`'s: a message arrives whole or not at all, a held message stays intact until released, a refused send is
reported, a peer's reachability is reported, and nothing allocates past setup. It runs `NetBus` over each transport on
`UringIo`, `PosixIo` and `SimIo`, the last with the packet device's loss, reordering, duplication and delay, and
`LocalBus`. An application's own bus runs it too.

## Normal operation

1. The application builds an entry and submits it to its group's primary, which stamps and seals it.
2. The primary holds the entry in memory, starts its journal write, and sends it as `Prepare` to every backup. A
   `Prepare` carries `committed`, so the common case needs no separate commit message.
3. A backup accepts a `Prepare` in order, checking its parent checksum, verifies the body, holds it in memory, starts
   its journal write, and answers `PrepareOk` with its `flushed`, waiting for no sync in fast mode. A `PrepareOk` is
   cumulative, as in VR. The backup sends it again when its `flushed` rises and in answer to each `Commit`, so a primary
   learns of every flush, at `W = 0` too, without waiting for a later prepare.
4. With `f + 1` holding the entry, counting itself, the primary advances `committed`, hands the entry to its application
   and reports it acknowledged, under the exposure bound below. It keeps, for each replica, the highest op reported
   prepared and the highest reported flushed: `committed` and `durable` are the `(f + 1)`-th highest of each.
5. Every replica flushes in the background, continuously and without waiting on the protocol. A backup hands an entry
   to its application once a `Prepare` or `Commit` names it committed, so a store never holds an entry a view change
   could replace.

**The exposure bound.** The primary acknowledges op `p` only while the log from the end of `durable` to the end of `p`
holds at most `W` bytes, where `W` is a setting of the group. A slow disk therefore slows acknowledgements instead of
widening what a whole-group failure can lose. `W` is what the operator trades: at 0 the protocol waits on a quorum's
disks, the classical behaviour. A group stays at 0 until gate G1 passes. A group whose loss would cost more than its
writes, such as a store of metadata others depend on, keeps it at 0.

## Modes

A group runs in one of two modes, per the replicas its primary can reach. The primary decides, since a backup hears from
no other backup, and names the mode in every `Prepare` and `Commit`, sending a `Commit` at once when it goes guarded; a
backup that misses its primary takes guarded mode on its own:

- **Fast**, more than `f + 1` replicas reachable: `PrepareOk` means held in memory.
- **Guarded**, exactly `f + 1` reachable: each replica syncs an entry before `PrepareOk`, having first flushed everything
  it held, and the primary counts a replica as holding an entry only through the `flushed` it reported, so a guarded
  commit is on `f + 1` disks whatever a backup believes. In a group of three, one failure means guarded, so a second
  failure finds the data on disk. A group of one is always guarded.

With fewer than `f + 1` reachable, the primary commits nothing.

A replica missing the primary, or a primary missing a backup, flushes at once, before anything else: the gap between
failures is what this design spends. SAUCR measured a bare minority of its followers always flushing in time once
failures came more than 30 ms apart, at a 50 ms heartbeat, on ZooKeeper; X3 and X5 measure it here.

A replica syncs a mode marker before it acts under a mode: "guarded from `p`" once it has flushed through `p`, and "fast
from `p`" before its first in-memory `PrepareOk`. Recovery reads this marker, since it decides what the replica may have
promised.

## Recovery of one replica

A replica restarting reads its mode marker.

- **Marker guarded, or a clean shutdown's:** it promised nothing past its disk. It rejoins from its disk as a replica
  that has been out of touch, and catches up. VR allows this only to a replica that records its state before it sends a
  message (4.3), so a replica makes its view durable before it sends a message of that view.
- **Marker fast:** it may have promised entries it no longer holds. It takes status `recovering`, and neither votes nor
  answers until it holds a state at least as recent as when it failed, or an entry it prepared could be forgotten in a
  view change. It sends `Recovery` with a fresh nonce, an incarnation drawn when its log was made and a counter raised
  at each start, so a replacement never takes a response meant for its predecessor, and waits for `f + 1` responses in
  the latest view from replicas whose status is normal, one of them the primary, as VR Revisited specifies.

VR's recovery sends the whole log. Here a replica holds its application's checkpoint and its journal through `flushed`,
so it fetches only what follows: the chain of parent checksums finds where its log leaves the primary's, and it
truncates to that point. A replica behind what the primary's journal still holds transfers a checkpoint.

A view change proceeds as VR Revisited specifies, among replicas whose status is normal. A `recovering` replica casts no
vote, which is what preserves the intersection of quorums.

## The exposure

**What the promise is.** An acknowledged entry survives any failure leaving `f + 1` replicas with their memory or their
disk. A failure taking the memory of `f + 1` or more replicas before they react, a truly simultaneous crash, can lose
acknowledged entries: at most those above `durable`, so at most `W`.

**Such a loss is never silent.** `f + 1` replicas in `recovering` cannot gather `f + 1` normal responses, so the group
stops, which follows from recovery's own rule and asks for no added check. The group reports its highest flushed op and
the bound. It serves again only when an operator declares the loss, naming the op it continues from, and the replicas
tell their applications, since what else depended on the lost entries is the application's to repair.

Correlated failures are not rare, and their shapes differ:

| Failure | What protects it |
|---|---|
| One replica crashes | Its peers' memory; guarded mode for the next |
| A rack loses power, replicas in one rack | Nothing: this is the case failure independence excludes. Place replicas across failure domains, or use `W` = 0 |
| Failures seconds apart | The flush on missing a peer |
| A planned restart of everything | Clean shutdown flushes, and a clean marker rejoins from disk |
| A deterministic crash on one entry, on every replica | The primary hands an entry to its application before reporting it acknowledged, so that entry is unacknowledged; earlier entries above `durable` are exposed. X3 tests this directly, since replicas run the same code on the same bytes and fail close together |
| Disk corruption on one replica | Checksums; the replica repairs from peers |

## Reads

A primary a view change has deposed does not know it, and a read of its latest state would go back in time. The crate
hands every replica's application the committed entries, so reads that tolerate a bounded staleness, or that name a
position already committed, need nothing more from it. *Questions settled* holds the latest-state read.

## The fast path, an experiment

What follows is a hypothesis to test. The base protocol stands on its own without it.

**The idea.** A qualifying entry skips the primary's round trip to its backups: the sender gives the entry to the
primary and to every witness at once and is answered once all accept, one internal round trip in place of two. Ordering
follows in the background through normal prepares.

**What qualifies.** An entry for which the application gives conflict keys. The application decides; the primary may
still decline. *How the database uses the crate* says which of the database's writes qualify.

**Witnesses.** Each replica's core hosts a witness per group: a table in memory of the entries it accepted, by their
conflict keys. A witness accepts an entry only if its keys commute with everything it holds. The primary applies the
same test against its unordered entries. A witness stores the entry's bytes as they arrived.

At `f = 1` CURP requires `f + ⌈f/2⌉ + 1` witnesses, all three, so the fast path runs only in fast mode, and any failure
turns it off. A rejection or a missing witness falls back to the normal path through the primary.

**The reply.** A fast acknowledgement names no op and no view, since failover could give the entry different ones. The
application must tell its client so, and wait for the entry's ordering before anything that depends on its position.
A read of another sender whose keys meet an unordered entry forces that entry's ordering first, as CURP's masters do.

**Failover.** A witness stops accepting when a view change reaches it. The new primary gathers witness tables with the
`DoViewChange` messages, and replays what the log lacks. Replay can submit an entry twice, so exactly-once needs a
table of senders and their last request, which the crate does not keep in this design (*Questions settled*). After
ordering, a primary sends batched garbage collection to its witnesses. A witness that restarts holds nothing, so it
answers nothing until a new configuration admits it.

**Costs known already.** Each qualifying entry crosses the network `2f + 1` times from its sender in addition to the
prepares that later carry it, the sender fans out per entry, and prepares already batch, so a fast acknowledgement
bypasses the batching the normal path uses to amortise consensus. The gain is unknown until measured against all of
these.

## Checking

`openspec/designs/vsr-checking.md` holds how the crates are checked, and `vsr-verification.md` the plan that orders it.
In short:

- **The protocol** with stateright's actor model, the real replicas as its actors, after the Raft and Paxos models of
  the fork `longshore_explore` builds on. A group's message queues drop, duplicate and reorder, a crash loses memory and
  keeps what was synced, and crashes come alone or together.
- **The log and the driver** with `longshore_explore` on the simulator, with the disk's faults, as the log is explored
  today (`make explore`).
- **Where threads meet**: the crate offers no API across threads; an application's queue to a replica's core is the
  application's own, in the database a partition's `PartitionMailbox`, whose loom model `openspec/notes/Loom-List.md`
  lists.
- **What was covered** against a graph of each replica's state machine: every state, transition and branch must be
  reached by some model, so bounds that cut a scenario out show up as unreached transitions. The graph is the
  replica's own Rust, a `statechart!` declaration of the crate `ultrastate_graph` that expands to its dispatch and
  draws itself as text in the Linear Statechart Notation (`vsr-checking.md`, *The statechart in Rust*).
- **Buses and real kernels**: every bus passes the conformance suite (*I/O*), and the driver's contract tests run
  replicas over Unix-domain and TCP connections on `io_uring` and `epoll` on one host, under `alloc_guard` past setup.

The crate is checked without Lean, as the log is. The database's Lean proofs take the theorems these checks hold as
given (*What this asks of the layers below*).

## Experiments

Correctness is settled by model checking and simulation, which need no hardware, so it comes early. Performance needs
real disks and real networks, so it comes late. Each result feeds one gate.

| # | Question | Where | How | What it decides |
|---|---|---|---|---|
| X1 | How much of a commit is the sync, on which drives? | Stage 5.5, task 12.5b (done; *X1's result*) | Time per phase of a commit through its binaries | The ceiling on what memory acknowledgement can gain for the database |
| X2 | How many writes could take the fast path, and how often would they conflict? | Stage 6.5 and stage 8 | Offline. Count each commit by its type: DirectWrite, ConditionalWrite, read-write. Classify the first by the UGS schema, and replay the log's conflict keys (write-set record sections 6 to 8) through a model of a witness window | Whether the fast path has a workload at all. It costs no protocol work and can end the idea here |
| X3 | Is memory acknowledgement correct? | `ultragraphdb_cluster_vsr`, `stage-8-vsr` | The theorems below, checked by stateright's actor model over the real replicas, with crashes, memory loss, simultaneous and spaced failures, and an entry that crashes every replica; every transition of the replica's graph reached; every deliberate bug found (`vsr-checking.md`) | Gate G1 |
| X4 | What does the protocol itself cost? | `ultragraphdb_cluster_vsr_bench`, `stage-8-vsr` | Disk-acknowledge against memory-acknowledge on one build, over Unix sockets with injected delay: CPU per entry, bytes per entry, throughput. Loopback measures cost, never real latency | Finds regressions early; decides nothing about latency |
| X5 | What does memory acknowledgement gain on real hardware? | Stage 10, `verify-vsr`: `ultragraphdb_cluster_vsr_bench` on physical Linux nodes, then the database's groups | Median and p99 latency and throughput against `W` = 0, on drives with and without power-loss protection, pinned and unpinned; the time to reach guarded mode against failure spacing; the metadata group's and the sequencer's costs | Gate G1, and the default `W` |
| X6 | Is the fast path correct? | A later change, after G1 | The actor models extended with witnesses and senders, their graph covered; the base protocol and the fast path compared on the same histories; the database's own invariants in its Lean models (*How the database uses the crate*) | Gate G2 |
| X7 | What does the fast path gain? | X5's harness, with a synthetic share of commuting entries, then X2's workload | Median and p99 latency and throughput against the base protocol at the same load, with and without batching | Gate G2 |

**Theorems X3 checks.** An acknowledged entry is lost only if `f + 1` replicas lose their memory before reacting; such a
loss is at most `W`; a group with `f + 1` amnesiac replicas serves nothing until a loss is declared; a `recovering`
replica's vote is never counted; the committed log is a prefix on every replica in every view. They hold within the
bounds the models state, which `vsr-checking.md` sets and defends. The database proves its own invariants taking these
as given.

**Gate G1, memory acknowledgement.** Taken in stage 10 (`verify-vsr`), on what stage 8 built. X3 must hold before X5
runs. A group stays at `W` = 0 until G1 passes, the same code with a different setting, and that is the fallback if it
fails.

**Gate G2, the fast path.** Taken by a later change after G1. X6 must hold before X7 counts. A failed gate removes the
prototype from the tree, since nothing depends on it.

## How the database uses the crate

**Groups.** Each partition is a group of three, one replica on a core of each of three nodes. Each core hosts three
replicas. The system group's two state machines, the metadata group and the sequencer, are groups too, at `W` = 0: a
lost lease reissues an ID, a lost close rewinds epochs, and every partition depends on both. Their rate is low enough
for this to be affordable, which X5 checks. The config service's store, a state machine over `OrderedLog` as theirs
are, becomes a group as well; its replicas are among the open items of the architecture's *Stage 8* list. The
development container's single node runs groups of one, which acknowledge from disk, so the single-node database runs
the same code as a cluster. A later stage-8 change replicates on the `dev-ha` profile, groups of three in one
container, with `W` as its one acknowledgement setting; stage 10 takes it to real nodes, measures it and sets its
defaults.

**The entry format.** An entry is a Round frame (PROTOCOL 12.1), and the database declares its 256-byte header as the
crate's format:

| The crate needs | The Round frame has |
|---|---|
| checksum, covering the body | `checksum` at 0: XXH3-64 of header bytes 8 to 255, which hold `checksum_body` |
| body verification | the chunked body checksum (PROTOCOL 2.3), every byte under XXH3 |
| size, cluster, view, command, preparing replica | `size` at 40, `cluster` at 32, `view` at 44, `command` at 54, `replica` at 64 |
| op number, parent checksum | `position` and `parent` in the command header |
| group, commit number | none yet: two fields in the header's reserved bytes 66 to 127, a change to PROTOCOL §12 that the later stage-8 change makes |

The protocol's commands take 256 to 511, kept free for them. Today a Round frame's `view` and `replica` are 0; the later
stage-8 change fills them.

**Reads.** Reads at a closed epoch and monotonic-fast reads are unaffected, since any replica that has closed the epoch
answers them.

**Its fast path.** A DirectWrite (PROTOCOL 6.6) qualifies when it reads nothing, which it does by construction, refuses
unique predicates, writes only statements the schema's classification marks coordination-free, and needs no first-time
registration, no new blank node, no single-valued or unique predicate and no commit-time operation. Compute, the
client endpoint, decides from the catalog and the frame, sends to the primary and every witness, and derives one
conflict key per statement from its text, since it has text and no IDs yet. A fast reply's session token is marked
pending, which changes the Commit reply and `SessionToken`. The session waits for its pending commit to be ordered
before its next request. A read-write transaction binding at the watermark waits for unordered commits to be ordered, or
commit-rounds' "No acknowledged commit is invisible" breaks. An epoch closes on a partition only once commits
acknowledged before the close was delivered are ordered at or below it, which needs proving against the epoch
inequality. Exactly-once comes from the session table the partition already keeps, and IDs may differ on replay because
no system ID leaves the database. The database adds those invariants to its Lean models. G2 is taken before commands
256 to 511 and the Commit reply freeze.

**Its multi-node simulation** tests the database whole, with the crate inside; the crate's own stress simulator tests
the crate alone (`vsr-checking.md`, *The stress simulator*).

**X1's result** (stage 5.5, task 12.5b, 2026-11-09). Each commit through the three binaries timed per phase: the
client's latency from `client_bench`, the frontend's checks and its relay from the frontend's `one-frame write phases`
(the frontend, since stage 5.9 part of compute), the partition's time and its log's writes and syncs from the storage
core's `commit phases`. The machine is the OrbStack VM `ugdb-linux`, data on its virtual disk; one partition,
DirectWrites through a session, the `dev` profile's epochs of 2 to 10 ms; medians of three 20-second runs, the range in
parentheses. The Shard-per-Core note's *A commit's phases through the binaries* holds the full tables.

| Relations per commit, connections | Client mean | The partition's log sync | Its log write | Sync and write, share of the client mean |
|---|---|---|---|---|
| 1, 1 | 4.25 ms (1.61–5.01) | 2.06 ms (1.05–2.27) | 0.10 ms | 51% (48–67) |
| 10, 1 | 6.28 ms (3.71–6.51) | 2.08 ms | 0.14 ms | 39% (34–46) |
| 50, 1 | 8.41 ms (6.65–8.81) | 2.01 ms | 0.07 ms | 28% (25–28) |
| 1, 16 | 19.9 ms (14.2–36.5) | 1.05 ms | 0.07 ms | 6% (6–6) |
| 1, 16, four partitions | 10.9 ms (6.3–11.7) | 1.87 ms | 0.11 ms | 20% (18–20) |

- **At one connection the partition's sync is half of a one-relation commit and a quarter of a 50-relation one.** The
  sync's length does not grow with the round (2.0 ms at 4 KiB and at 36 KiB), so its share falls as a commit carries
  more work. Memory acknowledgement can take at most that share off a commit's latency: about 2× at one relation, 1.4×
  at 50, on this disk.
- **A second sync stands in the way: the owner's.** The frontend asks the owner for the tenant's facts and the session's
  check before relaying, and the owner answers once the turn it is in ends, a turn that syncs the sequencer's log at an
  epoch close (inferred from the checks' shape and from the epochs below; the owner itself is not timed). These checks
  take 1.4 to 4.1 ms on average at one connection, bimodal: tens of microseconds when the owner is idle, an owner sync's
  length when it is not. With epochs of 50 to 100 ms in place of 2 to 10 ms they fall to 0.20 to 0.25 ms, the client's
  mean falls from 3.93 to 2.69 ms, and the partition's sync becomes 75% (73–76) of a one-relation commit and 58%
  (56–62) of a ten-relation one. With both syncs counted, syncs are about 85% of a one-connection commit at the `dev`
  epochs.
- **Under load the sync's share collapses, because commits do not batch.** Every run measured one sync per commit: a
  partition takes one request per turn from each role connection, and the frontend sends all its clients' writes to a
  partition over one connection, so 16 connections queue in front of the partition (17 ms of a 19.9 ms commit at one
  partition) and each commit gets a round and a sync of its own. Until a partition takes several requests of a
  connection per turn, memory acknowledgement gains little under load: the queue, not the disk, sets the latency. That
  is the database's to change; the crate syncs every entry ready at once whatever the application batches.
- **No drive without power-loss protection was measured**, none being attached. The VM disk's sync, 0.5 ms for a
  buffered 4 KiB write and 2 ms for the log's direct write at a quiet moment, lies between the host SSD's `fsync`
  without a cache flush (20 µs) and its `F_FULLFSYNC` (6.2 ms), so whether the VM's sync reaches the host drive's cache
  flush is not known. Estimated, not measured: a drive flushing its cache at 6.2 ms per sync would make the partition's
  sync 75 to 90% of a one-connection, one-relation commit.

## What this asks of the layers below

- Stage 6.4 puts `ultragraphdb_transactions_wal` behind `OrderedLog`, on `longshore_common`'s `Io` in place of compio,
  so the log a replica journals to is the log the database already writes.
- `OrderedLog` keeps its shape and becomes a thin layer over a replica: `committed` reads "held by a quorum, in memory
  or on disk by the mode", `sync` completes a ticket at commit, and flushing moves into the crate. Stage 5.5's hosts are
  generic over that trait, so the commit step does not change. Each partition, the metadata group, the sequencer and
  the config service's store keep writing through it.
- commit-rounds' acknowledgement requirement and its "failed sync" scenario gain the replicated reading, "durable in
  the log" read as "acknowledged": the visibility watermark still covers a contiguous prefix of applied rounds.
- `lean/RoundModel` and `lean/PlacementModel` model crashes after durable steps. Under this protocol a replica's crash
  loses what it held in memory, and "durable" means committed by a quorum. The epoch inequality and reverse-read
  completeness are proved again under that crash, taking X3's theorems as given.
- A `trim_through` stays below the store's synced checkpoint and `committed`, which the crate now enforces.
- The Round frame gains the group and commit fields (*The entry format* above), a change to PROTOCOL §12 made by the
  later stage-8 change, not by `stage-8-vsr`.

## What stages before 8 keep open

Nothing needs building before stage 8 but stage 6.4's log behind `OrderedLog`. The conflict keys stay in the record,
the log stays behind `OrderedLog`, rounds keep their `view` and `replica` fields, the header's reserved bytes stay free,
and commands 256 to 511 stay free. A partition's directory already names its replica. With no outside users, the Commit
reply can change when G2 passes.

## Membership

A group's configuration is its replicas' endpoints in order, and its epoch numbers its configurations from 0. Both are
in every replica's record, and every message carries the epoch. The application asks the primary to `reconfigure` to a
next configuration of `2f' + 1` replicas, at least three, or exactly one: quorums here are `f + 1`, which in a group of
even size need not intersect. The primary seals a `Reconfigure` entry, the last of its epoch, and refuses submissions
until the next epoch serves. When the entry commits, the old replicas take status `transitioning`; the replicas of the
next configuration bring their logs up to the epoch's last entry by state transfer, flush them through it, and start the
new epoch in view 0, whatever view the old one ended in; the replicas that leave answer state transfer until `f' + 1` of
the new group have started, and then retire and remove their logs. A replica accepts no message of an earlier epoch and
answers its sender with the new one.

A replica can be added as a learner first: it follows `Prepare`s with no vote and is counted in no quorum, so a
reconfiguration names replicas that are already nearly up to date and the time in which the group accepts nothing stays
short. Replacing a lost machine by a new one of the same index is no change of membership: the new one starts
`recovering`. TigerBeetle reserves an epoch in its header and has not built reconfiguration, so this part rests on the
paper alone, and on the models that check it (`vsr-checking.md`).

## One state machine

A replica is one deterministic function, `step(input, outputs)`. Its inputs are a checked message, a tick, a completion
of the journal, a peer becoming reachable or unreachable, and a call of the application; its outputs are messages for the
bus, requests to the journal and events for the application. It does no I/O, reads no clock, allocates nothing and draws
no randomness: timeouts are counted in ticks, and their jitter comes from a generator seeded by the group's settings and
the replica's index. Two replicas given the same inputs in the same order are in the same state, byte for byte. That is
what lets stateright run the real replicas as its actors, and a stress simulator drive whole groups from one seed through
crashes, partitions, disk faults and reconfigurations, and replay any failure from its seed.

## Questions settled

- **Membership** is in the first version (*Membership*), built by `stage-8-vsr`.
- **A latest-state read** is confirmed by a round of messages, never by a lease, and not in the first version. A lease
  is safe only while clocks drift within a bound, and the protocol reads no clock. The database's reads at a closed
  epoch need neither.
- **A client table** is not kept by the crate. An entry is opaque, so only its application can tell a retry from a new
  request; its table of sessions belongs in its state machine, where applied entries replicate it. The crate gives what
  that needs: every replica applies the same entries in the same order, each once.
- **Flexible quorums** are not used; quorums are majorities. A smaller replication quorum buys latency only from five
  replicas up, and with acknowledgement from memory it would leave an acknowledged entry in one machine's memory.

## Open questions

- What thresholds should G1 and G2 require? A gain that does not repay a recovery protocol and a changed reply should
  stop the fast path, and the numbers should be fixed before the measurements are seen.
- Should the acknowledgement rule be a setting beyond `W`, such as a named durability mode, or is `W` = 0 enough?
- For the database: a declared loss is not local. Other partitions hold marks and referrer-set memberships from
  registrations the lost group answered, clients hold tokens above the position, and reverse-read completeness rests on
  those sets. What must a declaration do across the cluster to restore P24's rules?

## Sources

- [Viewstamped Replication Revisited](https://www.cs.princeton.edu/courses/archive/fall19/cos418/papers/vr-revisited.pdf), Liskov and Cowling, MIT-CSAIL-TR-2012-021: sections 4.1 to 4.3, read directly.
- [Fault-Tolerance, Fast and Slow: Exploiting Failure Asynchrony in Distributed Systems](https://usenix.org/conference/osdi18/presentation/alagappan) (SAUCR), OSDI 2018: introduction and evaluation, read directly. Results are for ZooKeeper.
- [Exploiting Commutativity For Practical Fast Replication](https://www.usenix.org/conference/nsdi19/presentation/park) (CURP), NSDI 2019: the protocol's description, read directly. Results are for RAMCloud and Redis, on key-value operations.
- [TigerBeetle VSR internals](https://raw.githubusercontent.com/tigerbeetle/tigerbeetle/main/docs/internals/vsr.md).
- [Exploiting Nil-Externality for Fast Replicated Storage](https://par.nsf.gov/biblio/10299722) (Skyros), SOSP 2021: abstract, for the alternative of deferring ordering on a fork of VR.
- [Optimizing Distributed Protocols with Query Rewrites](https://arxiv.org/abs/2404.01593), SIGMOD 2024: decoupling and partitioning, which raise throughput, not latency, and which this design leaves out until a core-level bottleneck is measured.
- [stateright](https://github.com/marvin-hansen/stateright), the fork `longshore_explore` builds on: its actor model and the Raft and Paxos examples.
- This repository: `openspec/designs/vsr-checking.md` (how these crates are checked), `openspec/designs/vsr-verification.md` (the plan), `openspec/changes/stage-8-vsr/` (the contract); `ultragraphdb_transactions/ultragraphdb_transactions_wal/docs/wal.md` and `docs/add-wal/` (the log); `specification/binary_protocol/PROTOCOL.md` sections 2 and 12; `openspec/designs/UltraGraphDB Shard-per-Core Write Path.md`: P8, P10, P18, P24; `openspec/designs/UltraGraphDB Distribution Architecture.md`: *Principle: coordinate only where an invariant could break*, *Replication and availability*, *The path*; `openspec/notes/archive/UltraGraphDB Single-Container Deployment.md`: `dev-ha`; `openspec/notes/backlog.md`: item 12, and Aeron's stream position, whose open questions on the Round frame's position, repair and flow control apply to `Prepare`.
- The I/O beneath: `longshore_common` (`Io`, the core thread), `longshore_tcp` (receive modes, header framing, a body at a block) and `longshore_file`, in their repository's designs and specs at the pinned `rev`.
