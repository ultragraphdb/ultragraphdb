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

#### Scenario: Two sets on one backend
- **WHEN** two sets, each with its own range of tokens and its own pool file, run on one backend and one thread, and a sync of the first one's pool fails
- **THEN** both make progress until then, the first is poisoned, and the second goes on flushing

#### Scenario: Nothing allocated after build
- **WHEN** logs are created, appended to, synced, read, truncated, trimmed, removed and reopened under the allocation guard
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
A log's identity SHALL be given by its user when the log is added.
`append` SHALL seal an entry in place with the next op,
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
from the registered memory it lies in, in one run or several, of extents
or of pages of the receive area. A chunk SHALL take its second entry only
once its header is durable. An append SHALL never write into another log's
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
A log's `flushed` SHALL be an op at or below which every entry is
durable. It SHALL rise only by a barrier, every rise SHALL be reported,
and it SHALL fall only by a truncation or reset of its user. One barrier
SHALL cover every write of the set completed before it, entries and
records of every log: with group syncs the flush table's write and one
data sync of the pool, with durable writes the table's write alone; that
mode SHALL be refused on macOS, where `O_DSYNC` does not flush the drive's
cache. No two syncs of the pool SHALL be in flight at once. The distance
along a log from the end of its `flushed` to the end of what is appended,
chunk headers and dead space included, SHALL never exceed its window: an
append beyond it SHALL be refused, not queued.

#### Scenario: One sync for many logs
- **WHEN** a hundred logs of one set each append an entry at once with group syncs
- **THEN** one sync is submitted, and every log's `flushed` reaches its entry

#### Scenario: Out of order
- **WHEN** a later entry's write completes before an earlier one's
- **THEN** `flushed` does not pass the earlier entry until its write is durable

#### Scenario: The window
- **WHEN** an append would put more above a log's `flushed` than its window
- **THEN** it is refused, and accepted again after a barrier raises `flushed`

#### Scenario: Durable writes on macOS
- **WHEN** a set asks for durable writes on macOS
- **THEN** planning refuses it, naming the setting

### Requirement: Records and the flush table
Each log SHALL keep a record of fixed size in two copies, written to the
copy that does not hold the current record with a higher sequence number
and a checksum, its operation completing only once a barrier has made it
durable, and read back as the readable copy with the higher number; it
SHALL hold the log's own fields and an area its user owns. Every barrier
SHALL write a flush table, in two copies taken in turn, naming every log's
`flushed` and the target the barrier takes it to, and it SHALL never name
as flushed more than a completed barrier made durable. A record older than
the log's chunks show SHALL be reported, and its log held.

#### Scenario: A torn record write
- **WHEN** power is lost while a record is written
- **THEN** reopening reads the record before it, whole

#### Scenario: The user's area
- **WHEN** the user writes its area and the log is reopened
- **THEN** the area reads back as written

#### Scenario: The table costs no sync
- **WHEN** a batch of appends is made durable
- **THEN** the flush table is written in the same barrier and no sync is submitted for it alone

### Requirement: Restart reports what it finds and what it cannot judge
Opening a set SHALL read its records, both copies of the flush table and
every chunk's header, and walk each log from its beginning, as many logs
at once as reads are planned, taking an entry only at the place, with the
op, the parent, the identity and the checksums the walk expects, every
body verified, and passing no entry that fails to take those behind it. For each log it SHALL report the valid prefix
and what the flush table shows. When the prefix ends before an op the
table shows flushed, the ops between SHALL be reported missing, and the
log SHALL be held: appends refused until its user repairs or truncates,
across every later barrier and restart. Otherwise the report SHALL name
the unjudged range, the ops after the prefix up to the target of the last
barrier the table shows, which the log cannot tell lost by the disk from
cut by the power loss; the tail SHALL be reported clean only when the
prefix reaches that target and both copies of the table were readable.
Every op reported flushed before a crash and not truncated since SHALL be
in the prefix, or in the missing range, or in the unjudged range, or the
tail SHALL be reported unjudged. Before it reports, opening SHALL make
durable what it found: every entry above what the table shows flushed
written back, each log that is not held cut at its prefix, and one barrier
over all. The log SHALL never shorten itself unasked. A repair SHALL write
a sealed copy of the first missing entry at its place, and the walk SHALL
go on from it.

#### Scenario: Power loss after a reported flush
- **WHEN** power is lost after `flushed` reached op 40 and the set is reopened, the disk having lost nothing it held
- **THEN** the log's prefix reaches op 40

#### Scenario: A torn end
- **WHEN** power is lost with writes in flight, and an entry after a missing one landed
- **THEN** the prefix ends before the missing one, and the entry after it is not taken, then or after any later restart

