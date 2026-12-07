## Context
`longshore_file` gives files, direct I/O, syncs, durable writes, ordered
sequences and one `FileError` over every backend (spec `file-io`), and the
simulated disk models failed syncs, torn writes, corrupt bits, power loss
and process exits (spec `simulated-disk`). `longshore_vsr` needs a journal
per replica group, and a core hosts many groups, each appending in
batches. The design note `openspec/design/VSR Distribution Protocol.md`
(*The write-ahead log*) sketches a log; this change makes it a contract,
and corrects the note where the sketch was wrong (*Corrections to the
note*).

This proposal was evaluated against the elements of thought and the
intellectual standards of Paul and Elder's *Miniature Guide to Critical
Thinking*; the findings and how each was met are listed at the end.

## Goals / Non-Goals
- Goals: logs of entries in op order, written without copies; one sync
  covering every log of a core; `flushed` that a power loss never takes
  back; a restart that finds every flushed entry or says exactly what it
  cannot judge, and never invents, resurrects or silently drops an entry;
  truncation and trimming that hold across crashes; the same on every
  backend; nothing allocated after build.
- Non-Goals: replication; what entries mean; checkpoints, compaction,
  stores; any cryptographic hash of bodies (first principle 4).

## Alternatives considered
The contradiction to resolve: one sync should make every log of a core
durable, yet each log must reuse its own space independently of the
others, at its own pace.

| Layout | One sync for all logs | Logs trim independently | Why not |
|---|---|---|---|
| A ring file per log (this proposal's first draft) | No: a flush per log per batch | Yes | With a hundred groups on a core, a hundred device flushes where one would do; milliseconds each without power-loss protection |
| Segment files per log (the design note) | No | Yes | As above, and files created and removed after build |
| One shared ring per core | Yes | No: the slowest log pins the ring | A lagging replica would stop every group on its core |
| Fixed slots by op number, with a ring of redundant headers (TigerBeetle) | Per log | Yes | An entry's place follows from its op, so no index or search, and the classification of a lost entry is exact. But every slot is the largest entry's size, so variable entries waste space, and it is still a file per log. Its idea of knowing, durably, what was promised is taken up here as the table |
| **A pool of chunks in one file per set** (chosen) | Yes | Yes: a log frees its own chunks | Chunk granularity: a log holds at least one partly used chunk |

## Decisions
- **Where it sits.** A set of state machines over `Io`, built on
  `longshore_file`'s `Files`, which it owns and drives with its own range
  of tokens. Same driving API as `Files` and `Net`. One set a core is the
  intended use; a set holds many logs.
- **Entries are the user's bytes.** A `Format` declares the header; the
  log never re-serializes, so an entry is the same bytes on the wire, in
  memory and on disk.
- **The table is the authority.** Each log has one entry in the set's
  table: whether the slot holds a log, where the log begins, the chunks it
  owns in order, and where it ends, with the checksums of the entries at
  its ends. An entry of the table lies in one block, and a block is
  replaced whole, so everything a log's extent consists of changes in one
  step. A restart reads only what the table names, takes entries only up
  to where the table says the log ends, and takes them only when their
  chain of checksums arrives at the checksum the table holds. What lies
  beyond is not looked at, whatever it is.
- **So nothing on disk has to be undone.** Truncating a log, resetting it,
  trimming it, adding and removing it are each one change of its table
  entry. Nothing is zeroed, no chunk describes itself, and bytes a log no
  longer names (a truncated suffix, a freed chunk, a write that never
  became durable) cannot be taken for the log's again, because they can
  be reached only through an entry of the table that names them, with a
  checksum they would have to match.
- **A pool of chunks.** One file per set, written through when the pool is
  created, so every later write lands in an extent that already holds
  data: no extent conversion, no metadata to sync.
- **One sync.** The barrier is the only sync of the pool: entries, table
  blocks and records all become durable by it, so no two syncs are in
  flight and one sync serves every log.
- **The window.** The distance along a log from the end of what is
  flushed to the end of what is appended, counting the dead space a
  chunk's end leaves, is bounded by the log's window, a size of its class.
- **The log reports; its user decides.** Opening reports what it found and
  what it cannot judge, and holds a log whose table promises more than
  the disk gives. A replicated user repairs from peers; a lone user opens
  with the default policy (C13).
- **Durability by measurement.** Group syncs and durable writes are both
  offered; the default is the one the bench shows faster on the drives
  measured (first principle 7). Durable writes are refused on macOS.

## The contract

Completed in task 0.1 against `longshore_file` as it is built
(`docs/file.md`), reviewed twice (tasks 0.2 and 0.3) and found not ready
both times; this is the contract as reworked after the second review,
around one rule in place of several. *What the reviews changed* lists
every finding and where it is met.

### C1 Layer
`longshore_wal` does no I/O of its own: `Logs` owns a `Files` set of one
file (the pool) and one more slot (its directory, at creation), and
submits only through it. It never blocks, sleeps, spawns, reads a clock or
draws a random number. It works from three places: the call that asks for
something, `on_completion`, and `poll`; each ends by doing whatever its
state now allows (the next write of a creation, a step of a truncation,
the next write of a barrier under way), so no work waits for a call that
does not come. A barrier starts in `poll` alone (C6), which its driver
calls every turn.

**What the set needs of the layer below**, beyond what `docs/file.md`
promises, and as the simulated disk gives it:
- after a process's exit, bytes of a write that completed stay readable,
  durable or not, and no write of the dead process lands after the pool
  is opened again;
- bytes written after a failed sync, and covered by a later sync of the
  file that succeeds, are durable. Where a kernel or a drive does not
  give that, a pool poisoned by a failed sync is not reopened but made
  again, from peers;
- a block of the pool is the drive's unit of atomic write (a logical
  block, as NVMe promises), so a power loss leaves a block old or new.
  The plan takes the pool's block from `Limits`, where it is at least
  4,096 bytes (C2); on a drive whose sector is smaller a block can be
  torn within itself, and C8 says what that costs, which is caution,
  never an entry.
One opener a pool: nothing stops a second set from opening the same file,
and two would overwrite each other.

### C2 Plan
```rust
WalSizes::new(chunk_bytes, chunks)
    .with_class(LogClass::new(logs, entry_max, window_bytes)
        .with_chunks(quota).with_entries(quota))   // up to four classes
    .with_writes(n).with_reads(n).with_spans(n)
    .with_durable_writes(bool).with_token_base(t)
WalConfig::plan(limits, sizes) -> Result<(Limits, WalConfig), ConfigError>
Logs::<F>::new(config, &limits, &mut extents) -> Result<Logs<F>, ConfigError>
```
A class is `logs` log slots with the same sizes: the largest entry, the
window, a quota of chunks and a quota of entries (the entries a log may
hold between its beginning and its end, which sizes its index). The plan:

| Planned | From |
|---|---|
| `FileConfig` | Two files (the pool; its directory while creating); operations for the entry writes in flight (`with_writes`), the reads (`with_reads`), a barrier's table writes and its sync, a record write a log; one path slot; gathered writes of one span more than an entry lies in (`with_spans`) |
| Tokens | Not added to `Limits`: a range of the file set's, one an operation, from `with_token_base` (`WalConfig::token_base`, `WalConfig::tokens`). The ranges of the sets, and of whatever else shares the backend, must not overlap: a completion is routed by its token |
| Block-aligned buffers | The set's own, added to `Limits` and taken from the caller's `Extents` in `Logs::new`: one of zeros, staging for one copy of the table and for a record a log, and one to scan with for each read planned (`with_reads`) |
| Tables | The chunk table (`chunks`), each log's chain (its quota) and index (its entries quota: a place, a length and a checksum each), one tag a `Files` operation |

Refused at plan time, each with its own `ConfigError`:

