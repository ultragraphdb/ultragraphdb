# write-ahead-log Specification

## Purpose
`longshore_wal`: logs of entries in a format their user declares, in
chunks of one pool file, made durable for every log by one sync, with a
table that is the authority on each log's extent, and an opening that
reports what it found and holds what it cannot vouch for. Built by
`add-wal` (`openspec/changes/archive/2026-12-07-add-wal/`), whose
`design.md` is the contract.
## Requirements
### Requirement: Logs planned at build
`longshore_wal` SHALL provide `Logs`, a set of logs sharing one pool file,
planned from `Limits` at build by `WalConfig::plan` with sizes per class
of log (entry size, window, quota of chunks), which adds the files,
operations and buffers the set needs, gives the set a range of tokens
from the base its user names, and refuses at plan time what does not
fit. A backend SHALL be buildable from every `Limits` the plan returns:
it SHALL refuse a block of the pool below 4,096 bytes, and counts that
overflow. Building the set SHALL refuse a format whose header does not
fit a block or the largest entry of every class, and SHALL keep none of
its caller's buffers when it fails. It SHALL be driven like `Files` and
`Net` (`on_completion`, `poll`, `next_event`), borrowing the backend on
every call and never waiting, so logs, files and sockets share one
backend and one thread. Every accepted operation SHALL report exactly
once. Nothing SHALL be allocated after build.

#### Scenario: Plan refuses what does not fit
- **WHEN** the classes' quotas exceed the pool, or a class's largest entry does not fit in a chunk
- **THEN** `WalConfig::plan` returns a typed error and nothing is built

#### Scenario: A plan a backend takes
- **WHEN** a set is planned on blocks of 512 bytes, or with so many reads that the backend's buffers are more than a `u32` names
- **THEN** the plan is refused, each with a typed error, and returns no `Limits`

#### Scenario: Closed before its opening was reported
- **WHEN** a pool is opened and the set is closed before any event was taken
- **THEN** the opening's `Ready` is reported, and then `Closed`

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
through a cryptographic hash. A format SHALL say how many bits its
checksum has, at most 128, and a parent its user gives a log that does
not fit them SHALL be refused.

#### Scenario: A format of the user's
- **WHEN** a log uses a format with a 256-byte header whose fields lie at offsets of its own
- **THEN** entries are appended, read and found on reopening as the same bytes

#### Scenario: The default format
- **WHEN** a log uses the default format
- **THEN** a flipped bit in a header or a body fails its checksum

#### Scenario: A parent wider than the checksum
- **WHEN** a log of the default format, whose checksum has 64 bits, is reset with a parent that has a bit above them
- **THEN** the reset is refused; and with the widest parent that fits, the entry appended after it is found by a reopening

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
and written through before use, its table and records made durable
before its header is written, and the two copies of its header, of each
table block and of each record kept on either side of the chunks. Each log SHALL own a chain of chunks,
named in order, with the blocks used of each, by the log's entry in the
set's table and by nothing else. An entry SHALL start at a block, fill
whole blocks, never cross its chunk's end, and be written with direct I/O
from the registered memory it lies in, in one run or several, of extents
or of pages of the receive area. A chunk a log drops SHALL be taken by a
log again only after the barrier that wrote the table entry without it
has completed. An append SHALL never write into a chunk another log's
entry names, in memory or on disk, nor over an entry of its own log. A
log at its quota, or a pool without a free chunk, SHALL refuse it.

#### Scenario: Written where it lies
- **WHEN** an entry received into frame memory is appended
- **THEN** it is written from that memory, and no byte of it is copied

#### Scenario: Chunks freed and reused
- **WHEN** two logs append and trim at different paces until the pool's chunks have each been used twice
- **THEN** every entry is read back intact, and no chunk ever held entries of both at once

#### Scenario: A dropped chunk is not reused too early
- **WHEN** a log trims away a chunk, another log needs one, and power is lost before the trim's barrier completes
- **THEN** the other log was refused the chunk, and the first log reopens with every entry it had

#### Scenario: A crash while creating
- **WHEN** power is lost at any point while a pool is created
- **THEN** the file is refused as not a pool, or opens with every table block and record whole in both copies

#### Scenario: At the quota
- **WHEN** a log would need a chunk beyond its quota
- **THEN** the append is refused as full, and the other logs append as before

