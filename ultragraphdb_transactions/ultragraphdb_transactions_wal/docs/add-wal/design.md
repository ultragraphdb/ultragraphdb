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
  first block names its owner, its epoch and its place in the owner's
  chain, so the pool needs no allocation table, and a restart rebuilds
  ownership by reading one block a chunk. Chunks are written through when
  the pool is created, so every later write lands in an extent that
  already holds data: no extent conversion, no metadata to sync.
- **Cuts by epoch, not by zeroing.** Truncating, resetting and ending an
  opening raise the log's epoch in its record and move the log to a new
  chunk. What lay beyond the cut is dead because of the epoch it was
  written in, so nothing has to be overwritten to void it, and nothing
  voided can be read as live again.
- **The window.** The distance along a log from the end of what is
  flushed to the end of what is appended, counting chunk headers and the
  dead space a chunk's end leaves, is bounded by the log's window, a size
  of its class.
- **The flush table.** Each barrier writes one table, in two copies taken
  in turn, holding every log's `flushed` and the target the barrier takes
  it to, and makes it durable with the entries it covers, so it costs one
  block write and no sync of its own. A restart then knows, durably, what
  each log had reported flushed, and the most the last barrier can have
  reported.
- **One sync.** The barrier is the only sync of the pool: entries,
  records and the table all become durable by it, so no two syncs are in
  flight and a burst of record writes shares one.
- **The log reports; its user decides.** Opening reports what it found and
  what it cannot judge. A replicated user repairs from peers; a lone user
  opens with the default policy (C13).
- **Durability by measurement.** Group syncs and durable writes are both
  offered; the default is the one the bench shows faster on the drives
  measured (first principle 7). Durable writes are refused on macOS.

## The contract

Completed in task 0.1 against `longshore_file` as it is built
(`docs/file.md`), and corrected there where the proposal's first form
could not be built or did not hold; *What task 0.1 changed* lists each.

### C1 Layer
`longshore_wal` does no I/O of its own: `Logs` owns a `Files` set of one
file (the pool) and one more slot (its directory, at creation), and
submits only through it. It never blocks, sleeps, spawns, reads a clock or
draws a random number. It works from three places: the call that asks for
something, `on_completion`, and `poll`; each ends by doing whatever its
state now allows (the next write of a creation, a barrier, a step of a
truncation), so no work waits for a call that does not come.

### C2 Plan
```rust
WalSizes::new(chunk_bytes, chunks)
    .with_class(LogClass::new(logs, entry_max, window_bytes)
        .with_chunks(quota).with_entries(quota))   // up to four classes
    .with_reads(n).with_durable_writes(bool).with_token_base(t)
WalConfig::plan(limits, sizes) -> Result<(Limits, WalConfig), ConfigError>
Logs::<F>::new(config, &limits, &mut extents) -> Logs<F>
```
A class is `logs` log slots with the same sizes: the largest entry, the
window, a quota of chunks and a quota of entries (the entries a log may
hold between its beginning and its end, which sizes its index). The plan:

| Planned | From |
|---|---|
| `FileConfig` | Two files (the pool; its directory while creating), `ops_per_file` for the entry writes in flight (`with_writes`), the barrier's two steps, a record write a log, the reads, one path slot |
| Block-aligned buffers | The set's own, added to `Limits` and taken from the caller's `Extents` in `Logs::new`: one of zeros, the staging blocks (the flush table, a record a log, two chunk headers a log), and one to scan with for each read planned (`with_reads`) |
| Tables | The chunk table (`chunks`), each log's chunk chain (its quota) and index (its entries quota: a place, a length and a checksum each), each log's record area, one tag a `Files` record |

Refused at plan time, each with its own `ConfigError`:

| Check | Why |
|---|---|
| `chunk_bytes` and `window_bytes` whole blocks; block size the pool's | Direct I/O |
| `entry_max` at most the block-aligned buffer size, and `chunk_bytes ≥ block + entry_max` rounded to blocks | An entry is scanned in one buffer; a chunk holds its header and one largest entry |
| `window_bytes ≥ 2 × entry_max` rounded `+ block` | The dead space a chunk's end leaves, a chunk header and one entry must fit, or a log could stall (C6) |
| The quotas of every log together at most `chunks`; each quota at least 2 | Every log can own its quota; a log needs a chunk to append in and one more to move to, or to cut to |
| No class, more than four, a class of no logs or no entries | – |
| Durable writes on macOS | `O_DSYNC` does not flush the drive's cache there |
| Counts and tokens that overflow | – |