| Check | `ConfigError` | Why |
|---|---|---|
| The pool's block a power of two of at least 4,096 bytes | `Blocks` | Direct I/O; no backend is built with a smaller block (`Limits::validate`), so the plan returns no `Limits` with one |
| `chunk_bytes` whole blocks; a block-aligned buffer whole blocks | `Blocks` | Direct I/O |
| A block-aligned buffer of at least two blocks | `Blocks` | – |
| The chunks together, and one chunk, at most 2^32 − 1 blocks | `Blocks` | The blocks of the chunks are counted in 32 bits |
| `entry_max` above 0, at most the block-aligned buffer size, and at most `chunk_bytes` once rounded to blocks | `EntryMax` | An entry is scanned in one buffer and lies in one chunk |
| `window_bytes` whole blocks, and `window_bytes ≥ 2 × entry_max` rounded to blocks | `Window` | Direct I/O; the dead space a chunk's end leaves and one entry must fit, or a log could stall (C6) |
| The quotas of every log together at most `chunks`; each quota at least 2 | `Quota` | Every log can own its quota; with two chunks a log can trim one while it fills the other |
| A class's table entry, 128 bytes and 8 a chunk of its quota, at most a block less 40 bytes | `Quota` | An entry of the table lies in one block (C8) |
| No class, more than four, a class of no logs or no entries | `Classes` | – |
| No writes, no reads or no spans | `Counts` | – |
| Durable writes on macOS | `DurableWrites` | `O_DSYNC` does not flush the drive's cache there |
| A count of the set's own that overflows: its log slots, the chunks of every quota together, its operations, the blocks it stages, its buffers; or the backend's buffers of every class, the set's among them, more than a `u32` names | `Tokens` | A backend names its buffers with a `u32`, and is not built from `Limits` that hold more |
| What the file set's plan refuses: more than 1,023 spans an entry (`Spans`), a range of tokens that overflows (`Tokens`), small buffers that hold no path or no list of that many spans (`ClassSize`) | `Files(..)` | `docs/file.md` |

Refused by `Logs::new`, which knows the format:

| Check | `ConfigError` | Why |
|---|---|---|
| The format's header above 0 bytes, at most a block, and at most the `entry_max` of every class | `Format` | The header lies whole in an entry's first block (C3); a class whose largest entry is smaller than a header could take no entry |
| The format's checksum of 1 to 128 bits (`SUM_BITS`, C3) | `Format` | – |
| The caller's `Extents` with as many free buffers as the plan added for the set | `Extents` | A build that fails takes none of them |

Nothing is sized after the plan, and `Logs::new` makes every table once.

### C3 The format
```rust
pub trait Format {
    const TAG: u64;                 // names the format; kept in the pool's header
    const HEADER: usize;            // header bytes, at most one block
    const SUM_BITS: u32 = 128;      // bits of its checksum, 1 to 128
    type Body: Default;             // a body's checksum as it is fed
    fn size(h: &[u8]) -> u32;       // header and body
    fn op(h: &[u8]) -> u64;
    fn parent(h: &[u8]) -> u128;
    fn log(h: &[u8]) -> u64;        // the log's identity
    fn sum(h: &[u8]) -> u128;       // the stored checksum
    fn header_holds(h: &[u8]) -> bool;
    fn body_add(body: &mut Self::Body, bytes: &[u8]);
    fn body_holds(h: &[u8], body: &Self::Body) -> bool;
    fn seal(h: &mut [u8], body: &Self::Body, op: u64, parent: u128, log: u64);
}
```
The header's checksum covers the body's checksum and the parent, so `sum`
is the entry's identity and the parent of its successor, and the `sum` of
one entry fixes every entry before it in its chain. A checksum is at most
128 bits, and a format says how many its own has (`SUM_BITS`; `Plain`'s
has 64): `sum` and `parent` give no value wider, and `seal` is given no
parent wider. A parent its user gives a log, with `reset` (C10), is
refused if it is: an entry sealed after it could not hold it, the log
would flush that entry, and an opening would not find it again. A body
is fed in pieces because an entry may lie in several spans and the
backend lends one buffer at a time. The header lies whole in an entry's
first span, which is at least a block, so a header is at most a block;
and it is at most the largest entry of every class of the set, or that
class could take no entry (`Logs::new` refuses both, C2).

**What a format is given, and what the set believes of it.** Every
function is given `HEADER` bytes that may be anything: a header its user
has not sealed yet, or what a disk gave back where an entry should lie.
`size` and `op` are called before the header's checksum is checked, and
the order of the set's checks is no part of the contract, so no function
of a format may panic on bytes that are no header. The set believes
none of them alone. A size is taken only if it is at least the header
and at most its class's `entry_max`, and fills exactly the blocks of the
spans the entry was given in (an append, a repair) or lies within the
blocks that were read (a walk); a read takes its size from the index. An
entry is taken from a disk only when its header's checksum holds, its
op, its parent and its identity are the ones its log expects, and its
body's checksum holds (C7).

A log's identity is given by its user when the log is added, and should be
drawn at random: the crate has no source of randomness (C1). Logs that hold
copies of one sequence of entries, such as a replica group's, are given the
same identity, so an entry sealed by one is appended to the others as it
is.

The default format, `Plain`, has a 64-byte little-endian header:

| Offset | Width | Field |
|---|---|---|
| 0 | 8 | `sum`: CRC-64/NVME of bytes 8 to 63 |
| 8 | 8 | CRC-64/NVME of the body |
| 16 | 8 | `parent` |
| 24 | 8 | `op` |
| 32 | 8 | `log` |
| 40 | 4 | `size` |
| 44 | 2 | `kind`, the user's |
| 46 | 2 | zero |
| 48 | 16 | the user's |

### C4 The pool
With block `B`, the pool file holds, in blocks:

| Blocks | Holds |
|---|---|
| 0 | The pool's header, copy 0: magic, version, the format's tag, block and chunk sizes, the chunk count, every class; CRC-64/NVME. Written once |
| then | Copy 0 of every table block (C8) |
| then | Copy 0 of every log slot's record (C8) |
| then | The chunks, each `chunk_bytes`, with no header of their own |
| then | Copy 1 of the header, of every table block and of every record, in that order |

The two copies of anything lie on either side of the chunks, at least two
largest entries apart, so no one write that lands in the wrong place
covers both.

`create(path)`: the file is opened new (exclusive), reserved, and written
through with zeros from the set's zero buffer; when those writes have
completed, both copies of every table block (every slot empty) and of
every record (empty) are written; then the file is synced. Only then are
the two header copies written, and the file synced again; then its
directory is opened, synced and closed. So a header that verifies is
never on disk before the zeros, the table and the records under it are
durable, and every copy of every table block and record verifies from
then on: one that does not has been damaged. A crash before the header
is durable leaves a file without a valid header, which `open` refuses as
not a pool, and which its user removes before creating again; one after
it leaves a pool, whether or not `Ready` was reported.

**A log's chain** is the list of chunks in its table entry, in order, and
nothing else: the first holds the log's beginning, the last its end. A
chunk is owned by the log whose entry names it and by no other. For every
chunk of the chain but the last the entry holds how many of its blocks
are used (`used`); the rest of that chunk is dead.