### Requirement: One sync for every log
A log's `flushed` SHALL be an op at or below which every entry is
durable. It SHALL rise only by a barrier and be reported when it has
risen, rises not yet taken reported as one, and it SHALL fall only by a
truncation of its user or of the policy for a log alone. One barrier SHALL
cover every write of the set completed before it, entries and records of
every log: with group syncs the writes of the table blocks that changed
and then one data sync of the pool, with durable writes those writes
alone; that mode SHALL be refused on macOS, where `O_DSYNC` does not flush
the drive's cache. No two syncs of the pool SHALL be in flight at once. A
barrier SHALL raise nothing for a log whose truncation or reset took
effect after the barrier took its target. A barrier that raised a log's
`flushed` SHALL be followed by one that writes the log's entry with it. The distance along a log from the end of its `flushed` to the end
of what is appended, dead space included, SHALL never exceed its window:
an append beyond it SHALL be refused, not queued.

#### Scenario: One sync for many logs
- **WHEN** a hundred logs of one set each append an entry at once with group syncs
- **THEN** one sync is submitted, and every log's `flushed` reaches its entry

#### Scenario: Out of order
- **WHEN** a later entry's write completes before an earlier one's
- **THEN** `flushed` does not pass the earlier entry until its write is durable

#### Scenario: The window
- **WHEN** an append would put more above a log's `flushed` than its window
- **THEN** it is refused, and accepted again after a barrier raises `flushed`

#### Scenario: Truncated under a barrier
- **WHEN** a log is truncated after op 5 while a barrier whose target for it is op 20 is in flight
- **THEN** that barrier's completion does not raise the log's `flushed`, and the log ends at op 5

#### Scenario: Durable writes on macOS
- **WHEN** a set asks for durable writes on macOS
- **THEN** planning refuses it, naming the setting

### Requirement: The table is the authority on a log's extent
The set SHALL keep a table with one entry for every log slot: whether it
holds a log, the log's identity, its beginning (op, parent and place),
its chain of chunks, and two ends, `flushed` and the target of the
barrier that wrote the entry, each an op, the checksum of that op's entry
and the place where it ends. An entry SHALL lie in one block, and a table
block SHALL be kept in two copies, a new version written to the copy that
does not hold the newest, with a checksum and the number of its barrier,
only by a barrier, or by opening when it writes again what it read. An entry SHALL never hold a `flushed` that was not
durable before it was written. Truncating, trimming, resetting, adding
and removing a log SHALL each be one change of its entry and nothing
else, in effect when its barrier completes. Each log SHALL also have a
record, an area its user owns, in two copies written in turn with a
sequence number and a checksum, its write complete once a barrier has
covered it, and taking no part in where the log begins or ends. A record
neither of whose copies verified at the last opening SHALL be written in
both copies by its next write, before that write is complete.

#### Scenario: A table block cut by a power loss
- **WHEN** power is lost while a barrier writes a table block
- **THEN** reopening reads each of its logs as the barrier before left it, or as this one wrote it, whole

#### Scenario: The user's area
- **WHEN** the user writes its area and the log is reopened
- **THEN** the area reads back as written

#### Scenario: A torn record write
- **WHEN** power is lost while a record is written
- **THEN** reopening reads the record before it, whole

#### Scenario: A record set after neither copy was read
- **WHEN** an opening reads neither copy of a log's record, though their bytes are whole, and its user then sets the record and is told it is durable
- **THEN** every later opening reads the record it set, from both copies

#### Scenario: The table costs no sync
- **WHEN** a batch of appends is made durable
- **THEN** the table blocks are written in the same barrier and no sync is submitted for them alone