#### Scenario: A flushed entry lost by the disk
- **WHEN** the disk corrupts entries of a log below what the flush table shows flushed, and the set is reopened
- **THEN** the ops from the first corrupt one to the table's op are reported missing, and the log is held

#### Scenario: A hold survives
- **WHEN** a log is held, other logs of the set append and flush, and the set is reopened
- **THEN** the log is held again, with the same ops missing

#### Scenario: Found after a process's exit
- **WHEN** a process exits with entries written and not yet synced, and the set is reopened and then loses power
- **THEN** every entry the reopening reported in a prefix is in the prefix of the next

#### Scenario: Repaired from a peer
- **WHEN** a missing entry is repaired with the same entry from another copy
- **THEN** the prefix extends over it and over the intact entries after it

### Requirement: A policy for a log alone
Opening SHALL offer a policy for a log without peers: an unjudged tail is
accepted as the log's end, and a log with ops missing is reported as
corrupt, naming the first missing op, and held for its user to truncate.

#### Scenario: A torn end, alone
- **WHEN** a log is opened alone after a power loss cut its last writes
- **THEN** it ends at its prefix and accepts appends

#### Scenario: Corruption, alone
- **WHEN** a log is opened alone and an entry the flush table shows flushed is corrupt
- **THEN** its opening reports corrupt, naming the op, and the log accepts no append until it is truncated

### Requirement: Truncation and trimming hold across crashes
`truncate` after an op SHALL wait for the log's writes in flight, then cut
the log there with one durable record that raises the log's epoch, after
which the log's next entry opens a new chunk, so that no entry beyond a
cut is taken for the log's after any restart, whatever is appended since.
A crash before the record is durable SHALL leave the log as it was.
`trim` through an op SHALL move the log's beginning with one durable
record, which frees every chunk before it. `reset` SHALL cut the log at
its end the same way and continue it after a given op, not below its
last, with a given parent.

#### Scenario: A crash during truncation
- **WHEN** power is lost while a truncation after op 10 is under way and the set is reopened
- **THEN** the log is as it was before the truncation, or ends at op 10; never between

#### Scenario: The same entries appended again
- **WHEN** a log holding ops 1 to 20 is truncated after op 10, ops 11 to 13 are appended again with the same bytes, and the set is reopened
- **THEN** the log ends at op 13

#### Scenario: Writes in flight at truncation
- **WHEN** a log is truncated after op 10 while the writes of ops 11 and 12 are in flight, and the set is reopened
- **THEN** neither op 11 nor op 12 is found

#### Scenario: Appending after truncation
- **WHEN** entries are appended after a completed truncation and the set is reopened
- **THEN** the log holds the new entries and none of the voided ones

#### Scenario: Trimmed
- **WHEN** a log is trimmed through op 100 and the set is reopened
- **THEN** its beginning is op 101, and the chunks before its beginning's are free

#### Scenario: Reset after a checkpoint
- **WHEN** a log holding ops 1 to 20 is reset to continue after op 500 with a given parent, an entry is appended, and the set is reopened
- **THEN** the log holds only that entry, with op 501 and the given parent, and none of ops 1 to 20

### Requirement: Logs added and removed
A log SHALL be added to a free slot of its class with the identity its
user gives, refused when a log of the set already has that identity, and
SHALL be removable: `remove` SHALL mark the slot empty with one durable
record that keeps the slot's epoch, after which the log's chunks are free
and its handle is refused, and a log added to the slot later SHALL start
above that epoch, so that nothing the removed log wrote is taken for the
new one's.

#### Scenario: Removed and its chunks reused
- **WHEN** a log holding entries is removed, another log appends into the chunks it freed, and the set is reopened
- **THEN** the slot holds no log, the other log's entries are all found, and none of the removed log's is

#### Scenario: Added again with the same identity
- **WHEN** a log is removed, a log with the same identity is added to its slot and appends the same first entries, and the set is reopened
- **THEN** the new log holds only what was appended to it

#### Scenario: A crash during removal
- **WHEN** power is lost while a removal is under way and the set is reopened
- **THEN** the log is there whole, or the slot is empty; never between

#### Scenario: An identity twice
- **WHEN** a log is added with the identity of another log of the set
- **THEN** it is refused

### Requirement: Reads verified
`read` SHALL read an entry by its op into the caller's memory and verify
it, and SHALL report a corrupt entry as an error, never return it, and an
entry its log dropped while the read was in flight as gone.

#### Scenario: A corrupt read
- **WHEN** a bit of a flushed entry is flipped on disk and the entry is read
- **THEN** the read fails as corrupt, naming the op

### Requirement: A failed sync poisons the set
A failed sync, a failed durable write or a failed write of an entry SHALL poison every log of the set:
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
