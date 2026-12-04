## ADDED Requirements

### Requirement: Groups planned at build
`longshore_vsr` SHALL provide `Replicas`, the replicas of every group a
core hosts, planned from `Limits` at build by `VsrConfig::plan` (groups,
their endpoints, `f`, `W`, pipeline depth, entry size and timers) and
driven like `Files` and `Net` from the core's one thread. A group SHALL be
`2f + 1` replicas or one. Nothing SHALL be allocated after build.

#### Scenario: Many groups on one core
- **WHEN** a core hosts replicas of a hundred groups and every group commits entries
- **THEN** every group commits, on the core's one thread

#### Scenario: Nothing allocated after build
- **WHEN** replicas commit, change views, recover and transfer state under the allocation guard
- **THEN** nothing is allocated after build

### Requirement: Entries in the application's format
A message between replicas SHALL start with a header whose layout the
application's format declares, extending the log's format with the
command, cluster, group, view, commit number and preparing replica, and
every message's checksum SHALL be checked before anything in it is used.
A prepare SHALL be an entry, the same bytes on the wire, in memory and in
the journal. A group's replicas SHALL share the log identity of its
entries, given to each replica's log when it is created.

#### Scenario: A format of the application's
- **WHEN** a group uses a format with a 256-byte header of its own layout
- **THEN** entries are prepared, journaled, applied and recovered as the same bytes

#### Scenario: A damaged message
- **WHEN** a message arrives with a flipped bit
- **THEN** its checksum fails and nothing in it is used

### Requirement: Normal operation
The primary SHALL seal and journal a submitted entry and send it as a
prepare to every backup, with at most the pipeline depth uncommitted. A
backup SHALL accept prepares in op order with their chain checked, and
answer with its `flushed`. With `f + 1` holding an entry the primary SHALL
commit it and hand it to its application; every replica SHALL hand
committed entries to its application in op order. A replica other than
the primary SHALL refuse a submission, naming the primary.

#### Scenario: Committed and applied in order
- **WHEN** a primary of three replicas is given ten entries
- **THEN** each replica's application receives the ten in op order, each once

#### Scenario: Submitted to a backup
- **WHEN** an entry is submitted to a backup
- **THEN** it is refused as not primary, naming the primary of the view

### Requirement: Acknowledgement under the exposure bound
The primary SHALL report an entry acknowledged only once it is committed
and the bytes of the log from the end of `durable` to the end of the entry
are at most `W`, where `durable` is the highest op `f + 1` replicas have
flushed. `W` SHALL default to 0.

#### Scenario: Acknowledged from disks
- **WHEN** a group runs with `W = 0`
- **THEN** no entry is acknowledged before `f + 1` replicas have flushed it

#### Scenario: A slow disk
- **WHEN** a group runs with `W` the size of one entry and its replicas' disks stall
- **THEN** acknowledgements stop one entry past `durable`, while prepares continue up to the pipeline

### Requirement: Fast and guarded modes
Each replica SHALL decide its own mode by the peers it has heard from
within the peer-missed timeout: fast with more than `f + 1` of its group
reachable, itself counted, and guarded with exactly `f + 1`, where it
answers a prepare only once the prepare is flushed; a primary with fewer
SHALL commit nothing. A replica missing a peer SHALL start flushing before
it sends anything else. A replica SHALL make its mode marker durable
before it acts under the mode.

#### Scenario: One replica lost
- **WHEN** one of three replicas stops answering
- **THEN** the others flush, enter guarded mode, and every later acknowledgement follows a flush on both

### Requirement: View change
On a primary's silence the replicas SHALL change views as VR Revisited
specifies: the new primary SHALL take the log of the highest log view and
then the highest op among `f + 1` `DoViewChange` messages, which carry the
headers of each replica's last `pipeline` entries, fetch the bodies it
lacks, and start the view; backups SHALL truncate a divergent suffix by the
parent chain and fetch what they lack. A replica with an unrepaired
corrupt entry among those headers SHALL send no `DoViewChange`.

#### Scenario: The primary fails
- **WHEN** the primary of three replicas crashes with prepares in flight
- **THEN** a new primary starts the next view, and every entry acknowledged before the crash is in its log

### Requirement: Recovery by the marker
A restarting replica SHALL open its log and read its mode marker. With a
guarded or clean marker and no corrupt entry reported by its log, it SHALL
rejoin from its disk; with a fast marker or a corrupt entry it SHALL take
status `recovering`, send `Recovery` with a fresh nonce, and neither vote
nor answer until `f + 1` normal replicas of the latest view, the primary
among them, have answered with its nonce. A replica whose disk lost an
entry it had reported flushed SHALL count as failed until the entry is
repaired.

#### Scenario: A fast replica restarts
- **WHEN** a replica restarts with a fast marker
- **THEN** it casts no vote until it has recovered from the primary and one other normal replica

#### Scenario: A corrupt entry found on restart
- **WHEN** a replica with a guarded marker restarts and its log reports a corrupt entry
- **THEN** it recovers, repairs the entry from a peer, and votes only after

### Requirement: Catching up and state transfer
A lagging replica SHALL fetch only the entries it lacks, from where its
log leaves the primary's by the parent chain. A replica behind the
primary's trimmed log SHALL receive the application's checkpoint in chunks
and reset its log to continue after the checkpoint's op. A corrupt entry SHALL be fetched from a
peer and repaired in place.

#### Scenario: Behind the trimmed log
- **WHEN** a replica rejoins after the others have trimmed past its last entry
- **THEN** it installs a checkpoint and then follows the log after it

### Requirement: A declared loss
A `recovering` replica SHALL report that it has stopped when it cannot
recover within its timeout, retried, with its highest flushed op and `W`; its
group SHALL serve nothing while `f + 1` replicas are recovering. An
operator SHALL declare the loss on the replica chosen as the source, which
starts a new view with its own log; the others SHALL recover from it, and
every application SHALL be told the op the group continues from.

#### Scenario: All three lose their memory
- **WHEN** all replicas of a group in fast mode crash at once
- **THEN** the group serves nothing until a loss is declared, and reports how far each replica had flushed

### Requirement: Any bus, with retransmission
The protocol SHALL send and receive only through the bus trait, which
promises that messages may be lost, duplicated, reordered or delayed and
never altered unnoticed; a refused send SHALL count as a lost message.
Every message the protocol waits on SHALL be sent again on a timer until
answered or no longer needed, every message SHALL be handled
idempotently, and one of an older view SHALL be ignored. `NetBus` over
every `longshore_tcp` transport and `LocalBus` SHALL pass one conformance
suite.

#### Scenario: Over each transport
- **WHEN** a group of three runs over `NetBus` with TCP, Unix-domain sockets and TLS, and over `LocalBus`
- **THEN** it commits the same entries in the same order over each

#### Scenario: A lossy bus
- **WHEN** a bus drops, duplicates and reorders a third of the messages
- **THEN** every submitted entry is still committed, each applied once