### Requirement: Restart reads only what the table names
Opening a set SHALL read both copies of every table block and record,
and walk each log from its beginning, as many logs at once as reads are
planned, through the places its table entry names and no others, taking
an entry only at the place, with the op, the parent, the identity and
the checksums the walk expects, every body verified, and passing no
entry that fails to take those behind it. Up to the entry's `flushed` it
SHALL take entries one by one, the last only with the checksum the entry
holds; from there to the target it SHALL take them together, and only if
they arrive at the target's checksum and place; beyond the target it
SHALL read nothing. A log whose prefix ends before `flushed` SHALL be
reported with those ops missing; one whose prefix ends before the target
SHALL be reported with those ops unjudged, since the log cannot tell them
lost by the disk from cut by the power loss; one whose table block
verified in one copy only, or that names a chunk another log names,
SHALL be reported so. Each such log SHALL be held: appends refused, its
table entry marked as held before the log is reported and otherwise left
as it was read, across every later barrier and restart, until its user
repairs it up to the target, truncates it at or below its prefix, resets
it or removes it. A held log SHALL never write into, or free, a chunk
that is another log's.
Every op reported flushed before a crash and not truncated since SHALL
be in the prefix, or in the missing or the unjudged range of a held log,
or its log SHALL be held for its table block or for a chunk named twice,
or its slot reported unreadable. Before it reports, opening SHALL write again, in place, what
it read and no table shows flushed (entries above `flushed`, table
blocks, records) and sync. A table block neither of whose copies
verified SHALL be written in both copies by the barrier that writes it
again. A read that fails at opening SHALL count as
bytes that do not verify, and a place that does not verify SHALL be read
once more before it is judged. The log SHALL never shorten itself
unasked. A repair SHALL write a sealed copy of the first missing entry
at its place, refused if it cannot be the entry the table names, and the
walk SHALL go on from it, writing again what it takes above `flushed`;
a repair of an open log SHALL replace an entry the log holds by the same
entry, in place, after the log's table entry has been marked for it, so
that an opening after a failed sync writes the entry again. Opening
SHALL confirm in the table what it reports flushed, and SHALL clear the
mark of a log held only for missing or unjudged ops that it finds whole.

#### Scenario: A table block neither of whose copies was read
- **WHEN** an opening reads neither copy of a table block, though their bytes are whole, and reports its slots unreadable
- **THEN** every later opening finds the block as that opening's barrier wrote it, and not as an older copy held it

#### Scenario: Power loss after a reported flush
- **WHEN** power is lost after `flushed` reached op 40 and the set is reopened, the disk having lost nothing it held
- **THEN** the log's prefix reaches op 40, and the log is not held for missing ops

#### Scenario: A torn end
- **WHEN** power is lost with writes in flight, and an entry after a missing one landed
- **THEN** neither is taken, then or after any later restart

#### Scenario: Entries beyond the target
- **WHEN** entries were written after the last table block was, power is lost, and the set is reopened
- **THEN** none of them is read, and the log ends at or before its target

#### Scenario: A flushed entry lost by the disk
- **WHEN** the disk corrupts entries of a log at or below what its table entry shows flushed, and the set is reopened
- **THEN** the ops from the first corrupt one to the table's op are reported missing, and the log is held

#### Scenario: A hold survives
- **WHEN** a log is held, other logs of the set append and flush, and the set is reopened
- **THEN** the log is held again, with the same report

#### Scenario: A table block lost
- **WHEN** one copy of a table block does not verify at reopening
- **THEN** every log in it is held and reported as read from one copy, and the other logs open

#### Scenario: A hold for a table block survives its rewriting
- **WHEN** two logs share a table block read from one copy, one of them is resolved by its user, a barrier writes the block, and the set is reopened
- **THEN** the other log is held again, for the same reason

#### Scenario: A held log and another log's chunk
- **WHEN** a log read from an older copy of its table block names a chunk that another log now owns, and its user repairs, truncates or removes it
- **THEN** nothing is written into that chunk and it stays the other log's

#### Scenario: A corrupt entry of an open log
- **WHEN** a read of an open log reports an entry corrupt and its user repairs it with the same entry from another copy
- **THEN** the entry is written in place and reads back intact, without the set being reopened

#### Scenario: Found after a process's exit
- **WHEN** a process exits with entries written and not yet synced, and the set is reopened and then loses power
- **THEN** every entry the reopening reported in a prefix is in the prefix of the next

#### Scenario: Repaired from a peer
- **WHEN** a missing entry is repaired with the same entry from another copy
- **THEN** the prefix extends over it and over the intact entries after it, and the hold ends when it reaches the target

#### Scenario: A repair that cannot be the lost entry
- **WHEN** a held log is given, for the op its table entry shows flushed, an entry with another checksum
- **THEN** it is refused as a chain error and nothing is written

### Requirement: A policy for a log alone
Opening SHALL offer a policy for a log without peers: a log held only for
an unjudged tail is truncated at its prefix by the set before it is
reported, its report still naming the range, and a log with ops missing,
or held for its table block, is reported as corrupt, naming the first op
after its prefix, and held for its user to truncate.

#### Scenario: A torn end, alone
- **WHEN** a log is opened alone after a power loss cut its last writes
- **THEN** it ends at its prefix and accepts appends

#### Scenario: Corruption, alone
- **WHEN** a log is opened alone and an entry the table shows flushed is corrupt
- **THEN** its opening reports corrupt, naming the op, and the log accepts no append until it is truncated