Nothing is sized after the plan, and `Logs::new` makes every table once.

### C3 The format
```rust
pub trait Format {
    const TAG: u64;                 // names the format; kept in the pool's header
    const HEADER: usize;            // header bytes, at most one block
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
The header's checksum covers the body's checksum, so `sum` is the entry's
identity and the parent of its successor. A checksum is at most 128 bits.
A body is fed in pieces because an entry may lie in several spans and the
backend lends one buffer at a time. The header lies whole in an entry's
first span.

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
| 0, 1 | The pool's header, two copies: magic, version, the format's tag, block and chunk sizes, the chunk count, every class; CRC-64/NVME. Written once |
| 2 … | The flush table, two copies (C8) |
| then | Two record blocks for every log slot (C8) |
| then | The chunks, each `chunk_bytes` |

`create(path)`: the file is opened new (exclusive), reserved, written
through with zeros from the set's zero buffer, and synced; only then are
the header copies and the first flush table written, and the file synced
again; then its directory is opened, synced and closed. So a valid header
is never durable before the zeros under it are. A crash before the end
leaves a file without a valid header, which `open` refuses as not a pool,
and which its user removes before creating again.

**Epochs.** Each log has an epoch, a number in its record that every
**cut** raises: a truncation, a reset, and the end of every opening
(C7). A chunk's header names the epoch it was opened in, and a chunk holds
entries of that epoch only: after a cut, the log's next entry opens a new
chunk, and what the cut chunk had left is dead. So no entry written before
a cut can lie where an entry after it is looked for, and a cut costs one
record write and no zeroing.

**A chunk's header**, its first block: magic, the owning log's slot and
identity, the epoch, the chunk's sequence number in the log's chain
(rising by one), the first op it holds, and how many blocks of the chunk
before it were used when this one was opened (`prev_end`), under a
CRC-64/NVME. It is written in one gathered write with the chunk's first
entry, and **a chunk takes its second entry only once a barrier has made
its header durable**, so a chunk that holds more than one entry is always
found again by its header.

**A log's chain** is read from its record and the headers alone. The record
names the sequence number its beginning lies in (C8) and the cut: the
sequence number and offset where the present epoch began. The chain is,
from the beginning's sequence number on, for each next number the chunk
that names the log with that number: at or before the cut's, the one of
the highest epoch; after the cut's, the one of the present epoch, and no
other. It ends at the first number with no such chunk. Every other chunk
naming the log is free, except, while a log is held (C7), chunks of its
chain's epochs beyond a gap, which a repair may reach. A chunk's entries
end where the next chunk's `prev_end` says, the cut chunk's where the cut
says, and the last chunk's at its end.

So a trim frees chunks by moving the beginning, a cut frees them by
raising the epoch, and neither writes anything but the record.

An entry starts at a block, fills `⌈size / B⌉` blocks (the padding is
whatever the caller's buffer holds), is at most its class's `entry_max`,
and never crosses its chunk's end: if it does not fit in what is left, it
goes to a new chunk, and the space left is dead. A place in a log is its
chunk's sequence number times `chunk_bytes` plus the offset in the chunk,
so distances along a log count chunk headers and dead space. An append
never writes into a chunk another log owns, nor over an entry at or after
its own log's beginning. A log at a quota, or a pool with no free chunk,
refuses with `Full`.

### C5 Appending and the chain
`append(log, entry)` seals the entry in place with the next op, the last
entry's `sum` as its parent and the log's identity, and submits its write.
`append_sealed(log, entry)` takes an entry already sealed and accepts it
only if its op is the next, its parent the last `sum`, its identity the
log's and both checksums hold; otherwise `Chain`. Both return the op at
once, or a refusal with nothing submitted and nothing held. Ops start at
1, or after a `reset`'s op, and have no gaps. An append is never queued
inside the set: what cannot go now is refused, and its user tries again
after an event, as with `Files`.

An entry lies in one or more spans. A span of an extent is held by `Files`
until the entry's write completes; a span of a page of the receive area is
held by the caller until `Landed { log, op }` reports the log's writes
complete through that op.

### C6 Flushing
- **The barrier is the set's only sync.** When writes have completed that
  no barrier covers (entries, records), and none is in flight, the set
  takes, for every log, the highest op at or below which every entry's
  write has completed (its target), and submits one barrier: the flush
  table (C8), holding every log's present `flushed` and its target, and,
  with group syncs, a data sync of the pool after it, as one ordered
  sequence. With durable writes (`O_DSYNC`) the barrier is the table's
  write alone. When it completes, each log's `flushed` becomes its
  target, every record whose write completed before the barrier was
  submitted is durable, and so is every chunk header.
- So one barrier makes every log of the set durable, no two syncs of the
  pool are ever in flight, and everything ever reported flushed is at or
  below the targets of a durable flush table.
- `flushed` rises only by a barrier, and `Flushed { log, op }` reports
  each rise. It is lowered only by its user: a truncation or a reset
  below it (C10). Writes complete out of order, so a target waits for the
  lowest write still in flight.
- **The window.** The distance (C4) from the end of a log's `flushed`
  entry to the end of its last appended entry never exceeds its window: an
  append that would exceed it is refused with `Window`. The plan's lower
  bound on the window (C2) makes the first append after a flush always
  fit.
- An entry write that fails leaves a gap no target can pass: the set is
  poisoned (C11).

### C7 Opening, and what a restart finds
`open(path, policy)` reads the header, both copies of the flush table and
every record (C8), then every chunk's header, and builds each log's chain
(C4). Chunk headers are read, and logs then walked, as many at once as
reads are planned, each walk in a scan buffer of its own: the walks are
independent, and a drive takes many reads in flight. Each log is walked
from its beginning: at each place, an entry
whose header holds, whose op is the next, whose parent is the last `sum`,
whose identity is the log's, whose size is one its class takes and fits
before its chunk's end of entries, and whose body holds, is taken, and the
next place is after it; at a chunk's end of entries the next chunk of the
chain goes on, if its first op is the next. The first place where no such
entry is found ends the **prefix**, at op `P`. Every body is verified:
a log does not report what it has not checked. Nothing after the prefix
is searched for, and the walk does not pass an entry whose body is bad to
take those behind it: a log is a chain without gaps.

The newest readable flush table gives, for the log, `F`, a `flushed` it
had reported, and `t ≥ F`, the target of the last barrier whose table is
on disk; both are replaced by the record's floor when the table is no
newer than it (C8), and are never below the op before the beginning. Then:

- **`P < F`: the ops from `P + 1` to `F` were durable and are missing: the
  disk lost them.** The log is opened **held**: it accepts `repair`,
  `truncate`, `reset`, `set_record` and reads, and refuses appends with
  `Missing`. While it is held its table entry stays as it was read, so
  the hold survives every barrier and every restart until it is resolved.
- **`F ≤ P < t`: the log is open, with its tail unjudged.** The ops from
  `P + 1` to `t` may have been reported flushed by the last barrier
  before the crash and lost by the disk, or never have been durable: the
  two cannot be told apart. The report names the range.
- **`P ≥ t`: the log is open and its tail is clean:** everything ever
  reported flushed is in the prefix (C6). A tail is clean only when both
  copies of the table were readable; with one unreadable, the newest may
  be the lost one, and the tail is unjudged without a range.

**What opening makes durable before it reports.** A restart cannot tell
whether what it reads is durable: after a process's exit, or after a
failed sync, bytes can be read that no later sync would save. So the walk
writes every entry it takes above `F` back in place, and opening ends, for
all logs together, with one barrier: every log that is not held gets a
record that cuts it at the walk's end (a new epoch), the flush table
names each such log's `P` as its `flushed` and its target, and the sync
covers them and the entries written back. Only then is each log reported,
`Opened { log, report }`, and then `Ready`. So `flushed` is `P` for an
open log, and nothing past the prefix in an older epoch can be taken for
the log's again (C4).

`repair(log, entry)`, on a held log, takes a sealed entry with op `P + 1`
and the right parent and identity, and writes it where the walk stopped,
the place the lost one had when it is the same bytes: in the chunk if it
fits before the chunk's end of entries, else as the first entry of the
next chunk of the chain, which is opened if it is not there. Once a
barrier has made it durable the walk goes on from it, so entries intact
beyond it rejoin the prefix. `Repaired` reports the new prefix; when it
reaches `F` the hold ends with a cut, as an opening does. A chunk whose
header was lost is not found again: its entries are repaired one by one
into a new chunk of the same number.

### C8 Records and the flush table
- **A log's record**: two blocks, one copy in each, holding a sequence
  number, the slot, the class, whether the slot holds a log or one was
  removed from it, the log's identity, its epoch, the beginning (its op, the parent of its first entry, and the sequence
  number and offset it lies at), the cut (the sequence number and offset
  where the present epoch began), the floor (below), the length and bytes
  of the user's area (the rest of the block: 3,976 bytes with blocks of
  4,096, 392 with blocks of 512; state that needs more is an entry or a
  file of its user's) and a CRC-64/NVME of the copy. A write goes to the copy that does not hold the current record (an
  unreadable copy counts as not holding it), numbered one higher, and its
  operation completes only once a barrier has covered it (C6). Reading
  takes the readable copy with the higher number. One operation that
  writes a log's record is in flight at a time; another is refused with
  `Busy`.
- **The floor**: when a log's `flushed` is set by anything but a barrier
  (adding it, a truncation, a reset, an opening), its record takes the
  new `flushed` and the number of the newest flush table that can still
  hold the old one. A table numbered no higher is not believed for that
  log: the floor's value stands for both `F` and `t`.
- **A stale record.** If the newer copy is lost, the older is read. A
  chunk naming the log with an epoch above the record's shows it: the log
  is reported with `WalError::Record` and held. A beginning that an older
  record names in a chunk since freed is found as missing ops (C7).
- **A slot with no readable record** holds no log; if chunks name it, the
  slot is reported with `Unreadable { slot }`. A slot whose record says
  its log was removed holds none either, and keeps the record's epoch:
  the log added to it next starts above it.
- **The flush table**: two copies, taken in turn, each a sequence number,
  and for every log slot its `flushed` and its target as the barrier that
  writes it took them (C6), and a CRC-64/NVME. It is written only by a
  barrier and names as flushed only what a completed barrier made durable,
  so the order in which it lands cannot make it claim too much.

### C9 Reading and the index
Each log keeps, in memory planned at build, its chain of chunks and the
place, length and checksum of every entry from its beginning to its end.
An append beyond the entries quota is refused with `Full`.
`read(log, op, into)` reads one entry into the caller's memory and verifies
it; an entry that fails is `WalError::Corrupt { op }`, never returned as
good; one that its log dropped while the read was in flight (a trim, a
truncation, a reset) is `WalError::Gone`.

### C10 Truncating, trimming and resetting
Each is one record, durable with the next barrier; one such operation, or
a `set_record`, is in flight for a log at a time (`Busy`).
- `truncate(log, after)`, for `after` from the op before the beginning to
  the last: appends are refused while it is in flight and the log's
  entry writes in flight are waited for; then the log ends at `after` in
  memory, with `flushed` lowered to it if it was above, and a record
  raises the epoch and names the cut at `after`'s end, with the floor.
  When it is durable, `Truncated` reports it, and the chunks after the cut
  are free. A crash before that leaves the log as it was.
- `trim(log, through)`, for `through` from the beginning to the log's
  `flushed`: a record whose beginning is `through + 1` and its place.
  When it is durable, `Trimmed` reports it, the entries through `through`
  leave the index, and every chunk before the beginning's is free.
- `reset(log, after, parent)`, for `after` at or above the last op: as a
  truncation, with a record that raises the epoch, cuts the log at its
  end and names the beginning `after + 1`, with `parent` as the parent of
  its first entry, in the next chunk. The log is then empty, `flushed` is
  `after`, and its next append has op `after + 1`.

- `remove(log)`: the log's entry writes in flight are waited for; a
  record marks the slot's log removed, keeping its epoch. When it is
  durable, `Removed` reports it, the log's chunks are free, its handle is
  stale, and the slot takes `add` again. A log added to it starts at the
  next epoch, with a cut before every chunk, so nothing the removed log
  wrote is taken for the new one's, whatever its identity.

A cut needs a free chunk for the log's next entry; a log whose quota is
used up by cuts refuses appends with `Full` until a trim.

### C11 Failures
- A failed barrier, a lost durable write, or an entry, record or
  write-back that fails for any reason poisons the set: `Files` has
  poisoned the pool, or a gap is left that no barrier can pass. Nothing
  more is reported flushed, every operation in flight reports `Dropped`,
  every later call is refused with `Poisoned`, and `Poisoned` is reported
  once. The set is closed and opened again to continue. Opening believes
  only what a flush table shows durable, and writes everything above it
  back (C7), so what a failed sync left readable but not durable is made
  durable or is not reported. A failed read poisons nothing.
- `WalError` is one flat type, the same on every backend, carrying the
  `FileError` where a file operation failed.

### C12 Events and bounds
Every accepted operation reports exactly once: `Ready`, `Failed`,
`Opened`, `Added`, `Removed`, `RecordSet`, `Truncated`, `Trimmed`,
`Reset`, `Repaired`, `Read`, `Closed`, or `Dropped` when the set is poisoned under
it. An append reports through its log: `Landed` when its write and every
one before it has completed, `Flushed` when it is durable; an append
truncated or reset away, or not yet flushed when the set is closed or
poisoned, is reported by that. `close` waits for the entry writes in
flight and a last barrier, so what was appended before a close is
flushed by it. Events are kept one a log and kind, and one a read, so
their memory is planned and not pulling them loses none; an operation of
a log is refused with `Busy` while the event of its last is not taken.
Refusals come at once, typed, with nothing submitted and no hold kept:
`Full`, `Window`, `Chain`, `TooLarge`, `Unaligned`, `Stale`, `Busy`,
`Missing`, `NotOpen`, `Poisoned`, `BadPath`, `Extent`, `Range`
(an op, a class or an identity the set does not take: `add` refuses an
identity a log of the set already has).

### C13 Policies on opening
- `Policy::Report`: open as C7 says and let the user resolve what is
  missing. For a replicated user.
- `Policy::Alone`: for a log without peers. A log with ops missing is
  reported with `WalError::Corrupt { op }` and stays held, for its user to
  truncate knowingly, since there is no copy to repair it from; an
  unjudged tail is accepted as the log's end, and the report still says
  it was unjudged.

### State tables

**The set**

| State | Accepts | Left by |
|---|---|---|
| Empty | `create`, `open` | either accepted → Making or Opening |
| Making | nothing | the last step done → Ready (`Ready`); a step failed → Empty (`Failed`), the file closed |
| Opening | nothing | the opening barrier done → Ready (`Opened` a log, then `Ready`); a read or a write failed → Empty (`Failed`), the file closed |
| Ready | everything | `close` → Closing; a poisoning failure → Poisoned |
| Poisoned | `close` | `close` → Closing |
| Closing | nothing | writes in flight done, a last barrier done unless poisoned, the pool's close reported → Empty (`Closed`) |

`lost` (after `SimIo::power_loss` or `process_exit`) returns any state to
Empty, reporting nothing, releasing every hold, allocating nothing.

**A log slot**

| State | Accepts | Left by |
|---|---|---|
| Free | `add` | accepted → Adding |
| Adding | nothing | its record durable → Open (`Added`) |
| Open | appends, reads, `set_record`, `truncate`, `trim`, `reset`, `remove` | a removal durable → Free (`Removed`) |
| Held | reads, `set_record`, `repair`, `truncate`, `reset`, `remove` | a repair that reaches `F`, a truncation or a reset → Open; a removal → Free |

With an operation in flight (`set_record`, `trim`, `truncate`, `reset`,
`repair`, `remove`) a log takes reads, and appends too during a `set_record` or a
`trim`; every other call is `Busy`.

**A chunk**

| State | Left by |
|---|---|
| Free | allocated to a log's append or repair → Owned |
| Owned, its header not yet durable: one entry | a barrier → Owned |
| Owned | its log's beginning passing it, a cut before it, or its log's removal, durable → Free |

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
| Entry write, write-back, record write | any error | Poisoned |
| Barrier (table write, sync) | done | Every log's `flushed` rises to its target; records and chunk headers it covered are durable |
| Barrier | any error | Poisoned |
| Read of an entry | done whole and it verifies | `Read` with its length |
| Read of an entry | done but it does not verify | `Read` with `Corrupt { op }`, or `Gone` if its log dropped it meanwhile |
| Read of an entry | short (the file ended) or any error | `Read` with the error; nothing poisoned |
| Read while opening | error, or a header that does not verify in either copy | `Failed`; the pool closed; the set Empty |
| Write or barrier while opening | any error | `Failed`; the pool closed; the set Empty |
| A step of creating | any error | `Failed`; the file closed and left for its user to remove; the set Empty |
| The pool's close | any outcome | `Closed`; the set Empty |

### Bounds, and what happens at each

| Bound | Reached when | Then |
|---|---|---|
| Free chunks | every chunk owned (not reachable while quotas fit the pool; kept as a check) | `Full` |
| A log's chunk quota | it owns its quota, live or cut | `Full`, until a trim |
| A log's entries quota | beginning to end holds it | `Full`, until a trim |
| A log's window | unflushed distance would pass it | `Window`, until a `Flushed` |
| A new chunk's second entry | its header not yet durable | `Busy`, until the next barrier |
| Entry writes in flight | `with_writes` | `Busy` |
| `Files` operation slots | every slot in flight | `Busy` |
| Staging blocks for chunk headers | two new chunks of one log in flight | `Busy` |
| Reads in flight | `with_reads`; opening walks as many logs at once | `Busy` |
| Record's user area | longer than the block leaves | `TooLarge` |
| Ops, epochs | `u64::MAX` | `Full` |
| Chunk sequence numbers | `u32::MAX` chunks used by one log | `Full` |

### What tasks 0.1 and 0.2 changed
Task 0.1 completed the contract against `longshore_file`; task 0.2 was an
independent review of that, which found it not ready: ten faults that lost
entries, brought voided ones back or reported a loss that had not
happened, and eleven gaps. Each is met above:

| Finding of the review | Met by |
|---|---|
| Truncation zeroed what the index held or a restart's walk reached, so voided entries beyond a hole returned when an identical prefix was appended again; a reset likewise | Epochs (C4): a cut raises the epoch and moves the log to a new chunk; nothing is zeroed, and no entry of an older epoch lies where a newer one is looked for |
| A new chunk's header could be lost while later entries of it landed, and be chained again | A chunk takes its second entry only once its header is durable (C4) |
| `flushed` and the table were never lowered, so a truncation below `flushed` was read as a loss | `flushed` is lowered by its user (C6, C10); the record's floor (C8); `F` and `t` never below the beginning |
| Chunks past the prefix counted as live, giving a wrong chain or a log `Full` for ever | Every opening ends with a cut (C7); the chain is read from the record and the headers by epoch and sequence number (C4) |
| The state after opening was unstated: entries read after a process's exit are not durable; one opening barrier broke the window argument | Opening writes back, cuts and runs one barrier before it reports (C7); the table carries targets, so no window argument is left |
| After a failed sync, bytes are readable that no sync makes durable | Opening writes every entry above `F` back, and a new record (C7, C11) |
| A hold did not survive the next barrier | A held log's table entry stays as read (C7) |
| The older record copy kept a truncation's mark | No marks: a cut is one record. A stale record is shown by a chunk of a later epoch (C8) |
| The tail was judged clean on a stale table, and was nearly always unjudged | The table carries `flushed` and targets; clean needs both copies readable (C7, C8) |
| A crash while creating could keep the header and lose the zeros | The fill is synced before the header is written (C4) |
| Two syncs of the pool could be in flight | The barrier is the only sync; records ride it (C6, C8) |
| The record did not hold the beginning's place | It does (C8) |
| The index's size and the read for a checksum | The index holds each entry's checksum (C9) |
| An append truncated away or in flight at `close` reported nothing | `Landed`, `Flushed`, and what `close`, a truncation and poisoning mean for it (C12) |
| A page span's holder never saw the write's event | `Landed` (C5) |
| Opening's writes failing; a failed creation's file | The outcome table |
| The barrier was due only to entry writes | Any write of the set (C6) |
| Held refused `set_record`; `trim` had no lower bound | The state table; C10 |
| A read racing a trim or a cut | `Gone` (C9) |
| Two logs of a set with one identity | Refused at `add` (C12) |
| A slot with chunks and no record; a lost table | `Unreadable` (C8); a tail unjudged without a range (C7) |
| One bad block hides a chunk of flushed entries | They are found missing and repaired into a new chunk (C7); the lost chunk holds nothing a repair needs |

Task 0.1's own changes stand: appends are refused, not queued; the format
feeds a body in pieces and its checksums are `u128`; a log's identity is
always given; an entries quota a class; a lower bound on the window; an
entry write that fails poisons the set; `reset` only forward.

## The invariants the tests check
- **W1** The entries from a log's beginning to its end have ops without
  gaps, and each one's parent is its predecessor's `sum`.
- **W2** `flushed` rises only by a barrier, falls only by a truncation or
  reset of its user, and is never above an entry not durable by the
  simulated disk's account. The flush table never names as flushed more
  than a completed barrier made durable.
- **W3** After any power loss or process exit, every op a log reported
  flushed and has not since truncated or reset away is in the reopened
  log's prefix, or in its reported missing range, or in its reported
  unjudged range, or the tail is unjudged without a range because a copy
  of the table was unreadable. Without a fault of the disk itself, every
  such op is in the prefix.
- **W4** A reopened log holds no entry never appended, none after the cut
  of a completed truncation, reset or opening that was not appended since,
  and none before a completed trim's beginning.
- **W5** After a power loss a record, or the flush table, read is one that
  was written whole, the last whose operation was reported or a later one
  that landed, and never a mix of two.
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
  successor is corrupt" does not hold: writes not yet synced can land out
  of order before a power loss. What tells a lost durable entry from a cut
  write is the flush table, for all but the last barrier. In every case the
  log reports and its user decides.
- *Shortening*: a truncation is a cut: the log's epoch rises in its
  record and its next entry opens a new chunk (C4, C10). Without it, a
  restart could find the old suffix still chained to the prefix.

## Risks / Trade-offs
- One failed sync poisons every log of the set, where a file per log
  would poison one. A failed sync means the device lost writes; the set
  reopens, and each log's opening says what survived.
- An entry fills whole blocks, and a log holds at least one partly used
  chunk. Users batch small records into an entry, as UltraGraphDB's rounds
  do; chunk size is a setting the bench informs.
- Writing the pool through at creation costs one pass over it, once.
- A cut leaves the rest of its chunk unused and takes a chunk of the
  log's quota until a trim passes it. Cuts are rare: a truncation, a
  reset, a restart.
- A new chunk takes one entry until a barrier has covered its header, so
  a log pauses for a barrier once a chunk.
- Opening reads every chunk's header, then every body from each log's
  beginning, several logs at once. A log whose beginning trails far behind
  opens slowly; trimming keeps it short, and the bench measures it.
- The index holds eight bytes an entry of a log's entries quota, planned
  at build.
- An entry intact beyond a lost one is recovered only by repairing the
  lost one, after which the walk goes on. A log without peers cannot, and
  loses what follows a lost entry when it truncates there: recovery to the
  last point the log is whole (*Questions settled*, 3).
- Opening writes back every entry above what the flush table shows
  flushed: at most a window a log when the table is there, the whole log
  when neither copy is.
- A CRC is not a cryptographic hash. The walk takes only an entry at the
  place it expects, with the op, parent and identity it expects, so a
  header forged inside a body is never looked at.
- A record's operation waits for the next barrier, so it takes as long as
  a flush.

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
4. **Can a log be removed from its slot? Yes: `remove`, one record.**
   Every set of longshore frees its slots; a slot that can never be freed
   makes a pool that only fills. Epochs make it safe at no new cost: the
   record marks the slot empty and keeps its epoch, and the next log of
   the slot starts above it (C8, C10).
5. **Is the record's user area larger than a block leaves? No.** It is for
   the few words of its user's state that must be durable apart from the
   entries. One block is what a write replaces whole, with the other copy
   standing if it tears, and it keeps the memory planned for records at a
   block a log (C8).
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
| Logic, accuracy | It claimed every flushed entry is found or reported corrupt; the last flushed entry, corrupted with nothing after it, looked like a torn end and vanished unreported | The flush table (C8) makes flushed entries before the last barrier provably durable; the last barrier's are reported as an unjudged tail (C7); W3 states exactly that |
| Significance, depth | A file per log meant a device flush per log per batch | A pool of chunks in one file per set: one sync for every log (C4, C6) |
| Accuracy | Durable writes promised durability on macOS, where `O_DSYNC` does not flush the drive's cache | Refused on macOS at plan time (C6) |
| Completeness | A truncation could zero headers before writes in flight landed, so they returned | Truncation waits for them first (C10) |
| Precision | The window counted written bytes, the judgement of the tail measures distance; dead space told them apart | Distances along a log count chunk headers and dead space (C4, C6) |
| Breadth, fairness | No alternatives were weighed | *Alternatives considered* |
| Implications | Every lone user had to write the same policy for holes | `Policy::Alone` (C13) |
| Clarity | Which record copy a write goes to was ambiguous when one is unreadable | Stated (C8) |
| Precision | Every log had one size | Classes of logs with their own sizes and quotas (C2) |
| Assumptions | A lone user of the crate was assumed, not shown | The crate is justified by layering and testing it alone; VSR is named as its first user (proposal, *Why*) |
