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
| Fixed slots by op number, with a ring of redundant headers (TigerBeetle) | Per log | Yes | An entry's place follows from its op, so no index or search, and the classification of a lost entry is exact. But every slot is the largest entry's size, so variable entries waste space, and it is still a file per log. Its idea of knowing, durably, what was promised is taken up here as the flush table |
| **A pool of chunks in one file per set** (chosen) | Yes | Yes: a log frees its own chunks | Chunk granularity: a log holds at least one partly used chunk |

## Decisions
- **Where it sits.** A set of state machines over `Io`, built on
  `longshore_file`'s `Files`, which it owns and drives with its own range
  of tokens. Same driving API as `Files` and `Net`. One set a core is the
  intended use; a set holds many logs.
- **Entries are the user's bytes.** A `Format` declares the header; the
  log never re-serializes, so an entry is the same bytes on the wire, in
  memory and on disk.
- **A pool of self-describing chunks.** One file per set. Each chunk's
  first block names its owner and its place in the owner's chain, so the
  pool needs no allocation table, and a restart rebuilds ownership by
  reading one block a chunk. Chunks are written through when the pool is
  created, so every later write lands in an extent that already holds
  data: no extent conversion, no metadata to sync.
- **The window.** Bytes of a log written but not yet covered by a durable
  sync, counting the dead space a chunk's end leaves, are bounded by the
  log's window, fixed when the log is created and kept in its record.
- **The flush table.** Each batch writes one table, in two copies taken in
  turn, holding every log's `flushed` as of the last completed sync. It
  rides in the batch and is made durable by the batch's sync, so it costs
  one block write and no sync. A restart then knows, durably, how far each
  log had promised, short of the last batch.
- **The log reports; its user decides.** Opening reports what it found and
  what it cannot judge. A replicated user repairs from peers; a lone user
  opens with the default policy (C13).
- **Durability by measurement.** Group syncs and durable writes are both
  offered; the default is the one the bench shows faster on the drives
  measured (first principle 7). Durable writes are refused on macOS.

## The contract

### C1 Layer
`longshore_wal` does no I/O of its own: it submits through `Files`, which
submits through `Io`. It never blocks, sleeps, spawns or reads a clock. It
submits from the call that asks for something, from `on_completion`, and
from `poll`.

### C2 Plan
`WalSizes::new(chunk_bytes, chunks)` with `with_class(LogClass)` for each
class of log: how many logs, `entry_max`, `window_bytes` and a quota of
chunks; and setters for reads in flight, block size (default 4,096) and
token base. `WalConfig::plan(limits, sizes) -> Result<(Limits, WalConfig),
ConfigError>` plans a `FileConfig` of one file and the directory
operations of creating and opening it; operation slots for the writes the
windows hold, one sync, the flush table, record writes and reads; and the
set's tables: the chunk table, each log's entry index (C9) and the scan's
buffers. A class's quotas must fit in the pool, and `chunk_bytes` must
hold a chunk header and its `entry_max`. Everything is refused at plan
time if it does not fit; nothing is sized later.

### C3 The format
```rust
pub trait Format {
    type Sum: Copy + Eq + Hash + Debug;
    const HEADER: usize;                       // header bytes, at most one block
    fn size(h: &[u8]) -> u32;                  // header and body
    fn op(h: &[u8]) -> u64;
    fn parent(h: &[u8]) -> Self::Sum;
    fn log(h: &[u8]) -> u64;                   // the log's identity
    fn sum(h: &[u8]) -> Self::Sum;             // the stored checksum
    fn header_holds(h: &[u8]) -> bool;         // the header's checksum holds
    fn body_holds(entry: Spans<'_>) -> bool;   // the body against the header
    fn seal(entry: SpansMut<'_>, op: u64, parent: Self::Sum, log: u64);
}
```
The header's checksum covers the body's checksum, so `sum` is the
entry's identity and the parent of its successor. `Spans` lets an entry
lie in one run of memory or in pages of a receive area. A log's identity
is given when it is created, or drawn at random if none is given; logs
that hold copies of one sequence of entries, such as a replica group's,
are given the same identity, so an entry sealed by one is appended to the
others as it is.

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
The pool file holds, in order: the pool's header in two copies (its
identity, block size, chunk size and count, the classes); the flush table
in two copies (C8); two record blocks for every log slot (C8); and the
chunks. At creation the file is reserved and written through with zeros,
then synced, as is its directory.

