## ADDED Requirements

### Requirement: Logs planned at build
`longshore_wal` SHALL provide `Logs`, a set of logs sharing one pool file,
planned from `Limits` at build by `WalConfig::plan` with sizes per class
of log (entry size, window, quota of chunks), which adds the files,
operations, tokens and tables the set needs and refuses at plan time what
does not fit. It SHALL be driven like `Files` and `Net` (`on_completion`,
`poll`, `next_event`), borrowing the backend on every call and never
waiting, so logs, files and sockets share one backend and one thread.
Nothing SHALL be allocated after build.

#### Scenario: Plan refuses what does not fit
- **WHEN** the classes' quotas exceed the pool, or a class's largest entry does not fit in a chunk
- **THEN** `WalConfig::plan` returns a typed error and nothing is built

#### Scenario: Shared with sockets
- **WHEN** a set of logs and a `Net` run on one backend and one thread, the logs appending while the connections receive
- **THEN** each completion reaches its owner, and both make progress

#### Scenario: Nothing allocated after build
- **WHEN** logs are created, appended to, synced, read, truncated, trimmed and reopened under the allocation guard
- **THEN** nothing is allocated after build

### Requirement: Entries in a declared format
An entry SHALL be a header and a body laid out by a `Format` its user
declares: where the size, op number, parent checksum, log identity and
checksum lie, and how the header's checksum, which covers the body's, and
the body are checked. The log SHALL never re-serialize an entry. A default
format SHALL be provided, with CRC-64/NVME checksums. No body SHALL be run
through a cryptographic hash.

#### Scenario: A format of the user's
- **WHEN** a log uses a format with a 256-byte header whose fields lie at offsets of its own
- **THEN** entries are appended, read and found on reopening as the same bytes

#### Scenario: The default format
- **WHEN** a log uses the default format
- **THEN** a flipped bit in a header or a body fails its checksum

### Requirement: Appending in a chain
A log's identity SHALL be given when it is created, or drawn at random
if none is given. `append` SHALL seal an entry in place with the next op,
its predecessor's checksum as its parent and the log's identity. `append_sealed` SHALL
accept an entry sealed elsewhere only if its op is the next, its parent
is its predecessor's checksum, its identity is the log's and its
checksums hold, and SHALL refuse it as a chain error otherwise. Ops SHALL
start at 1 with no gaps.

#### Scenario: Sealed here
- **WHEN** three entries are appended
- **THEN** they have ops 1, 2 and 3, and each one's parent is the checksum of the one before

#### Scenario: Sealed elsewhere
- **WHEN** an entry sealed by another log with the same identity and the right op and parent is given to `append_sealed`
- **THEN** it is appended as it is

#### Scenario: A broken chain
- **WHEN** an entry whose parent is not its predecessor's checksum is given to `append_sealed`
- **THEN** it is refused as a chain error and nothing is written

### Requirement: Chunks of one pool
A set SHALL keep its logs in one pool file of fixed-size chunks, created
and written through before use. Each log SHALL own a chain of chunks,
each naming its owner and place in the chain in its first block, so that
no allocation table is written. An entry SHALL start at a block, fill
whole blocks, never cross its chunk's end, and be written with direct I/O
from the registered memory it lies in, in one run or in pages, held until
its write completes. An append SHALL never write into another log's
chunk, nor over an entry at or after its own log's beginning. A log at its
quota, or a pool without a free chunk, SHALL refuse it.

#### Scenario: Written where it lies
- **WHEN** an entry received into frame memory is appended
- **THEN** it is written from that memory, and no byte of it is copied

#### Scenario: Chunks freed and reused
- **WHEN** two logs append and trim at different paces until the pool's chunks have each been used twice
- **THEN** every entry is read back intact, and no chunk ever held entries of both at once

#### Scenario: At the quota
- **WHEN** a log would need a chunk beyond its quota
- **THEN** the append is refused as full, and the other logs append as before

### Requirement: One sync for every log
A log's `flushed` SHALL be the highest op below which every entry is
durable. It SHALL only rise, and every rise SHALL be reported. With group
syncs, one data sync of the pool SHALL cover every write of every log
completed before it. With durable writes, a write SHALL be durable when it
completes; this mode SHALL be refused on macOS, where `O_DSYNC` does not
flush the drive's cache. A log's bytes above its `flushed`, dead space at
a chunk's end included, SHALL never exceed its window.

#### Scenario: One sync for many logs
- **WHEN** a hundred logs of one set each append an entry at once with group syncs
- **THEN** one sync is submitted, and every log's `flushed` reaches its entry

#### Scenario: Out of order
- **WHEN** a later entry's write completes before an earlier one's
- **THEN** `flushed` does not pass the earlier entry until its write is durable

#### Scenario: The window
- **WHEN** appends would put more bytes above a log's `flushed` than its window
- **THEN** they wait until a sync lowers it

#### Scenario: Durable writes on macOS
- **WHEN** a set asks for durable writes on macOS
- **THEN** planning refuses it, naming the setting

### Requirement: Records and the flush table
Each log SHALL keep a record of fixed size in two copies, written to the
copy that does not hold the current record with a higher sequence number
and a checksum, completing only once durable, and read back as the
readable copy with the higher number; it SHALL hold the log's own fields
and an area its user owns. The set SHALL write, with every batch and
before the batch's sync, a flush table in two copies naming every log's
`flushed` as of the last completed sync, and it SHALL never name more
than a completed sync made durable.

#### Scenario: A torn record write
- **WHEN** power is lost while a record is written
- **THEN** reopening reads the record before it, whole