### Requirement: Truncation and trimming hold across crashes
`truncate` after an op SHALL refuse appends, wait for the log's writes in
flight, and then end the log there by one change of its table entry,
which also lowers `flushed` if it was above; nothing SHALL be written
over or zeroed, and appends SHALL be taken again, at the place where the
log now ends, once the barrier has completed. No entry beyond a
truncation SHALL be taken for the log's after any restart, whatever is
appended since. A crash before the barrier completes SHALL leave the log
as it was. `trim` through an op at or below `flushed` SHALL move the
log's beginning the same way, which drops every chunk before it. `reset`
SHALL empty the log and continue it after a given op, not below its
last, with a given parent.

#### Scenario: A crash during truncation
- **WHEN** power is lost while a truncation after op 10 is under way and the set is reopened
- **THEN** the log is as it was before the truncation, or ends at op 10; never between

#### Scenario: The same entries appended again
- **WHEN** a log holding ops 1 to 20 is truncated after op 10, ops 11 to 13 are appended again with the same bytes and flushed, and the set is reopened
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
SHALL be removable: `remove` SHALL wait for every write of the log in
flight, taking nothing more for it, and change the slot's table entry to
hold no log, after which the log's chunks are free and its handle is
refused.
A log added to the slot later SHALL be a new entry with a mark of its own
that the slot's record must carry to be read, so that nothing the removed
log wrote, entries or record, is taken for the new one's.

#### Scenario: Removed and its chunks reused
- **WHEN** a log holding entries is removed, another log appends into the chunks it freed, and the set is reopened
- **THEN** the slot holds no log, the other log's entries are all found, and none of the removed log's is

#### Scenario: Added again with the same identity
- **WHEN** a log is removed, a log with the same identity is added to its slot and appends the same first entries, and the set is reopened
- **THEN** the new log holds only what was appended to it, and its record is empty

#### Scenario: A record written while a log is removed
- **WHEN** a log is removed and added again in its slot while a write of the old log's record is in flight
- **THEN** the old write has completed before the slot is free, and a record the new log is told is durable reads back after a restart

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
A failed sync or a failed write SHALL poison every log of the set, the
write being durable or not, of an entry, a record or a table block: nothing more
SHALL be reported flushed, every waiting operation SHALL be reported
dropped, every call but `close` and a read SHALL be refused, and the set
SHALL be closed and reopened to continue. `close`
SHALL wait for every write in flight, complete every operation in
flight, each with its own report, and flush what was appended, unless
the set is poisoned. Errors SHALL be one
type, the same on every backend.

#### Scenario: A failed sync
- **WHEN** a sync fails after entries of two logs were written
- **THEN** neither log's `flushed` rises, and every waiting operation of both is reported dropped

#### Scenario: Reopened after a failed sync
- **WHEN** a set poisoned by a failed sync is closed and reopened, and power is then lost
- **THEN** every entry the reopening reported is found again

#### Scenario: Closed with work in flight
- **WHEN** a set is closed while appends and a trim are in flight
- **THEN** each reports once, the appends as flushed, before the set reports closed, and the pool reopens with no tail unjudged

### Requirement: The same on every backend
The set SHALL pass one contract suite on `SimIo`, `PosixIo` and `UringIo`,
and a model test on the simulated disk with failed syncs, torn writes,
corrupt bits, power losses and process exits, and with writes the disk
loses, tears or misdirects in silence, checking its invariants after
every step and every reopening. With no fault of the disk, on a drive
that writes a block of the pool whole, no log SHALL be reported with ops
missing, with a block read from one copy or with a chunk named twice,
and no slot as unreadable. A hold SHALL end only by its user.

#### Scenario: Contract on three backends
- **WHEN** the contract suite runs on `SimIo`, `PosixIo` and `UringIo`
- **THEN** it passes on each with the same results

#### Scenario: No loss reported that did not happen
- **WHEN** the model test runs with power losses and process exits, sectors the size of the pool's block, and no fault of the disk
- **THEN** no reopening reports ops missing, a block read from one copy, a chunk named twice, an unreadable slot, or a corrupt log

### Requirement: Defaults chosen by measurement
The default durability mode, window and chunk size SHALL be the ones the
bench shows best on the drives measured, on this Mac and on a DGX Spark's
NVMe, with the results in `bench/results/`, including the cost of a sync
against the number of logs it covers.

#### Scenario: Measured
- **WHEN** the bench runs group syncs and durable writes by entry size, writes in flight, number of logs and chunk size on each drive
- **THEN** the results are recorded and the defaults follow them