A chunk's first block is its header: the pool's identity, the owning log's
slot and identity, the chunk's sequence number in that log's chain (rising
from 1) and the first op it holds, under a CRC-64/NVME. A chunk is the
log's when its header names the log and its entries reach the log's
beginning or later; otherwise it is free.

An entry starts at a block, fills `⌈size / block⌉` blocks (the padding is
whatever the caller's buffer holds), is at most its class's `entry_max`,
and never crosses its chunk's end. An entry that would cross it goes to a
new chunk; the space left is dead, and counts in the window. A new chunk's
header is written with the first entry in it. An append never writes into
a chunk another log owns, nor over an entry at or after its own log's
beginning. A log at its quota, or a pool with no free chunk, refuses with
`Full`.

### C5 Appending and the chain
`append(log, entry)` seals the entry in place with the next op, the last
entry's `sum` as its parent and the log's identity, and queues its write.
`append_sealed(log, entry)` takes an entry already sealed and accepts it
only if its op is the next, its parent the last `sum`, its log identity
the log's and both checksums hold; otherwise `Refused::Chain`. The entry's
memory is held through `Extents` until its write completes. Ops start at
1 and have no gaps.

### C6 Flushing
- **Group syncs.** When writes of any log have completed that no sync
  covers and no sync is in flight, the set writes the flush table (C8)
  and, once that write completes, submits one data sync of the pool. When
  it completes, every write that completed before it was submitted is
  durable, whatever log it belongs to.
- **Durable writes.** The pool is opened with `O_DSYNC`; a write is
  durable when it completes, and no sync is submitted. On macOS,
  `O_DSYNC` does not flush the drive's cache, so this mode is refused
  there at plan time.
- A log's `flushed` is the highest op `p` such that every entry from its
  beginning to `p` is durable. It only rises, and `Flushed { log, op }`
  reports each rise. Writes complete out of order, so `flushed` waits for
  the lowest entry still unwritten.
- A log's bytes written or in flight above its `flushed`, measured along
  its chain of chunks with chunk headers and dead space included, never
  exceed its window; an append that would exceed it waits. Distances in C7
  are measured the same way.

### C7 Opening, and what a restart finds
`open(path, policy)` reads the pool's header, the flush table and the
records (C8), finishes any truncation in progress (C10), and reads every
chunk's header. Then, for each log, it scans the log's chunks in chain
order from its beginning: at each place, an entry whose header holds,
whose op is the next, whose parent is the last `sum`, whose identity is
the log's and whose body holds, is taken, and the next place is after it,
or the next chunk's first entry if none follows in this chunk. The first
place where none is found ends the **prefix**, at op `P`.

The flush table gives `T`, the log's `flushed` at the last completed sync
whose table landed. After the prefix the scan looks on, at every block of
the log's later chunks, for entries whose header and body hold, whose
identity is the log's and whose op is greater than `P`, and reports them;
it never discards them. Then:

- a **hole** is an op after `P` with no entry found, below the highest
  op found;
- a hole at or below `T` is **corrupt**: it was durable;
- a hole above `T` is **corrupt** if an entry found after it lies further
  than two windows beyond `T`'s end, since that entry was durable before
  the hole could have been cut; otherwise it is **possibly torn**;
- if `P < T`, the ops from `P + 1` to `T` are corrupt holes even with
  nothing found after them;
- the **unjudged range** is the ops after `T` whose places could lie
  within one window beyond `T`'s end, found or not: they may have been
  reported flushed by the last sync before the crash, and if the disk
  lost one there, it looks the same as a write the power loss cut.

Why these bounds: let the last sync to complete before the crash make the
log durable up to `F`. Its batch's table was durable before it (C8), so
`T` is at least the `flushed` of the sync before it, and `F` lies at most
one batch, one window, beyond `T`'s end. Everything reported flushed is at
or below `F`, which gives the unjudged range. Writes not yet covered by a
sync lie at most one window beyond `F` (C6), so at most two beyond `T`;
an entry further out was durable, which gives the corrupt class.

`Opened { log, prefix, flushed_at_least: T, holes, beyond, unjudged }`
reports all of it. A log with holes accepts no append until they are
resolved: `truncate(log, after)` voids everything after an op (C10), and
`repair(log, entry)` writes a copy of the first missing entry (sealed,
the same bytes a peer holds) at its place, if its op, parent and size fit
between its neighbours; the prefix then extends over every entry found
after it that chains.

### C8 Records and the flush table
- **A log's record**: two blocks, one copy in each, holding a sequence
  number, the log's identity, its class, the format's name, the window,
  the beginning (op, chunk, place, parent `sum`), a truncation in progress
  (C10), the user's area (the rest of the block) and a CRC-64/NVME of the
  copy. A write goes to the copy that does not hold the current record (an
  unreadable copy counts as not holding it), numbered one higher, and
  completes only once durable. Reading takes the readable copy with the
  higher number. `set_record(log, area)` writes the user's area; trims and
  truncations write the log's fields.
- **The flush table**: two copies, taken in turn, each a sequence number,
  every log slot's identity and `flushed` as of the last completed sync,
  and a CRC-64/NVME. One is written with every batch, and the batch's sync
  is submitted only once that write has completed, so the sync makes it
  durable. With durable writes, one is written after each rise of any
  log's `flushed`, and is durable when it completes. It never names an op
  beyond what a completed sync made durable, so its own order of landing
  cannot make it claim too much.

### C9 Reading and the index
Each log keeps, in memory planned at build, its chunk chain and the place
of every entry from its beginning to its end. `read(log, op, into)` reads
one entry into the caller's memory and verifies it; an entry that fails
its checksum is `WalError::Corrupt { op }`, never returned.

### C10 Truncating and trimming
- `truncate(log, after)`: (1) new appends wait, and writes already
  submitted for ops after `after` are waited for; (2) a durable record
  with a truncation in progress, naming `after` and the log's last chunk;
  (3) a block of zeros written over the header of every entry after
  `after` that the index holds or the last opening found, and a sync;
  (4) a durable record without it, and chunks left empty go back to the
  pool. A restart that finds a truncation in progress zeroes every entry
  header after `after` in the chunks named, then finishes it, before the
  scan. So a voided entry never returns, and an entry appended after the
  truncation is never confused with one before it.
- `trim(log, through)`: a durable record whose beginning is after
  `through`; then every chunk wholly before the beginning goes back to the
  pool.
- `reset(log, after, parent)`: for a log that continues after an op it
  never held, as a replica does after installing a checkpoint: writes in
  flight are waited for, every entry is voided as a truncation voids them,
  and a durable record names the beginning `after + 1` with `parent` as
  the parent of its first entry. The log is then empty, and its next
  append has op `after + 1`.

### C11 Failures
- A failed sync, or a failed durable write, poisons every log of the set:
  what was written since the last good sync is of unknown state, nothing
  more is reported flushed, every waiting operation reports
  `WalError::Poisoned`, and the set is reopened to continue. A failed read
  poisons nothing.
- `WalError` is one flat type, the same on every backend, wrapping
  `FileError` where a file operation failed.

### C12 Events and bounds
Every accepted operation reports exactly once. Refusals come at once and
are typed: `Full` (quota or pool), `Window`, `Chain`, `TooLarge`,
`Unaligned`, `Stale`, `Busy` (no operation slot), `Holes` (append before
holes are resolved), `Poisoned`.

### C13 Policies on opening
- `Policy::Report`: open as C7 says and let the user resolve holes. For a
  replicated user.
- `Policy::Alone`: for a log without peers. Possibly torn holes and the
  unjudged range are truncated at the first hole; a corrupt hole fails the
  opening with `WalError::Corrupt`, naming the op, since there is no other
  copy to repair it from.

## The invariants the tests check
- **W1** The entries from a log's beginning to its end have ops without
  gaps, and each one's parent is its predecessor's `sum`.
- **W2** `flushed` only rises, and never above an entry not yet durable by
  the simulated disk's account. The flush table never names more than a
  completed sync made durable.
- **W3** After any power loss or process exit, every op a log reported
  flushed is found on reopening, or reported as a corrupt hole, or lies in
  the reported unjudged range. Nothing reported flushed is missing from
  all three.
- **W4** A reopened log holds no entry never appended, none voided by a
  completed truncation, and none before a completed trim's beginning.
- **W5** After a power loss a record, or the flush table, read is the last
  one written to completion, or, if a write was cut, the one before it;
  never a mix.
- **W6** No append writes into another log's chunk, or over an entry at or
  after its own log's beginning.
- **W7** Every accepted operation reports exactly once; every refusal is
  typed and leaks no hold.
- **W8** A poisoned set reports nothing flushed after the failure.
- **W9** Nothing is allocated after build.

## Corrections to the note
- *On disk*: a pool of chunks in one file per set, not segment files per
  log, so one sync covers every log of a core.
- *Reading and restarting*: "an entry that fails its checksum with a valid
  successor is corrupt" holds only beyond the window. Writes within it can
  land out of order before a power loss, so a hole there is possibly torn,
  unless the flush table shows it was flushed. In every case the log
  reports and its user decides.
- *Shortening*: truncation voids the suffix durably and waits for writes
  in flight (C10); without it, a restart could find the old suffix still
  chained to the prefix.

## Risks / Trade-offs
- One failed sync poisons every log of the set, where a file per log
  would poison one. A failed sync means the device lost writes; the set
  reopens, and each log's opening says what survived.
- An entry fills whole blocks, and a log holds at least one partly used
  chunk. Users batch small records into an entry, as UltraGraphDB's rounds
  do; chunk size is a setting the bench informs.
- Writing the pool through at creation costs one pass over it, once.
- A truncation writes a block per voided entry. Truncations are rare: a
  view change, a divergent suffix.
- Opening reads every chunk's header, then every body from each log's
  beginning. A log whose beginning trails far behind opens slowly;
  trimming keeps it short.
- The index holds a place per entry: four bytes a block of the pool at
  worst, planned at build.
- A CRC is not a cryptographic hash. The search after a hole only takes
  entries with the log's random identity, which a body's author does not
  know, so a forged header inside a body is not taken for an entry.

## Migration Plan
New crate; nothing to migrate. UltraGraphDB adopts it through
`longshore_vsr`, in its own repository.

## Open Questions
- Is reading every body at opening too slow for large logs, so that
  headers are checked first and bodies when read?
- Should the record's user area be larger than what a block leaves?
- Should a set span several pool files, one a drive, for a core that
  writes to more than one drive?

## Evaluation against the Miniature Guide to Critical Thinking

| Standard or element | Finding on the first draft | How it was met |
|---|---|---|
| Logic, accuracy | It claimed every flushed entry is found or reported corrupt; the last flushed entry, corrupted with nothing after it, looked like a torn end and vanished unreported | The flush table (C8) makes flushed entries before the last batch provably durable; the last batch is reported as the unjudged range (C7); W3 states exactly that |
| Significance, depth | A file per log meant a device flush per log per batch | A pool of chunks in one file per set: one sync for every log (C4, C6) |
| Accuracy | Durable writes promised durability on macOS, where `O_DSYNC` does not flush the drive's cache | Refused on macOS at plan time (C6) |
| Completeness | A truncation could zero headers before writes in flight landed, so they returned | Truncation waits for them first (C10) |
| Precision | The window counted written bytes, the classification measured distance; dead space told them apart | Dead space counts in the window (C4, C6) |
| Breadth, fairness | No alternatives were weighed | *Alternatives considered* |
| Implications | Every lone user had to write the same policy for holes | `Policy::Alone` (C13) |
| Clarity | Which record copy a write goes to was ambiguous when one is unreadable | Stated (C8) |
| Precision | Every log had one size | Classes of logs with their own sizes and quotas (C2) |
| Assumptions | A lone user of the crate was assumed, not shown | The crate is justified by layering and testing it alone; VSR is named as its first user (proposal, *Why*) |