**A place** is a position in the chain and a block in that chunk. An
entry starts at a block, fills `⌈size / B⌉` blocks (the padding is
whatever the caller's buffer holds), is at most its class's `entry_max`,
and never crosses its chunk's end: if it does not fit in what is left, it
goes to the start of a new chunk, and the space left is dead. The next
entry after one that ends at a place lies at that place, or, where that
place is its chunk's `used`, at the start of the next chunk. Distances
along a log count dead space. A log that holds no entry, in memory and
in flight, owns no chunk, and its places are nil: its next entry opens a
chunk. A table entry's chain ends with the chunk `t` ends in, even when
the log has since taken another in memory; an entry whose `t` is the op
before its beginning names no chunk.

**A chunk is free** when no log's chain holds it in memory and no entry
of the newest table on disk names it. A chunk a log drops (by a trim, a truncation, a
reset or its removal) stays the log's, counted in its quota, until the
barrier that wrote the entry without it has completed; only then can any
log take it. So no log ever writes into a chunk that a table on disk
still gives to another, and an append never writes over an entry at or
after its own log's beginning. A log at a quota, or a pool with no free
chunk, refuses with `Full`.

### C5 Appending and the chain
`append(log, entry)` seals the entry in place with the next op, the last
entry's `sum` as its parent and the log's identity, and submits its write.
`append_sealed(log, entry)` takes an entry already sealed and accepts it
only if its op is the next, its parent the last `sum`, its identity the
log's and both checksums hold; otherwise `Chain`. Both return the op at
once, or a refusal with nothing submitted and nothing held. Ops start at
1, or after a `reset`'s op, and have no gaps; the parent of a new log's
first entry is 0. An append is never queued
inside the set: what cannot go now is refused, and its user tries again
after an event, as with `Files`.

An entry lies in one or more spans, each whole blocks from a block
boundary of its buffer, as a direct write needs; `Unaligned` otherwise.
An entry received at another offset is moved by its user before it is
appended. A span of an extent is held by `Files`
until the entry's write completes; a span of a page of the receive area is
held by the caller until `Landed { log, op }` reports the log's writes
complete through that op, or until `Closed`, or `lost`, if the set is
poisoned first: a write in flight may still read the page.

### C6 Flushing
- **A log's target** is the highest op at or below which every entry's
  write has completed. Writes complete out of order, so the target waits
  for the lowest write still in flight.
- **The barrier is the set's only sync.** A barrier is due when a log's
  target is above its `flushed`, when a log's table entry is to change
  (C10), or when a record's or a repair's write has completed that no
  barrier covers. A barrier starts in `poll`, which the driver calls
  after it has given the set a turn's completions, so one barrier takes
  everything that turn landed; started at the first of several
  completions it would give each its own sync. When one is due and none
  is in flight, the set writes
  the new version of every table block that holds a changed entry (C8),
  each entry with the log's present `flushed` and its target, all of
  them taken at one moment, and, when those writes have completed,
  submits a data sync of the pool. When the
  sync completes, each log's `flushed` becomes the target its entry was
  written with, every change of an entry in it has taken effect, and
  every record and repair whose write completed before the sync was
  submitted is durable.
- **With durable writes** (`O_DSYNC`) the barrier is the table blocks'
  writes alone, and an entry is written with `flushed` equal to its
  target: every entry write it covers was durable when it completed.
- **A log changed under a barrier.** A truncation, a reset or a removal
  that takes effect in memory after a barrier took the log's target and
  before that barrier completes, whenever it was accepted, changed the
  log under it. When that barrier completes it raises nothing for that log; the
  next barrier writes the log as it now is.
- So one barrier makes every log of the set durable, no two syncs of the
  pool are ever in flight, and every `flushed` an entry of the table
  holds was durable before the entry was written: made so by a barrier
  that completed, or lying below such a one.
- `flushed` rises only by a barrier, and `Flushed { log, op }` reports
  it: rises not yet taken by the user are reported as one, the highest.
  It is lowered only by its user: a truncation below it (C10), or the
  truncation `Policy::Alone` makes for it (C13).
- **Confirming.** After a barrier with group syncs, a log's entry on disk
  shows `flushed` below what the log has now reported. So a barrier that
  raised a log's `flushed` makes another due at once, which writes such
  an entry again with its `flushed` as it then is. Under load that is
  the next batch's barrier and costs nothing; a set that falls idle
  runs one barrier more, and opening's barrier does the same for every
  log it opens (C7). Until it completes a restart treats the entries
  between as it treats any last barrier's (C7). Every barrier takes the
  next number, whether or not it writes a block of the table; the first
  is 1.
- **The window.** The distance (C4) from the end of a log's `flushed`
  entry to the end of its last appended entry never exceeds its window: an
  append that would exceed it is refused with `Window`. The plan's lower
  bound on the window (C2) makes the first append after a flush always
  fit.
- An entry write that fails leaves a gap no target can pass: the set is
  poisoned (C11).

### C7 Opening, and what a restart finds
`open(path, policy)` reads the header, then both copies of every table
block and of every record (C8). A read that fails, at opening, counts as
bytes that do not verify, and a place that does not verify is read once
more before it is judged: a copy of the header, of a table block or of a
record as a whole; an entry by its first block alone, and then by
exactly the blocks its header names, so that a block beyond an entry
cannot take the entry with it. Only a pool with no readable header, or
one whose header does not match the plan, fails to open. An entry of the
table whose numbers do not keep the plan's bounds makes its copy of the
block one that does not verify. So does a barrier number of `u64::MAX`,
and a record copy whose own number or whose `born` is that does not
verify either: no set writes it (*Bounds*), and the numbers that go on
from the highest found would have nowhere to go. From each slot's
entry in the newer copy of its table block the set has the log's
beginning, its chain, and two ends: `F`, the `flushed` the entry was
written with, and `t ≥ F`, its target, each an op, the `sum` of that op's
entry and the place where it ends.

Each log is then walked, as many logs at once as reads are planned, each
walk in a scan buffer of its own. The walk starts at the beginning's
place with the beginning's op and parent, and at each place takes the
entry found there if its header holds, its op is the next, its parent is
the last `sum`, its identity is the log's, its size is one its class takes
and ends within its chunk's `used` (or, in the last chunk, at or before
`t`'s place), and its body holds; the next place follows from C4. Every
body is verified: a log does not report what it has not checked.

- **Up to `F`**, the walk stops at the first place where no such entry is
  found; an entry with op `F` is taken only with `F`'s `sum`, ending at
  `F`'s place. The last op taken is the **prefix**, `P`. Nothing after it
  is searched for: a log is a chain without gaps.
- **From `F` to `t`** the entries are taken together or not at all: if the
  walk arrives at op `t` with `t`'s `sum` at `t`'s place, `P = t`;
  otherwise `P = F`, whatever lies between.
- **Beyond `t`** nothing is read.

Then, for each log:

- **`P = t`, both copies of its table block verified, and its entry
  bears no hold mark: the log is open**, its end and its `flushed` are
  `t`, and no `Flushed` follows: the report says it.
- **`P < F`: the ops from `P + 1` to `F` were durable and are missing:
  the disk lost them.** The log is **held**.
- **`F ≤ P < t`: the ops from `P + 1` to `t` are unjudged.** They were
  written before the entry of the table was, and the barrier that would
  have made them durable either did not complete, or completed, reported
  them flushed, and the disk lost them since; the two cannot be told
  apart. The log is **held**. With durable writes `F = t`, and no tail is
  unjudged.
- **One copy of its table block did not verify: the log is held**,
  whatever `P` is, and reported with `table: OneCopy`: the copy that
  verifies may be the older, and the log may have reported more flushed
  than it shows.
- **Neither copy verified: the slot is reported `Unreadable { slot }`**
  and is free: it holds no log, takes `add`, and the chunks its log
  owned are free. So is a slot that the one copy that verified shows
  empty: the copy lost may have held a log added since.

**A chunk named twice.** A log's claim to its chunks is in doubt when its
table block was read from one copy, or its entry is marked as held for
its table block or for a chunk named twice; a mark for missing or
unjudged ops puts nothing in doubt. A chunk that two entries name
belongs to the log whose claim is not in doubt. If neither is, or both
are, the drive lost a table block it reported written: both logs are
held, reported with `table: Conflict`, and the chunk is no one's. Two
logs found with one identity are held the same way. A held log's chain
is cut, in memory, before the first chunk that is not its own: the walk
ends there and a repair there is refused with `Chain`. The chunks from
the cut on that no other log owns are kept, neither the log's nor free,
and a cut stands, until the set is opened again: an entry on disk may
name them until then (C4).

**A hold is marked.** Before a held log is reported, opening's barrier
writes its entry with a mark: the reasons it is held, as a set, and the
prefix found. The entry is otherwise as it was read. So a hold does not
rest on what a later barrier, writing the same block for another log,
may put right. An opening that finds a mark adds the reasons it finds
itself and keeps the lower prefix. A log marked for its table block or
for a chunk named twice is held by every later opening, whatever else
it finds, until its user truncates, resets or removes it. A log marked
only for missing or unjudged ops, and found whole to `t`, is whole: its
repairs were finished, or the first reading was at fault. Opening
writes again what it took above the mark's prefix and clears the mark,
and the log is open. The same barrier writes the entry of every log
that opens with `F` below `t`, so that what the report calls flushed is
confirmed (C6). The marking barrier writes over the copy of a block
that did not verify; if that copy was the newest and only misread, the
block is from then on the version before it.

The set's barrier numbers go on above the highest found in any table
block or record.

**A held log** accepts reads through its prefix, `set_record`, `repair`,
`truncate`, `reset` and `remove`, and refuses appends with `Held`. Its
table entry stays as it was read, but for the mark, so the hold and its
report survive every barrier and every restart until its user resolves
it:

- `repair(log, entry)` takes a sealed entry with op `P + 1`, the last
  `sum` as its parent and the log's identity, both of its checksums
  verified, and writes it where C4 places it. It is refused with `Chain` if it cannot be the entry the
  table names: if it would end beyond its chunk's `used` or beyond `t`'s
  place, or has op `F` or `t` and not that op's `sum` and place. Once
  its write has completed, the walk goes on from it as opening's does,
  over entries intact beyond it, and every entry it takes above `F` is
  written again in place. The prefix moves, and `Repaired { log,
  prefix }` reports it, only once a barrier has covered what was
  written. When the prefix reaches `t` the next barrier writes the
  entry without its mark, and when that completes the hold ends, with
  `flushed` at `t`; a log held for its table block, or for a chunk named
  twice, needs a truncation or a reset instead. Above `F`, a repair's
  progress holds across a restart only once it has reached `t`: until
  then a restart finds the prefix at `F` again, and the same entries are
  repaired again.
- `truncate(log, after)` with `after ≤ P` ends the hold by accepting the
  log as ending there (C10): its user decides that what is missing or
  unjudged is not needed, or is gone. An `after` above `P` is refused
  with `Range`.
- `reset(log, after, parent)` with `after` at or above `t`, and `remove`,
  end it by giving the log up.

A held log's opening writes again, as below, every entry it takes above
the prefix its mark holds: those were repaired, and a repair's write may
have been left readable and not durable by a sync that failed.

**What a held log's prefix is worth.** The prefix of a log with `P < F`
is as found, not yet vouched for by the table: every entry of it
verifies and chains from the beginning, and it is fixed by `F`'s `sum`
only once a repair arrives there. If the drive lost a write in silence
after a truncation, it can hold an entry the truncation voided. A log
read from one copy of its table block may be a version behind: it can
show entries since truncated, a beginning since trimmed away, or a log
since removed or reset. So a replicated user serves and accepts nothing
from a held log's prefix that its peers have not confirmed. A repair
with the entry a peer holds is refused with `Chain` if the prefix is not
the peer's; its user then truncates lower.

**A corrupt entry of an open log.** `read` reports it as `Corrupt { op }`
(C9). `repair(log, entry)` on an open log takes a sealed entry for an op
the index holds, with the `sum` and the length the index holds for it
and both checksums verified; anything else is refused with `Chain`. One
is in flight for a log at a time, and the log takes appends, reads and
`set_record` meanwhile. Its write may be left readable and not durable
by a sync that fails, below `F`, where opening writes nothing again. So
first a barrier writes the log's entry with the mark `repairing`, its
prefix the op before; then the entry is written in place; then a
barrier covers it, and `Repaired` reports it; and the barrier after
that writes the entry without the mark. An opening that finds the mark
writes again what it takes above its prefix, as for any mark, and
clears it; `repairing` holds no log.

**What opening makes durable before it reports.** A restart cannot tell
whether what it reads is durable: after a process's exit, or after a
failed sync, bytes can be read that no later sync would save. What a
table entry shows as `flushed` was made durable by a barrier that
completed (C6); everything else the report rests on is written again
before the report is made: the blocks of every entry taken above `F`,
from the buffer in which they verified, and the copy that was read of
every table block and of every record, each in place with the bytes
that were read, followed by one sync. A table block of which a copy did
not verify is then written by opening's barrier, over that copy; one of
which neither copy verified, in both, one after the other before its
sync, since a copy only misread may still verify later with a higher
number than the barrier's. A
write that puts the same bytes where they are changes nothing if it is
lost or torn. Then one barrier marks the holds and, under
`Policy::Alone`, makes its truncations (C13). Only then is each log
reported, `Opened { log, report }`, and then `Ready`. The report holds the beginning's op, `P`, `F`, `t`, why the log
is held if it is, and whether the table block and the record were read
from two copies or one. Opening judges an entry by what it holds,
whichever durability mode wrote it.

### C8 The table and the records
- **The table** is an array of blocks, each in two copies. A block holds
  the entries of some log slots of one class, as many as fit, under a
  head (magic, the number of the barrier that wrote it, its own index and
  copy) and a CRC-64/NVME. A barrier writes a block's new version to the
  copy that does not hold its newest (a copy that does not verify counts
  as not holding it; of two with one number, as creating leaves them,
  copy 0 is the newest), with every entry in it as it now stands: a held
  log's as it was read, with its mark, and every other log's with its
  present `flushed` and target. Reading takes the copy that verifies
  with the higher barrier number. A table block is written by a barrier,
  and by opening when it writes again what it read, and by nothing else.
- **A log's entry** is 128 bytes and 8 for every chunk of its class's
  quota: whether the slot holds a log; its identity; the number of the
  barrier that added it (`born`); the beginning (its op, the parent of
  its first entry, its place); `F` and `t`, each an op, a `sum` and a
  place; a mark; the count of chunks in its chain; and for each its
  number in the pool and its `used` blocks. *Layouts* gives the bytes.
- **A block is replaced whole.** A write of one block is taken to be
  atomic under a power loss, as NVMe promises for a logical block. Safety
  does not rest on it: a block torn within itself fails its checksum,
  its other copy is read, and its logs are held with `table: OneCopy`.
  No entry is lost by that, but on a drive whose atomic unit is smaller
  than the pool's block a power loss during a barrier holds logs that
  nothing happened to, and a lone log then waits for its user. The
  pool's block is to be the drive's atomic unit (C1). It is at least
  4,096 bytes (C2), so a drive with sectors of 512 bytes that does not
  write eight of them as one is such a drive; the model's campaign
  `blocks_torn_within_themselves` runs the set on one.
- **A log's record** is the area its user owns: two blocks, one copy in
  each, holding a sequence number, the slot, the copy, the log's `born`,
  the length and bytes of the area (the rest of the block, which is the
  block less 48 bytes: 4,048 with blocks of 4,096, the least there are;
  state that needs more is an entry or a file of its user's) and a
  CRC-64/NVME. `set_record`
  writes the copy that does not hold the higher number, whatever log
  wrote it (copy 1 when the numbers are equal, copy 0 when only copy 1
  verifies), numbered one higher than the highest that verifies, or 1,
  and its operation completes only once a barrier has covered it (C6).
  When neither copy verified at the last opening it writes both, copy 0
  and then copy 1, before the barrier: a copy only misread may still
  verify later, with any number, and must not be taken over the record
  `RecordSet` reported. Reading takes the copy that verifies with the higher number and
  the log's `born`; a record of another `born` is an earlier log's, and
  the area is empty. One `set_record` is in flight for a log at a time;
  another is refused with `Busy`.
- **A record copy that does not verify** is reported with the log
  (`record: OneCopy`, or `record: None` with the area empty): the copy
  read may be older than the last its user was told was durable. It does
  not hold the log; what it means is its user's to say. Opening writes
  the copy that did not verify again from the one that did, as it does
  for the pool's header, so that one fault does not leave the next to
  take the last copy.
- The record takes no part in where a log begins or ends, so no order
  between a record and the table has to be kept.

### Layouts
Everything is little-endian; bytes not named are zero; a block's last
eight bytes are the CRC-64/NVME of all before them. A place is a
position in the chain and a block of that chunk, each 32 bits; an entry
that ends at its chunk's end has the chunk's blocks as its block.

**The pool's header**, one block:

| Offset | Width | Field |
|---|---|---|
| 0 | 8 | magic `LSWALPL3` |
| 8 | 4 | version, 1 |
| 12 | 4 | bytes of a block |
| 16 | 8 | the format's tag |
| 24 | 4 | blocks of a chunk |
| 28 | 4 | chunks |
| 32 | 4 | classes |
| 40 | 24 a class | logs (4), `entry_max` (4), window bytes (8), chunk quota (4), entries quota (4) |

**A table block.** Log slots are numbered through the classes in their
order; each class's slots fill table blocks of its own, as many entries
to a block as fit in its bytes less 40, in slot order.

| Offset | Width | Field |
|---|---|---|
| 0 | 8 | magic `LSWALTB3` |
| 8 | 8 | the number of the barrier that wrote it; 0 as creating leaves it |
| 16 | 4 | the block's index in the table |
| 20 | 4 | its copy, 0 or 1 |
| 24 | 4 | the class of its entries |
| 28 | 4 | its entries |
| 32 | – | the entries |

**A log's entry.** A slot that holds no log is all zero.

| Offset | Width | Field |
|---|---|---|
| 0 | 4 | 1 if the slot holds a log |
| 4 | 4 | chunks in the chain |
| 8 | 8 | identity |
| 16 | 8 | `born` |
| 24 | 8 | the beginning's op, at least 1 |
| 32 | 16 | the parent of the first entry |
| 48 | 8 | `F`'s op |
| 56 | 16 | `F`'s `sum` |
| 72 | 8 | `t`'s op |
| 80 | 16 | `t`'s `sum` |
| 96 | 4 | the beginning's block, in the chain's first chunk |
| 100 | 8 | `F`'s place |
| 108 | 8 | `t`'s place, in the chain's last chunk |
| 116 | 4 | the mark: 1 ops missing or unjudged, 2 the table block, 4 a chunk or an identity named twice, 8 repairing, added together; 0 for none |
| 120 | 8 | the mark's prefix; 0 without a mark |
| 128 | 8 a chunk | its number in the pool (4) and its `used` blocks (4); 0 for the last |

With `F` at the op before the beginning, `F`'s `sum` is the parent of the
first entry and its place the beginning's. An entry whose chain is empty
has every place zero. An entry that breaks one of these, or holds a
chunk, a place or a count outside the plan's, makes its block one that
does not verify (C7).

**A record**, one block:

| Offset | Width | Field |
|---|---|---|
| 0 | 8 | magic `LSWALRC3` |
| 8 | 8 | its number; 0 as creating leaves it |
| 16 | 4 | the slot |
| 20 | 4 | the copy, 0 or 1 |
| 24 | 8 | the `born` of the log it belongs to; 0 as creating leaves it, which is no log's |
| 32 | 4 | bytes of the area |
| 40 | – | the area |

### C9 Reading and the index
Each log keeps, in memory planned at build, its chain of chunks and the
place, length and checksum of every entry from its beginning to its end.
An append beyond the entries quota is refused with `Full`.
`read(log, op, into)` reads one entry into the caller's memory and verifies
it against the checksum the index holds; an entry that fails is
`WalError::Corrupt { op }`, never returned as good; one that its log
dropped while the read was in flight (a trim, a truncation, a reset) is
`WalError::Gone`. A read of an op whose write has not completed is
refused with `Busy`, and one beyond a held log's prefix with `Range`.

### C10 Truncating, trimming, resetting, adding and removing
Each is one change of the log's table entry, in effect and reported when
the barrier that wrote it completes; a crash before that leaves the log
as it was. One such operation is in flight for a log at a time (`Busy`).
- `truncate(log, after)`, for `after` from the op before the beginning to
  the last: appends are refused from the call on, and the log's entry
  writes in flight are waited for, since a write of a voided entry that
  landed after a new one at its place would replace it. Then the log
  ends at `after` in memory: its end, its target and, if it was above,
  its `flushed` become `after`, and the chunks after the one `after`
  ends in are dropped (every chunk, if the log is now empty). The entry
  is written by the next barrier; `Truncated` reports it, and appends
  are taken again, the first at the place where `after` ends. Nothing
  beyond `after` is touched: the table no longer names it.
- `trim(log, through)`, for `through` from the beginning to the log's
  `flushed`: the beginning becomes `through + 1` and its place, the
  entries through `through` leave the index, and every chunk before the
  beginning's is dropped; if `through` is the last op appended, the log
  holds no entry, every chunk is dropped, and its next entry opens a
  chunk (C4). Appends go on meanwhile. `Trimmed` reports it.
- `reset(log, after, parent)`, for `after` at or above the last op and
  a `parent` no wider than the format's checksum (C3; `Range`
  otherwise): the
  log's entry writes in flight are waited for; then the log is empty,
  its beginning is `after + 1` with `parent` as the parent of its first
  entry, its `flushed` and target are `after` with `parent` as their
  `sum`, and every chunk is dropped. `Reset` reports it.
- `add(class, identity)` takes a free slot of the class: its entry holds
  an empty log beginning at op 1, with the barrier's number as `born`.
  `Added` reports it, and the log takes appends from then.
- `remove(log)`: from the call on the log takes nothing but reads, and
  every write of the log in flight is waited for, of an entry, a record
  or a repair, each reporting as its own; then the entry says the slot
  holds no log, and every chunk is dropped. `Removed` reports it; the
  handle is stale, and the slot takes `add` again.

A dropped chunk is free once the barrier has completed (C4).

### C11 Failures
- A failed barrier, a lost durable write, or an entry, record, repair or
  table write that fails for any reason poisons the set: `Files` has
  poisoned the pool, or a gap is left that no barrier can pass. Nothing
  more is reported flushed, every operation in flight reports `Dropped`,
  every later call but `close` and `read` is refused with `Poisoned`,
  and `Poisoned` is reported once, with why. A read is taken until the
  set is closed, of an entry whose write had completed, and reports as
  ever (C9): it reads what is on the disk and changes nothing, and what
  it gives verifies or is not given. The set is closed and opened again
  to continue.
  Opening believes as durable only what a table shows flushed and writes
  again everything else it reports (C7), so what a failed sync left
  readable but not durable is made durable or is not reported. A failed
  read poisons nothing.
- `WalError` is one flat type, the same on every backend, carrying the
  `FileError` where a file operation failed. It says why a creation or
  an opening failed (`File`, `NotAPool`, `Mismatch`, `Short`), why the
  set is poisoned (`File`, `Short`), and how a read ended (`Corrupt`,
  `Gone`, `Short`, `File`).

### C12 Events and bounds
Every accepted operation reports exactly once: `Ready`, `Failed`,
`Opened`, `Added`, `Removed`, `RecordSet`, `Truncated`, `Trimmed`,
`Reset`, `Repaired`, `Read`, `Closed`, or `Dropped` when the set is
poisoned under it. An append reports through its log: `Landed` when its
write and every one before it has completed, `Flushed` when it is
durable; an append truncated or reset away, or not yet flushed when the
set is poisoned, is reported by that.

`close` is accepted when the set is ready or poisoned, and refused with
`NotOpen` when it has no pool or is creating, opening or closing one;
every call after it is refused with `NotOpen`. It waits for every write
and read in flight, of entries, records and repairs; then, unless the
set is poisoned, a barrier covers everything written and completes
every operation in flight, each reporting its own event, and a last one
confirms every log's entry (C6); then, once every event that waits has
been taken, the `Ready` of the creation or the opening among them, the
pool is closed and `Closed` is reported. So what was appended before a
close is flushed by it, no accepted operation goes unreported for it,
and a pool closed this way opens with no tail unjudged, but for a log
that was held when it was closed.

Events are kept one a log and kind, and one a read, so their memory is
planned and not pulling them loses none; an operation of a log is refused
with `Busy` while the event of its last is not taken, and `create` and
`open` while an event of the set itself (a `Failed`, a `Closed`) waits.
Of what waits at once, `next_event` gives the set's own events first,
then the reads', then each log's (`Landed` before `Flushed`, its change
last), then an opening's `Ready`; `Poisoned` comes after the reads and
after what the logs had landed, flushed, recorded and repaired by then,
and before their `Dropped`. Refusals come at
once, typed, with nothing submitted and no hold kept: `Full`, `Window`,
`Chain`, `TooLarge`, `Unaligned`, `Stale`, `Busy`, `Held`, `NotOpen`,
`Poisoned`, `BadPath`, `Extent`, `Range` (an op, a class or an identity
the set does not take: `add` refuses an identity a log of the set already
has; or a parent wider than the format's checksum, C3). `docs/wal.md`
lists when each arises.

### C13 Policies on opening
- `Policy::Report`: open as C7 says and let the user resolve what is
  held. For a replicated user.
- `Policy::Alone`: for a log without peers. A log held only for an
  unjudged tail is truncated at its prefix by the set itself, with one
  more barrier before it is reported, and opens there; its report still
  names the range that was unjudged. That is the one case in which the
  set lowers a log's end unasked, and it can cut entries the log had
  reported flushed, if the disk damaged them before a barrier confirmed
  them (C6). A log held for any other reason (ops missing, its table
  block, a chunk or an identity named twice) is reported held, its
  report's `corrupt()` giving the first op after its prefix, and stays
  held, for its user to truncate knowingly, since
  there is no copy to repair it from.
- The policy is the set's. A set that holds replicated logs and lone ones
  opens with `Policy::Report`, and its user truncates a lone log at its
  prefix itself.

### State tables

**The set**

| State | Accepts | Left by |
|---|---|---|
| Empty | `create`, `open` | either accepted → Making or Opening |
| Making | nothing | the last step done → Ready (`Ready`); a step failed → Empty (`Failed`), the file closed |
| Opening | nothing | what was read written again and synced, and the barrier done that marks the holds and makes `Policy::Alone`'s truncations → Ready (`Opened` a log, then `Ready`); no readable header, or a write or the sync failed → Empty (`Failed`), the file closed |
| Ready | everything | `close` → Closing; a poisoning failure → Poisoned |
| Poisoned | `close`, reads | `close` → Closing |
| Closing | nothing | writes and reads in flight done, the last barriers done unless poisoned, every event that waited taken, the pool's close reported → Empty (`Closed`) |

`lost` (after `SimIo::power_loss` or `process_exit`) returns any state to
Empty, reporting nothing, releasing every hold, allocating nothing.

**A log slot**

| State | Accepts | Left by |
|---|---|---|
| Free (and a slot reported unreadable) | `add` | accepted → Adding |
| Adding | nothing | its entry's barrier done → Open (`Added`) |
| Open | appends, reads, `set_record`, `truncate`, `trim`, `reset`, `remove` | a removal's barrier done → Free (`Removed`) |
| Held | reads, `set_record`, `repair`, `truncate`, `reset`, `remove` | a repair whose prefix reaches `t` (and the table block read from two copies), a truncation or a reset → Open; a removal → Free |

With an operation in flight (`trim`, `truncate`, `reset`, `repair`) a
log takes reads and `set_record`, and appends too during a `trim` or
the repair of an open log; every other call is `Busy`. With a `remove` in flight it takes reads
alone.

**A chunk**

| State | Left by |
|---|---|
| Free | taken by a log's append → Owned |
| Owned | dropped by its log (a trim, a truncation, a reset, a removal) → Dropped |
| Kept: cut from a held log's chain, and no other log's | the set opened again |
| Dropped: still its log's on disk, and in its quota | the barrier that wrote the entry without it completes → Free |

**An entry of the index**

| State | Left by |
|---|---|
| Written (write in flight) | the write completes → Landed; fails → the set Poisoned |
| Landed | a barrier whose target reached it completes → Flushed |
| Flushed | trimmed, truncated or reset away |

### What the set does with each outcome of `Files`

| Operation of the set | `Files` outcome | The set |
|---|---|---|
| Any call | `Full` (no slot or no room now) | Refuses its caller with `Busy`, or, for its own next step, tries again from the next `on_completion` or `poll` |
| Any call | another refusal | Refuses its caller: `Unaligned`, `TooLarge`, `BadPath`, `Extent` as they are |
| Entry write | done whole | The entry is Landed; a barrier is due |
| Entry, record, repair or table write | any error, or done short | Poisoned |
| Barrier's sync | done | Every log's `flushed` rises to its target unless the log changed under it; the changes of entries it wrote take effect; records and repairs it covered are durable |
| Barrier's sync | any error | Poisoned |
| Read of an entry | done whole and it verifies | `Read` with its length |
| Read of an entry | done but it does not verify | `Read` with `Corrupt { op }`, or `Gone` if its log dropped it meanwhile |
| Read of an entry | short (the file ended) or any error | `Read` with the error; nothing poisoned |
| Read while opening | error or short | The bytes count as not verifying (C7); with no header copy readable, `Failed`, the pool closed, the set Empty |
| Write or sync while opening | any error | `Failed`; the pool closed; the set Empty |
| A step of creating | any error | `Failed`; the file closed and left for its user to remove; the set Empty |
| The pool's close | any outcome | `Closed`; the set Empty |

### Bounds, and what happens at each

| Bound | Reached when | Then |
|---|---|---|
| Free chunks | every chunk owned or dropped (not reachable while quotas fit the pool; kept as a check) | `Full` |
| A log's chunk quota | it owns its quota, dropped chunks included | `Full`, until a trim's barrier |
| A log's entries quota | beginning to end holds it | `Full`, until a trim |
| A log's window | unflushed distance would pass it | `Window`, until a `Flushed` |
| Entry writes in flight | `with_writes` | `Busy` |
| `Files` operation slots | every slot in flight | `Busy` |
| Reads in flight | `with_reads`; opening walks as many logs at once | `Busy` |
| Record's user area | longer than the block leaves | `TooLarge` |
| Ops | `u64::MAX` | `Full` |
| Barrier numbers, and a record's numbers | `u64::MAX` | Not reached by counting: one a barrier, one a `set_record`. A number is also read from the disk, so the end is closed there: a table block that bears `u64::MAX`, or a record whose number or `born` is that, does not verify at opening (C7), and the numbers that go on from the highest found do not overflow |
| A slot's generation, in a handle | 2^32 removals of the slot's logs and closes, losses and failed creations and openings of its set | It comes round: a handle kept from 2^32 of them ago would be taken for the log then in the slot. Not reached in use: a removal costs a barrier, a close the pool's close and an opening before the next, a failed creation or opening a file operation; `lost` answers a power loss or a restart, which no process and so no handle outlives; and the handle would have to be kept, unused, through them all |

### Why it holds
The arguments the contract rests on, each checked by an invariant below.

1. **What a restart takes was appended, and not cut away since.** It
   takes entries only through a table entry, up to `t`. An entry of the
   table is written whole or not at all, and names `t` only after the
   writes of every entry up to it completed, with no write of an older
   entry at those places still in flight (C10). A chain that arrives at
   `t`'s `sum` is, entry by entry, the chain that was appended: each
   `sum` covers its entry's parent (C3). Bytes of a truncated suffix, of
   a chunk since given to another log, or of a write that was lost, can
   stand at a place the table names only as something that does not
   arrive there.
2. **What was reported flushed is found, or reported.** `flushed` is
   reported only when a sync completed after the table block naming the
   op as target was written; that block is then durable, and is the
   newest or older than the newest. So the newest block of a log names
   every op the log reported flushed at or below its `t`, unless its user
   truncated them away; and it shows them at or below `F` once it was
   confirmed. A restart finds them in the prefix, or holds the log.
3. **Nothing is reported that could vanish.** Before a report, everything
   not shown flushed by a table is written again and synced (C7).
4. **No chunk has two owners.** A dropped chunk is taken again only when
   the table on disk no longer gives it to its log (C4).
5. **Logs do not depend on each other.** Each log's extent is one entry
   in one block; a barrier that is cut by a power loss leaves each entry
   old or new.

### What is not detected
The set finds what a checksum or a chain shows. It does not find:

- **A table block or record that the drive reports written and synced
  and does not hold**, with the block it replaced still intact. The older
  version then reads as the newest: entries reported flushed since are
  not looked at, entries truncated since are back, a beginning trimmed
  since is where it was, a log removed or reset since is there again,
  and a record reverts. Every other damage to a table block or record is
  found (C8), and this one too where it makes two logs name one chunk
  (C7).
- **A second set that opens the same pool** (C1).
- **Damage that leaves a checksum intact**: CRC-64 is not a
  cryptographic hash (first principle 4), so a forged entry, or a
  collision of 1 in 2^64, passes.

An entry write that the drive loses, tears or puts in the wrong place
and reports done, and a bit that flips on the medium, are found: by a
read, as `Corrupt`, and by a restart, as ops missing or unjudged.

### What the reviews changed
Task 0.1 completed the contract against `longshore_file`. Task 0.2, an
independent review, found ten faults and eleven gaps; its corrections
(epochs raised by every cut, chunks that describe themselves, a floor in
each record, a flush table of two ops a log) were reviewed in task 0.3,
which found nine faults more, four of them with no fault of the disk,
several brought in by those corrections. Their common cause was that a
log's extent was put together, at a restart, from pieces written at
different moments: chunk headers, a record, a table. The contract above
keeps a log's whole extent in one entry of the table, written in one
step, and reads nothing the entry does not name. The pieces, and the
rules that kept them in step, are gone.

| Finding of the second review (0.3) | Met by |
|---|---|
| A reused chunk could chain truncated entries back: entries carry no epoch, and a chunk's header and its entry settle separately | Chunks have no headers and logs no epochs. A restart reads only what the table names, to `t`, and takes it only if it arrives at `t`'s `sum` (C7, *Why it holds* 1) |
| The table and the record's floor claimed `flushed` before it was durable (reset, opening, truncation) | No floor. An entry's `flushed` is always one a completed barrier made durable, or lower (C6); opening writes a `flushed` only after it has written again and synced what it covers (C7, C13) |
| The window refused every append after a cut, since the dead space of the cut chunk was counted | A truncation leaves the log at the place where it now ends; nothing is dead but a chunk's end (C10) |
| A barrier in flight at a truncation raised `flushed` back over the cut | A barrier raises nothing for a log changed under it (C6) |
| A cut where no chunk exists was undefined | A log that holds no entry owns no chunk; a place is a position in the chain (C4, C10) |
| One lost chunk header put truncated entries in place of flushed ones, silently | No chunk headers. The chain is in the entry of the table; a table block that does not verify holds its logs (C7, C8) |
| The write-back covered entries only, not chunk headers and records | Everything a report rests on and no table shows flushed is written again: entries above `F`, table blocks, records (C7) |
| Opening erased the evidence of an unjudged tail before its report was read | A held log's entry is changed in nothing but its mark until its user resolves the hold; only `Policy::Alone` truncates, as its stated meaning (C7, C13) |
| A stale record was detected in one case of four | The record is the user's area alone; every copy that does not verify is reported (C8) |
| Operations in flight at `close` | C12 |
| How a hold ends | C7: a repair that reaches `t`, a truncation, a reset, a removal |
| A page span when the set is poisoned | Held until `Closed` or `lost` (C5) |
| A repair with an entry of another size | Refused with `Chain` when it cannot be the entry the table names (C7) |
| The table's size: one block held some 250 slots | Table blocks by class, as many as its logs need; an entry in one block (C2, C8) |
| No invariant against a loss reported that did not happen | W10 |
| W2 under silent faults | W2 is by the set's own account; *What is not detected*; W11 |

The first review's findings stand met, most of them more simply:

| Finding of the first review (0.2) | Met by |
|---|---|
| Truncation zeroed what a restart's walk could reach, so voided entries beyond a hole returned when an identical prefix was appended again; a reset likewise | Nothing is zeroed and nothing beyond `t` is read (C7, C10) |
| A new chunk's header could be lost while later entries of it landed | No chunk headers; the chain is in the table (C4) |
| `flushed` and the table were never lowered, so a truncation below `flushed` was read as a loss | A truncation lowers both in the log's entry (C10) |
| Chunks past the prefix counted as live | A chunk is a log's only if its entry names it (C4) |
| The state after opening was unstated; entries read after a process's exit are not durable | Opening writes again and syncs before it reports (C7) |
| After a failed sync, bytes are readable that no sync makes durable | The same (C7, C11) |
| A hold did not survive the next barrier | A hold is marked in the log's entry (C7, C8) |
| The older record copy kept a truncation's mark | A truncation writes no record (C10) |
| The tail was judged clean on a stale table | An entry holds `flushed` and target; a block read from one copy holds its logs (C7, C8) |
| A crash while creating could keep the header and lose the zeros | The fill is synced before the header is written (C4) |
| Two syncs of the pool could be in flight | The barrier is the only sync (C6) |
| The record did not hold the beginning's place | The entry of the table does (C8) |
| The index's size and the read for a checksum | The index holds each entry's checksum (C9) |
| An append truncated away or in flight at `close` reported nothing | C12 |
| A page span's holder never saw the write's event | `Landed` (C5) |
| Opening's writes failing; a failed creation's file | The outcome table |
| The barrier was due only to entry writes | C6 |
| Held refused `set_record`; `trim` had no lower bound | The state table; C10 |
| A read racing a trim or a cut | `Gone` (C9) |
| Two logs of a set with one identity | Refused at `add` (C12) |
| A slot with chunks and no record; a lost table | `Unreadable`; `table: OneCopy` (C7) |
| One bad block hides a chunk of flushed entries | They are missing, and repaired where they lay (C7) |

Task 0.4, the third review, was of the contract as reworked. It found no
sequence without a fault of the disk that breaks W1 to W4 for appending,
flushing, truncating, trimming or resetting, and found these at the
edges:

| Finding of the third review (0.4) | Met by |
|---|---|
| A half-made pool opened as a pool: the header shared a sync with the table and the records | The table and the records are synced before the header is written (C4) |
| A record reported durable was lost across `remove` and `add`; `close` did not wait for record writes | `remove` and `close` wait for every write in flight; `set_record` is refused during a `remove`; the copy a record write takes is stated (C8, C10, C12) |
| "Changed under a barrier" missed a truncation accepted before the barrier and in effect during it | The rule is by when the change takes effect; a barrier takes every entry at one moment (C6) |
| A hold for a table block read from one copy did not survive a barrier that rewrote the block for another log | A hold is marked in the log's entry before it is reported, and only its user clears it (C7, C8, W12) |
| A held log could repair into, or free, a chunk another log owns | Its chain is cut before the first chunk not its own (C7) |
| One write landing in the wrong place could take both copies of the header or of a table block | The copies lie on either side of the chunks (C4) |
| A repaired entry, at or below `F` or taken by the walk above it, was trusted as durable after a failed sync | The mark holds the prefix found; opening writes again what it takes above it, and a repair's walk writes again what it takes above `F` (C7) |
| `Policy::Alone` could cut ops reported flushed, on one read that flipped; confirming waited for some later barrier | A barrier that raises `flushed` makes the confirming one due at once; a failing place is read twice; W2, W3 and C13 say what `Alone` does |
| A trim that empties a log; `flushed` after opening; an unreadable slot; a malformed entry; one identity twice; equal barrier numbers; the mode a pool was written in; spans; the first parent; reads not landed or beyond a prefix; `reset` and `truncate` on a held log; which op `Corrupt` names | C4, C5, C7, C8, C9, C10, C13 |
| What the set needs of `longshore_file` that `docs/file.md` does not promise; a second opener | C1; *What is not detected* |
| A corrupt entry of an open log could be repaired only by reopening the set | `repair` on an open log, in place (C7) |
| `Flushed` for each rise against one event a kind; `Dropped` against "poisoned"; a repair taking a chunk; what a stale table block brings back | C6; the spec; the chunk table; *What is not detected* |

The reviewer then checked these corrections (task 0.5): no fault without
a fault of the disk remained, and four narrow ones did, met as follows.

| Finding of the re-check (0.5) | Met by |
|---|---|
| A repair of an open log was trusted as durable after a failed sync | The mark `repairing`, written before the repair and cleared a barrier after it was covered (C7) |
| Who owns a chunk named twice went by whether a mark was there, not why | A claim is in doubt for the table block or a chunk named twice, not for missing ops (C7) |
| Opening left the logs it opened unconfirmed | Opening's barrier writes their entries (C7) |
| A marked log found whole had no way out | Opening clears a mark for missing or unjudged ops on a log whole to `t` (C7, W12) |
| No byte layouts; the mark's encoding; starting values; chunks after a cut; `remove` under a barrier; a repair's own checksums; W6 | *Layouts*; C4, C6, C7 |

Task 1.5 reviewed the plan, the format and the set's surface as built.
It found ten defects, places where contract, documentation and code
disagreed, and changes to the code that no test noticed; the tests for
those are in `wal_units` (`refuse`, `formats`, `golden`, `area`, `room`,
`order`, `surface`, `usage`, `numbers`).

| Finding of the review of group 1 (1.5) | Met by |
|---|---|
| `reset` took a parent wider than the format's checksum; the entry after it was flushed, and a clean reopening held the log with that op missing | A format says how wide its checksum is; a wider parent is refused with `Range` (C3, C10) |
| An `open` that was accepted reported nothing when the set was closed before its `Ready` was taken | A close waits until every event that waits has been taken (C12, W7) |
| The plan took blocks of 512 bytes and returned `Limits` no backend is built from | A block is at least 4,096 bytes (C2); what a block torn within itself costs stands (C8) |
| The plan returned `Limits` with more buffers than a `u32` names; it panicked on quotas whose sum overflows | Both refused with `Tokens` (C2) |
| `usage().barriers()` went on from the number found on the disk | Barriers completed since the pool was created or opened are counted |
| `Logs::new` kept its caller's buffers when it failed for want of them | Nothing is taken unless everything can be (C2) |
| A class whose largest entry is smaller than the format's header was built, and could take no entry | Refused by `Logs::new` with `Format` (C2) |
| A stale handle is taken again once its slot's generation comes round | A bound, not reached (*Bounds*) |
| A barrier number of `u64::MAX` read from a table block overflowed at opening | Such a block, and such a record, does not verify (C7, *Bounds*) |
| Where a barrier starts; the refusals not listed; reads of a poisoned set; how a lone log's corruption is reported; what the plan does about tokens | C1; C2; C11 and the set's state table; C13; C2 |

Task 0.1's own changes stand: appends are refused, not queued; the format
feeds a body in pieces and its checksums are `u128`; a log's identity is
always given; an entries quota a class; a lower bound on the window; an
entry write that fails poisons the set; `reset` only forward.

## The invariants the tests check
- **W1** The entries from a log's beginning to its end have ops without
  gaps, and each one's parent is its predecessor's `sum`.
- **W2** `flushed` rises only by a barrier and falls only by a truncation
  of its user, or by the one `Policy::Alone` makes at opening. It is never above an entry whose write, or a barrier's
  sync after it, has not completed with success; with no silent fault of
  the disk, never above an entry not durable by the simulated disk's
  account. An entry of the table never holds a `flushed` above what a
  completed barrier made durable.
- **W3** After any power loss or process exit, every op a log reported
  flushed and has not since truncated or reset away is in the reopened
  log's prefix, or the log is held with the op in its missing or its
  unjudged range, or held for its table block or for a chunk named
  twice, or its slot is reported unreadable; or the log was opened with
  `Policy::Alone`, the op was in its unjudged range, and its report
  names that range.
- **W4** A reopened log that is not held holds exactly the entries from
  its beginning to its end that were appended and not truncated, trimmed
  or reset away: none never appended, none beyond a completed
  truncation's or reset's cut that was not appended since, none before a
  completed trim's beginning. Every entry of a held log's prefix verifies
  and chains from its beginning.
- **W5** After a power loss a table block or a record read is one that
  was written whole, and never a mix of two; with no fault of the disk,
  it is the last whose barrier completed or a later one that landed.
- **W6** No append or repair writes into a chunk that another log's entry
  names, in memory or on disk, nor over an entry between its own log's
  beginning and its end in memory, nor over one that its entry of the
  table on disk names at or below `t`, except a repair: of a held log
  above its prefix, or of an open log's entry by the same entry.
- **W7** Every accepted operation reports exactly once; every refusal is
  typed and leaks no hold.
- **W8** A poisoned set reports nothing flushed after the failure.
- **W9** Nothing is allocated after build.
- **W10** With no fault of the disk and no block torn within itself, no
  log is reported with ops missing, with a table block or record read
  from one copy, with a chunk named twice, or as `Corrupt`, and no slot
  as unreadable; and a log is held as unjudged only if
  power was lost, or the process ended, or a sync failed, between the
  write of its newest table entry and the end of that barrier.
- **W11** With silent faults of the disk (a write lost, torn or
  misdirected and reported done; a flipped bit), any number of them,
  anywhere but in a table block or record replaced by a lost write, W3,
  W4 and W6 hold, the pool opens, and no entry is returned or reported
  that fails its checksums or its chain. What two copies do not outlast
  is damage to both between two openings, and each case is reported and
  none is silent: with no copy of the header left the pool is refused
  as no pool (`NotAPool`: nothing writes the header but an opening,
  which writes a damaged copy again from the other); with no copy of a
  table block its slots are reported unreadable; with no copy of a
  record the log's report says so, at every opening until its user sets
  a record again.
- **W12** A hold ends only by its user: across any barriers, restarts,
  power losses and failed syncs a log once reported held is reported
  held again, for the reasons it was and any found since, until it is
  truncated, reset or removed, or, held only for missing or unjudged
  ops, is whole to its target.

## Corrections to the note
- *On disk*: a pool of chunks in one file per set, not segment files per
  log, so one sync covers every log of a core.
- *Reading and restarting*: "an entry that fails its checksum with a valid
  successor is corrupt" does not hold: writes not yet synced can land out
  of order before a power loss. What tells a lost durable entry from a cut
  write is the table, for all but the last barrier of a log. In every case
  the log reports and its user decides.
- *Shortening*: a truncation is a change of the log's entry in the table
  (C10). Nothing is zeroed; a restart reads nothing beyond where the
  table says the log ends.

## Risks / Trade-offs
- One failed sync poisons every log of the set, where a file per log
  would poison one. A failed sync means the device lost writes; the set
  reopens, and each log's opening says what survived.
- An entry fills whole blocks, and a log holds at least one partly used
  chunk. Users batch small records into an entry, as UltraGraphDB's rounds
  do; chunk size is a setting the bench informs.
- Writing the pool through at creation costs one pass over it, once.
- A barrier writes every table block that holds a changed log: with many
  logs active, several blocks where one small table would do. They are
  written side by side before the one sync; the bench measures a barrier
  against the number of logs it covers (task 5.1).
- A log's chunk quota is bounded by what one block holds: 491 chunks
  with blocks of 4,096, the least there are.
- The pool's block is at least 4,096 bytes, because no backend takes
  less. On a drive that writes sectors of 512 bytes one at a time a
  block can therefore be torn within itself, which costs what C8 says:
  logs held that nothing happened to, and no entry.
- The last barrier of a log before a crash leaves its entries unjudged if
  they are damaged, until a later barrier of the set confirms them. A
  lone log's policy then takes the log to end before them. Durable writes
  have no such range.
- A table block lost with its newest version (a media fault) holds every
  log in it, and its user decides from a prefix that may be short. Both
  copies lost take those logs with them, reported.
- A chunk a log drops is not reusable until the next barrier completes.
- A place of the pool that can no longer be written poisons the set at
  every write there, and at opening's writing again: the drive is
  replaced, and the logs made again from peers.
- A set that falls idle runs one barrier more than its entries needed,
  to confirm them (C6).
- Opening reads every body from each log's beginning, several logs at
  once. A log whose beginning trails far behind opens slowly; trimming
  keeps it short, and the bench measures it.
- The index holds a place, a length and a checksum an entry of a log's
  entries quota, planned at build.
- An entry intact beyond a lost one is recovered only by repairing the
  lost one, after which the walk goes on. A log without peers cannot, and
  loses what follows a lost entry when it truncates there: recovery to the
  last point the log is whole (*Questions settled*, 3).
- Opening writes again every entry between `F` and `t`: at most a window
  a log.
- A CRC is not a cryptographic hash (*What is not detected*).
- An operation that changes a log's entry, and a `set_record`, wait for
  the next barrier, so each takes as long as a flush.

## Migration Plan
New crate; nothing to migrate. UltraGraphDB adopts it through
`longshore_vsr`, in its own repository.

## Questions settled
The questions this design left open, each answered from longshore's first
principles and from how write-ahead logs are built, and folded into the
contract above. None is open.

1. **Are bodies checked when opening, or only when read? When opening.**
   Opening reports a prefix as held and flushed, and a log may not report
   what it has not checked. A body found bad only when read later would be
   found after the log had moved on, when the place to repair it is no
   longer the walk's end. It also saves little: a log's user replays every
   entry after a restart, so the bodies are read once either way, and
   CRC-64/NVME checks them faster than a drive delivers them. What bounds
   the cost is the log's length, which its user bounds by trimming (C7;
   the bench, task 5.1).
2. **Are logs walked one after another, or side by side? Side by side, as
   many at once as reads are planned.** A core hosts many logs; one read
   in flight wastes a drive that takes many, as one write in flight would.
   The walks are independent, so no rule of C7 changes. Memory stays
   planned (first principle 2): a scan buffer a walk (C2, C7).
3. **Does the walk pass an entry whose header holds and whose body does
   not? No.** A log is a chain without gaps (W1), and an entry after a
   lost one is of no use to a replay until the lost one is back. A log
   with peers gets it back by `repair`, and the walk then goes on over
   everything intact beyond it. A log without peers stops at the first
   loss and says so: recovery to the last point the log is whole, the
   default of mature write-ahead logs, which keep skipping past corruption
   as a salvage mode for disasters. Salvage is a tool's work, outside the
   set (C7).
4. **Can a log be removed from its slot? Yes: `remove`, one change of
   its table entry.** Every set of longshore frees its slots; a slot that
   can never be freed makes a pool that only fills. The table makes it
   safe at no new cost: the entry says the slot holds no log, and a log
   added to it later is named by an entry of its own, with its own
   `born`, so nothing of the removed log is read as the new one's (C8,
   C10).