#### Scenario: The user's area
- **WHEN** the user writes its area and the log is reopened
- **THEN** the area reads back as written

#### Scenario: The table costs no sync
- **WHEN** a batch of appends is synced
- **THEN** the flush table is written in the batch and no sync is submitted for it alone

### Requirement: Restart reports what it finds and what it cannot judge
Opening a set SHALL read its records, the flush table and every chunk's
header, and scan each log from its beginning, checking every checksum and
the chain. For each log it SHALL report the valid prefix, the op the flush
table shows flushed, every hole after the prefix, the entries found
beyond it, and the unjudged range: the ops the last sync before the crash
may have reported flushed, which the log cannot tell lost by the disk
from cut by the power loss. A hole at or below the table's op, or before
an entry found further than two windows beyond it, SHALL be reported
corrupt; any other hole possibly torn. Every op reported flushed before a
crash SHALL be found, or reported as a corrupt hole, or lie in the
unjudged range. Under the reporting policy the log SHALL never shorten
itself: its user SHALL truncate or repair, and appends SHALL wait until it
does. A repair SHALL write a sealed copy of the first missing entry at its
place when its op, parent and size fit.

#### Scenario: Power loss after a reported flush
- **WHEN** power is lost after `flushed` reached op 40 and the set is reopened
- **THEN** the log's prefix reaches op 40, or each missing op up to 40 is reported corrupt or unjudged

#### Scenario: A torn end
- **WHEN** power is lost with writes in flight, and an entry after a missing one landed
- **THEN** the missing one is reported as a hole possibly torn, and the entry after it is reported, not taken

#### Scenario: The last flushed entry lost by the disk
- **WHEN** the disk corrupts a log's entries up to its end, below what the flush table shows flushed, and the set is reopened
- **THEN** those entries are reported as corrupt holes, though nothing follows them

#### Scenario: Repaired from a peer
- **WHEN** a corrupt hole is repaired with the same entry from another copy
- **THEN** the prefix extends over it and over the entries after it

### Requirement: A policy for a log alone
Opening SHALL offer a policy for a log without peers: holes possibly torn
and the unjudged range are truncated at the first hole, and a corrupt hole
fails the opening, naming its op.

#### Scenario: A torn end, alone
- **WHEN** a log is opened alone after a power loss cut its last writes
- **THEN** it is truncated at the first missing entry and accepts appends

#### Scenario: Corruption, alone
- **WHEN** a log is opened alone and an entry the flush table shows flushed is corrupt
- **THEN** opening fails as corrupt, naming the op

### Requirement: Truncation and trimming hold across crashes
`truncate` after an op SHALL wait for writes in flight after it, then
void every later entry durably, so that no voided entry returns after a
restart; a restart that finds a truncation in progress SHALL finish it
before scanning. `trim` through an op SHALL move the log's beginning
durably, then free every chunk wholly before it. `reset` SHALL void every
entry the same way and continue the log after a given op with a given
parent.

#### Scenario: A crash during truncation
- **WHEN** power is lost while a truncation after op 10 is under way and the set is reopened
- **THEN** the log ends at op 10 and no entry after it is found

#### Scenario: Writes in flight at truncation
- **WHEN** a log is truncated after op 10 while the writes of ops 11 and 12 are in flight, and the set is reopened
- **THEN** neither op 11 nor op 12 is found

#### Scenario: Appending after truncation
- **WHEN** entries are appended after a completed truncation and the set is reopened
- **THEN** the log holds the new entries and none of the voided ones

#### Scenario: Trimmed
- **WHEN** a log is trimmed through op 100 and the set is reopened
- **THEN** its beginning is op 101, and its chunks before it are free

#### Scenario: Reset after a checkpoint
- **WHEN** a log holding ops 1 to 20 is reset to continue after op 500 with a given parent, an entry is appended, and the set is reopened
- **THEN** the log holds only that entry, with op 501 and the given parent, and none of ops 1 to 20

### Requirement: Reads verified
`read` SHALL read an entry by its op into the caller's memory and verify
it, and SHALL report a corrupt entry as an error, never return it.

#### Scenario: A corrupt read
- **WHEN** a bit of a flushed entry is flipped on disk and the entry is read
- **THEN** the read fails as corrupt, naming the op

### Requirement: A failed sync poisons the set
A failed sync or failed durable write SHALL poison every log of the set:
nothing more SHALL be reported flushed, every waiting operation SHALL fail
as poisoned, and the set SHALL be reopened to continue. Errors SHALL be
one type, the same on every backend.

#### Scenario: A failed sync
- **WHEN** a sync fails after entries of two logs were written
- **THEN** neither log's `flushed` rises, and every waiting operation of both reports poisoned

### Requirement: The same on every backend
The set SHALL pass one contract suite on `SimIo`, `PosixIo` and `UringIo`,
and a model test on the simulated disk with failed syncs, torn writes,
corrupt bits, power losses and process exits, checking its invariants
after every step and every reopening.

#### Scenario: Contract on three backends
- **WHEN** the contract suite runs on `SimIo`, `PosixIo` and `UringIo`
- **THEN** it passes on each with the same results

### Requirement: Defaults chosen by measurement
The default durability mode, window and chunk size SHALL be the ones the
bench shows best on the drives measured, on this Mac and on a DGX Spark's
NVMe, with the results in `bench/results/`, including the cost of a sync
against the number of logs it covers.

#### Scenario: Measured
- **WHEN** the bench runs group syncs and durable writes by entry size, writes in flight, number of logs and chunk size on each drive
- **THEN** the results are recorded and the defaults follow them