5. **Is the record's user area larger than a block leaves? No.** It is for
   the few words of its user's state that must be durable apart from the
   entries. One block is what a write replaces whole, with the other copy
   standing if it is damaged, and it keeps the memory planned for records
   at a block a log (C8).
6. **Does a set span several pool files, one a drive? No: one set is one
   file on one drive, and a core that writes to two drives builds two
   sets.** Sets share a backend and a thread, each with its own range of
   tokens (first principle 1). A sync covers one file, so a set over two
   drives would need two syncs a barrier, and one drive's failed sync
   would poison the logs on the other. One log per drive and one failure
   per drive is how stores with a log per shard lay them out (the spec's
   scenario of two sets on one backend).

## Evaluation against the Miniature Guide to Critical Thinking

| Standard or element | Finding on the first draft | How it was met |
|---|---|---|
| Logic, accuracy | It claimed every flushed entry is found or reported corrupt; the last flushed entry, corrupted with nothing after it, looked like a torn end and vanished unreported | The table (C8) shows what a completed barrier made durable; the last barrier's entries, if damaged, are reported as an unjudged tail (C7); W3 states exactly that |
| Significance, depth | A file per log meant a device flush per log per batch | A pool of chunks in one file per set: one sync for every log (C4, C6) |
| Accuracy | Durable writes promised durability on macOS, where `O_DSYNC` does not flush the drive's cache | Refused on macOS at plan time (C6) |
| Completeness | A truncation could zero headers before writes in flight landed, so they returned | Truncation waits for them first (C10) |
| Precision | The window counted written bytes, the judgement of the tail measures distance; dead space told them apart | Distances along a log count dead space (C4, C6) |
| Breadth, fairness | No alternatives were weighed | *Alternatives considered* |
| Implications | Every lone user had to write the same policy for holes | `Policy::Alone` (C13) |
| Clarity | Which record copy a write goes to was ambiguous when one is unreadable | Stated (C8) |
| Precision | Every log had one size | Classes of logs with their own sizes and quotas (C2) |
| Assumptions | A lone user of the crate was assumed, not shown | The crate is justified by layering and testing it alone; VSR is named as its first user (proposal, *Why*) |
