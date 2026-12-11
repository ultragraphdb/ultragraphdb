# The write-ahead log

`ultragraphdb_transactions_wal` is a write-ahead log for programs that keep their own
state: logs of entries in op order, in a format the program declares,
written from the memory they lie in and checked on restart. Its first user
is to be `ultragraphdb_cluster_vsr` (`openspec/changes/stage-8-vsr`), which keeps a
replica group's journal in it. This page
describes the API, sizing, the format, the pool on disk, durability, what
opening reports and what its user does with that, every refusal and
every error with when it arises, and what the crate does not do. Its
contract is `add-wal/design.md`.

The crate is built, explored and measured on a real drive; it is not yet
published and not yet part of the `longshore` facade.

## What it is

`Logs` is a set of logs that share one pool file. Like `longshore_file`'s
`Files`, on which it is built, it is driven from the caller's own loop on
the caller's own thread: it borrows the I/O backend on each call, never
waits, never reads a clock and never draws a random number. It works from
three places only: the call that asks for something, `on_completion` and
`poll`. One set a core is the intended use, and a set holds many logs.

A log is a chain of entries with ops from 1 on, without gaps, each naming
the checksum of the one before as its parent. The log knows an entry only
as a header and a body, through a `Format` its user declares. It never
re-serializes: an entry is the same bytes on the wire, in memory and on
disk.

Everything is allocated when the set is built. After that nothing
allocates, `lost` included.

## What it is not

The crate is a log and nothing built on one. It does not replicate, does
not know what entries mean, keeps no checkpoint and compacts nothing. It
runs no cryptographic hash over a body: its checksums find damage, not
forgery. A set is one file on one drive; a core that writes to two drives
builds two sets. There is no salvage of entries beyond a lost one: that is
a tool's work, outside the set.

## One turn

```text
WalConfig::plan(limits, sizes)             once: the Limits with the set's share added
Logs::<F>::new(config, &limits, &mut x)    once: every table of the set
logs.create(&mut io, &mut x, path)         or logs.open(&mut io, &mut x, path, policy)
io.tick(wait, &mut out)                    collect
logs.on_completion(&mut io, &mut x, c)     route: false means "not mine"
logs.poll(&mut io, &mut x)                 submit what waited, and start a barrier
logs.next_event()                          pull events until None
```

Every call answers at once: with what was asked for, or with a `RefusedError`
that says why, and then nothing was submitted and nothing is held. What an
accepted operation led to comes later as one `Event`. `poll` is called
once a turn, after the turn's completions were given to the set: that is
when a barrier starts, so one barrier takes everything the turn landed.

Events are kept one a log and kind, and one a read, so not pulling them
loses none; an operation of a log is refused with `Busy` while the event
of its last is not taken, and `create` and `open` while an event of the
set itself waits.

Of what waits at once, `next_event` gives the set's own events first
(the `Ready` of a creation, `Failed`, `Closed`), then the reads', then
each log's in turn: `Unreadable`, `Opened`, `Landed`, `Flushed`,
`RecordSet`, `Repaired`, `Dropped`, and last the change that completed
(`Added`, `Truncated`, `Trimmed`, `Reset`, `Removed`); then the `Ready`
of an opening. `Poisoned` comes after the reads and after what the logs
had landed, flushed, recorded and repaired by then, and before their
`Dropped`.

## Sizing

```rust
let class = LogClass::new(logs, entry_max, window_bytes)
    .with_chunks(4)        // chunks one log may own
    .with_entries(1024);   // entries one log may hold, which sizes its index
let sizes = WalSizes::new(chunk_bytes, chunks)
    .with_class(class)     // up to four classes
    .with_writes(64)       // entry writes in flight
    .with_reads(4)         // reads in flight, and logs walked at once on opening
    .with_spans(4)         // spans one entry may lie in
    .with_durable_writes(false)
    .with_token_base(0);
let (limits, config) = WalConfig::plan(limits, sizes)?;
```

A class is a number of log slots of one size. The plan adds to `Limits`
the files, the operations and the buffers the set needs: block-aligned
ones of its own, and small ones for the file set under it. It adds no
tokens: the set uses a range of them, `config.tokens()` from
`config.token_base()`, which is what `with_token_base` gave. The ranges
of the sets on one backend, and of whatever else shares it, must not
overlap, since a completion is routed by its token; plan each on top of
the `Limits` the one before returned and give it the base after the
last one's range, as `docs/file.md` shows for `Files`. The set's own
buffers are taken from the caller's `Extents` by `Logs::new`
(`config.own_extents()` of them).

The plan refuses, each with its own `ConfigError`, what cannot work:

| Refused | `ConfigErrorEnum` | Why |
|---|---|---|
| A block that is not a power of two of at least 4,096 bytes | `Blocks` | Direct I/O; no backend takes a smaller block |
| `chunk_bytes` or a block-aligned buffer that is not whole blocks; a buffer of one block; chunks that have 2^32 blocks or more together | `Blocks` | Direct I/O; the chunks' blocks are counted in 32 bits |
| An entry of no bytes, or larger than a block-aligned buffer or than a chunk | `EntryMax` | An entry is scanned in one buffer and lies in one chunk |
| A window that is not whole blocks, or below twice the largest entry rounded to blocks | `Window` | The dead space a chunk's end leaves and one entry must fit |
| Quotas that together exceed the pool, or a quota below 2 | `Quota` | Every log can own its quota |
| A quota whose table entry does not fit a block | `Quota` | 491 chunks with blocks of 4,096 |
| No class, more than four, or a class of no logs or no entries | `Classes` | |
| No writes, no reads or no spans | `Counts` | |
| Durable writes on macOS | `DurableWrites` | `O_DSYNC` does not flush the drive's cache there |
| A count of the set's own that overflows, or more buffers on the backend than a `u32` names | `Tokens` | A backend is not built from such `Limits` |
| What the file set under it refuses: more than 1,023 spans an entry, a range of tokens that overflows, small buffers that hold no path or no list of that many spans | `Files(..)` | `docs/file.md` |

`Logs::new` refuses, with nothing taken from the caller's `Extents`:

| Refused | `ConfigErrorEnum` | Why |
|---|---|---|
| A format whose header is empty or larger than a block | `Format` | The header lies whole in an entry's first block |
| A class whose `entry_max` is smaller than the format's header | `Format` | No entry of that class could be appended |
| A format whose `SUM_BITS` is 0 or above 128 | `Format` | |
| Fewer free buffers in `Extents` than `config.own_extents()` | `Extents` | |

The pool's block is the backend's block size (`Limits::block_size`), at
least 4,096 bytes, and is to be the drive's unit of atomic write: a
logical block, as NVMe promises. Nothing is lost where it is not, as on
a drive that writes sectors of 512 bytes one at a time; see *What a torn
block costs*.

`logs.usage()` gives what the set has in use:

| `Usage` | Counts |
|---|---|
| `logs()` | Log slots that hold a log: one being added, an open one or a held one |
| `chunks_free()` | Chunks a log can take now: not a log's, not dropped by one whose barrier has yet to complete, not kept from a held log's chain cut at opening |
| `writes()` | Writes of entries in flight, and while a pool is created the writes of zeros that fill it; at most `with_writes` |
| `reads()` | Reads in flight, and reads done whose `Read` was not yet taken; at most `with_reads` |
| `barriers()` | Barriers completed since the pool was created or opened, the opening's own among them; each is one sync of the pool, or none with durable writes |

How large to make a log, from the measurements of
`ultragraphdb_transactions_wal_bench` in `ultragraphdb_bench/ultragraphdb_transactions_wal_bench/bench/results/`, `wal-compared.md` and
`wal-batch-size.md` (a DGX Spark's NVMe, whose sync costs a millisecond, and a laptop's SSD):

- **A window that does not bind.** The window is what a log may have
  appended and not yet flushed. Sixteen logs with a window of 80 entries
  each appended 364,573 entries a second; with 1,024, 623,282, refused
  nothing, and held some 165 each appended and not flushed: two to three
  syncs' worth. Make the window a few syncs' worth of what a log
  appends.
- **Room for the window and more.** A log is trimmed through what it has
  flushed; rows whose room (quota times chunk) was at least four times
  the window were not refused for a full log.
- **How much a sync covers** follows from the drive: the bytes a sync
  covers that give half of what the drive takes are the drive's rate
  times what a sync costs, some 19 MiB on that drive. With 1 MiB entries,
  4 to 16 a sync gave 2.1 to 5.0 GB/s flushed in 1.9 to 2.9 ms at the
  median.
- **Opening is paid by the entry.** A log is walked one read after
  another, some 5,000 entries a second whatever their size, and logs
  walked at once (`with_reads`) add up. A log of many small entries is
  kept short by trimming.

## The format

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
is an entry's identity and the parent of its successor, and the `sum` of
one entry fixes every entry before it. The default format, `Plain`, has a
64-byte header with CRC-64/NVME checksums and 18 bytes of its user's
(`Plain::start` writes them, with the size; `Plain::kind` and
`Plain::user` read them).

A format says how many bits its checksum has (`SUM_BITS`: 128 unless it
says otherwise, 64 for `Plain`). `sum` and `parent` give no value wider,
and a parent its user gives a log with `reset` must fit too.

A format's functions are given `HEADER` bytes that may be anything: a
header not yet sealed, or what a disk gave back where an entry should
lie. `size` and `op` are called before the header's checksum is checked,
so none of them may panic on bytes that are no header. The set believes
none of them alone: a size counts only from the header's own up to the
class's largest entry, and only if it fills the blocks the entry was
given in or lies within the blocks read; an entry from a disk is taken
only when both checksums hold and its op, parent and identity are the
ones its log expects.

A log's identity is given by its user when the log is added, and should
be drawn at random. Logs that hold copies of one sequence of entries, such
as a replica group's, are given the same identity, so an entry sealed by
one is appended to the others as it is, with `append_sealed`.

## Appending

`append(log, spans)` seals the entry in place with the next op, the last
entry's `sum` as its parent and the log's identity, and submits its write.
The entry's size is its user's to set in the header before the call
(`Plain::start` does): the set reads it there to know how many blocks
the entry fills, and sealing leaves it as it is. Whatever else the header
and the body hold is the user's too, and is covered by the checksums.
`append_sealed` takes an entry sealed elsewhere and accepts it only if it
is the next of the chain; `Chain` otherwise. Both return the op.

An entry lies in one or more spans, of extents or of pages of the receive
area, each whole blocks from a block boundary of its buffer: it is written
with direct I/O from that memory, and no byte of it is copied. An entry
received at another offset is moved by its user first. A span of an extent
is held by the file set until the write completes; a page is held by the
caller until `Landed`.

An append is never queued inside the set. What cannot go now is refused:

| Refusal | Until |
|---|---|
| `Window`: more would lie above `flushed` than the class's window | A `Flushed` |
| `Full`: the log is at its chunk or entries quota | A trim's `Trimmed` |
| `Busy`: writes in flight at their bound, or a change of the log in flight | An event |
| `Held`: the log is held (see *Opening*) | Its user resolves it |

`Landed { log, op }` reports the log's writes complete through an op, and
`Flushed { log, op }` that it is durable through one; rises not yet taken
are reported as one.

## Durability

A log's `flushed` is an op at or below which every entry is durable. It
rises only by a **barrier**, the set's only sync: the blocks of the table
that changed are written, and then one data sync of the pool covers every
write of every log completed before it. So a hundred logs that each
append an entry cost one sync. After a barrier that raised a log's
`flushed` one more runs, which writes that in the table; under load it is
the next batch's barrier.

With durable writes (`with_durable_writes`, `O_DSYNC`) each write is
durable when it completes and the barrier is the table's writes alone.
Which is faster is a property of the drive. On an NVMe drive whose sync
costs a millisecond (`ultragraphdb_bench/ultragraphdb_transactions_wal_bench/bench/results/wal-compared.md`), group syncs
appended more than durable writes in every row: 1.6 times as much with
one log of 4 KiB entries, 3.6 to 4.6 times otherwise. Durable writes
flushed sooner for one log of small entries alone (1.35 ms against 2.28
ms at the median). One sync for every log appended about twice as much
as a set and a sync a log, sixteen and a hundred logs alike, and
flushed 5.0 to 6.3 times sooner. **Group syncs are the default**, and
`with_durable_writes(true)` is for a set of one log of small entries
that wants the lowest latency more than throughput.

A failed sync, or a failed write of an entry, a record or a table block,
**poisons** the set: nothing more is reported flushed, every operation in
flight reports `Dropped`, and every call but `close` and reads is refused
with `Poisoned`. The set is closed and opened again to go on, and the
opening says what survived. *Calls, refusals and errors* has the detail.

## The pool on disk

The pool is one file, reserved and written through when it is created, so
that every later write lands in an extent that already holds data. It
holds a header, the table, a record a log, and the chunks; of the header,
each table block and each record there are two copies, on either side of
the chunks.

**The table is the authority on every log's extent.** A log's entry holds
where it begins, the chunks it owns in order, and where it ends, as
`flushed` and as the target of the barrier that wrote the entry, each with
the checksum of the entry there. An entry lies in one block, and a block
is replaced whole. So truncating, trimming, resetting, adding and removing
a log are each one change of its entry: nothing is zeroed, chunks carry no
headers, and what a log no longer names cannot be read as the log's again,
because a restart reads only what the table names and takes it only if its
chain arrives at the checksum the table holds.

An entry of a log starts at a block, fills whole blocks, and never crosses
its chunk's end: if it does not fit what is left, it goes to the start of
a new chunk. A chunk a log drops is another log's to take only when the
barrier that wrote the table without it has completed.

## Changing a log

| Call | What it does | Reported by |
|---|---|---|
| `add(class, identity)` | A log in a free slot of the class, with an identity no log of the set has (`Range` otherwise). The handle is returned at once; the log takes nothing until `Added` (`Busy`, and `Range` for a read) | `Added` |
| `truncate(log, after)` | The log ends after `after`; appends are refused until it is durable, and the log's writes in flight are waited for first | `Truncated` |
| `trim(log, through)` | The log begins after `through`, at or below `flushed`; appends go on | `Trimmed` |
| `reset(log, after, parent)` | The log is empty and continues after `after`, at or above its last op, as after a checkpoint; `parent` is the parent of its next entry, and is no wider than the format's checksum (`Range` otherwise) | `Reset` |
| `remove(log)` | The slot holds no log; the handle is stale | `Removed` |
| `set_record(log, bytes)` | The log's record: a few words of its user's state, a block less 48 bytes | `RecordSet` |
| `read(log, op, into)` | The entry, verified against the checksum the index holds | `Read` |

Each change of a log is in effect, and reported, when its barrier
completes; a crash before that leaves the log as it was, and never
between. A read of an entry that does not verify reports `Corrupt { op }`
and poisons nothing; one of an entry its log dropped meanwhile reports
`Gone`.

What a log is now is read without an event; each is refused with `Stale`
for a handle of a log that is no longer there:

| Call | Gives |
|---|---|
| `flushed(log)` | The op at or below which every entry is durable: what `Flushed` last reported, or what the opening found; lower after a truncation below it. Of a held log, what its table entry shows as flushed, which lies above its prefix when ops are missing |
| `last(log)` | The last op appended, flushed or not; the op before the first when the log holds no entry. Of a held log, its prefix |
| `beginning(log)` | The first op the log holds, or will: 1, the op after a trim's `through`, or the op after a reset's `after` |
| `record(log)` | The record as it was last reported durable; empty for a log that has set none |
| `record_max()` | Bytes of a record's area: the block less 48, so 4,048 with blocks of 4,096 |

## Opening

`open(path, policy)` reads the table and the records, walks each log from
its beginning through the places its entry names, and reports each log
with `Opened { log, report }`, and then `Ready`. The walk takes an entry
only at the place, with the op, the parent, the identity and the checksums
it expects, every body verified:

- up to `flushed`, entry by entry: the prefix ends where one is not found;
- from `flushed` to the target, together or not at all: only if the chain
  arrives at the checksum the table holds for the target;
- beyond the target, nothing is read.

Before anything is reported, what was read and no table shows flushed is
written again in place and synced: after a process's exit, or a failed
sync, bytes can be read that no later sync would save.

A `Report` gives the first op, the prefix, what the table shows as
`flushed` and target, from how many copies the table block and the
record were read, and for a held log the first op the set cannot vouch
for (`corrupt()`). A log is **held** when the table promises more than was
found, or cannot be trusted:

| The report shows | It means | Its user |
|---|---|---|
| `missing()`: ops from the prefix to `flushed` | They were durable, and the disk lost them | Repairs them from a peer, or truncates |
| `unjudged()`: ops from `flushed` to the target | Written before the table was; the barrier that would have made them durable did not complete, or completed and the disk lost them since. The two cannot be told apart | Repairs them if a peer has them, or truncates at the prefix |
| `table() == Copies::One` | The copy that verified may be a version behind: the log may have reported more flushed than is shown, and can show entries since truncated or trimmed away | Serves nothing from the prefix its peers have not confirmed; truncates, resets or removes |
| `table_held()` | The same reason, kept: this opening or an earlier one read the table block from one copy. It stays once the block is written again, when `table()` says `Copies::Two`, and repairing to the target does not end it | As for `table() == Copies::One` |
| `conflict()` | The log names a chunk, or has an identity, that another log has: the drive lost a table block it reported written | Truncates, resets or removes |

`record()` says from how many copies the log's record was read, and
holds no log:

| `record()` | It means | Its user |
|---|---|---|
| `Copies::Two` | Both copies verified; the newer is the record | |
| `Copies::One` | One copy did not verify. What `record(log)` gives is the other, which may be older than the last record `RecordSet` reported; if that copy was an earlier log's of the slot, the record is empty. The opening writes the lost copy again from the one read, so the next opening reads two | Checks the record against what else it knows, and sets it again if it is behind |
| `Copies::None` | Neither copy verified: the record is empty, and is reported so at every opening until one is set again. The next `set_record` writes both copies, so a copy only misread is not taken later over it | Sets a record again |

A held log refuses appends with `Held`, and stays held across every
barrier and every restart until its user resolves it: the hold is marked
in the log's table entry before it is reported.

**What a held log's prefix is worth.** Every entry of the prefix
verifies and chains from the log's beginning, and reads are taken
through it. It is not yet what the table vouches for. With ops missing,
the prefix is fixed by the checksum the table holds for `flushed` only
once a repair arrives there: if the drive lost a write in silence after
a truncation, the prefix can hold an entry the truncation voided. With
the table block read from one copy, the log may be a version behind: it
can show entries since truncated, a beginning since trimmed away, or a
log since removed or reset. So a replicated user serves and accepts
nothing from a held log's prefix that its peers have not confirmed. A
repair with the entry a peer holds is refused with `Chain` if the prefix
is not the peer's; its user then truncates lower.

- `repair(log, entry)` writes a sealed copy of the first entry after the
  prefix where the table places it. It is refused with `Chain` if it
  cannot be the entry the table names. The walk then goes on over what is
  intact beyond it; `Repaired { log, prefix }` reports the new prefix once
  a barrier has covered what was written. When the prefix reaches the
  target and nothing else held the log, the log is open. Above `flushed`
  a repair's progress holds across a restart only once the prefix has
  reached the target, since the entries between the two are taken
  together or not at all: until then a restart finds the prefix at
  `flushed` again, and the same entries are repaired again.
- `truncate(log, after)` with `after` at or below the prefix accepts the
  log as ending there.
- `reset` and `remove` give the log up.

`Unreadable { slot }` reports a slot the table cannot vouch for: neither
copy of its block verified, or one did and shows no log where the other
may have held one. The slot is free.

`repair` also takes a corrupt entry of an **open** log, which `read`
reported: the same entry, with the checksum the index holds, written in
place. Appends go on meanwhile.

### A log without peers

`Policy::Report` is for a log with peers to repair from. `Policy::Alone`
is for one without: a log held only for an unjudged tail is truncated at
its prefix by the set and opens there, its report still naming the range;
any other hold is reported and stays, for its user to truncate knowingly.
This is recovery to the last point the log is whole. It is the one case
in which the set ends a log earlier unasked, and it can cut entries the
log had reported flushed if the disk damaged them before the confirming
barrier completed. Durable writes have no unjudged range.

The policy is the set's. A set that holds replicated logs and lone ones
opens with `Policy::Report`, and its user truncates a lone log itself.

### What a torn block costs

A block of the table or a record that a power loss tears within itself
fails its checksum; its other copy is read, and the logs of that table
block are held with `table() == Copies::One`. No entry is lost by that,
but on a drive whose atomic unit is smaller than the pool's block a power
loss during a barrier holds logs that nothing happened to. The pool's
block is at least 4,096 bytes, so a drive that writes sectors of 512
bytes one at a time is such a drive.

## What is not detected

- A table block or record that the drive reports written and synced and
  does not hold, with the block it replaced still intact: the older
  version reads as the newest. Every other damage to them is found.
- Damage that leaves a CRC-64 intact.
- A second set that opens the same pool: nothing stops it, and the two
  would overwrite each other.

An entry write that the drive loses, tears or puts in the wrong place and
reports done, and a bit that flips on the medium, are found: by a read,
as `Corrupt`, and by an opening, as ops missing or unjudged.

The header, each block of the table and each record have two copies, at
the two ends of the pool, and an opening writes a damaged copy again
from the other. Damage to both copies of one of them between two
openings is beyond that, and is reported, never passed over:

| Both copies lost of | What an opening says |
|---|---|
| The header | The pool is refused: `Failed(NotAPool)`. Its user must not make a new pool in its place and go on as if nothing had been there |
| A block of the table | `Unreadable` for each slot of the block. The opening's barrier writes the block in both copies |
| A log's record | The log's report has `record()` as `Copies::None`, at every opening until a record is set again |

## What it needs of the layer below

Beyond what `docs/file.md` promises, and as the simulated disk gives it:
bytes of a completed write stay readable after a process's exit; bytes
written after a failed sync and covered by a later sync that succeeds are
durable; and no write of a dead process lands after the pool is opened
again. Where a kernel or a drive does not give the second, a pool poisoned
by a failed sync is made again from peers, not reopened.

## Closing and losing power

`close` waits for every write and read in flight; then, unless the set is
poisoned, a barrier covers everything written and completes every
operation in flight, each with its own event, and a last one confirms
every log in the table; then the pool is closed and `Closed` is reported.
A pool closed this way opens with no tail unjudged.

`lost(&mut x)`, after a power loss or when the process starts again,
forgets everything in flight, releases every hold, reports nothing and
allocates nothing. Every handle is stale. The pool is opened again.

## Calls, refusals and errors

A call is refused at once, with a `RefusedError`, and then nothing was
submitted and no buffer is held; or it is accepted, and what came of it
is reported later, once, by an event.

### Creating, opening and closing

`create(path)` makes a new pool. The file is opened new, so the path
must name no file: over one that exists the creation fails with
`Failed(File(Exists))`. `Ready` reports the pool made and durable, its
directory entry too.

A creation that fails reports `Failed(..)`, closes what it had opened and
leaves the file it made, for its user to remove before creating there
again. As a rule that file has no header, since the header is written
last, and `open` refuses it as `NotAPool`; if the failure came after the
header's two copies were written (of the sync that follows them, or of
the directory's), the file may open as a pool.

`open(path, policy)` reports `Opened` for each log, `Unreadable` for each
slot it cannot vouch for, and then `Ready`; or `Failed(..)` and nothing
else.

`close()` is taken of a set that is ready or poisoned. `Closed` comes
when everything in flight has reported and every event before it was
taken: the `Ready` of a creation or an opening is not lost by closing
before it was pulled.

### `Failed` and `Poisoned`

| Event | It means | The set after it |
|---|---|---|
| `Failed(e)` | A creation or an opening did not come through, and `e` says why | Empty: no pool, nothing in flight, its files closed, every handle stale. It takes `create` or `open` again once the event was taken |
| `Poisoned(e)` | A barrier's sync failed, or a write of an entry, a record, a repair or a table block failed or was done short; `e` is that failure. Reported once | Poisoned. Nothing more is reported flushed, and what `flushed` gave stays true. Each log that had an operation in flight, or appends not yet flushed, reports one `Dropped`. Every call is refused with `Poisoned` but `close`, `read` and what reads the set without an event (`flushed`, `last`, `beginning`, `record`, `usage`). A page given to an append whose write had not landed is the caller's again only at `Closed`, or after `lost`. `close` runs no barrier; the opening after it says what survived |

A barrier that fails while a pool is being opened fails the opening:
`Failed(e)`, not `Poisoned`.

### Every `RefusedError`

| `RefusedErrorEnum` | When | Its user |
|---|---|---|
| `NotOpen` | `create` or `open` on a set that has a pool, or is creating, opening or closing one. `close` on a set that is neither ready nor poisoned. Any other call on a set with no pool, or creating, opening or closing one | Waits for `Ready`, or for `Closed` |
| `Poisoned` | Any call on a poisoned set but `close`, `read` and the calls that report nothing | Closes the set and opens it again |
| `Stale` | A handle of a log that was removed, or from before the set last closed, lost its pool or failed to open one | Uses the handle `Added` or `Opened` gave |
| `Busy` | `create` or `open` while an event of the set itself (`Failed`, `Closed`) waits to be taken. A log still being added, for every call but a read. An append while a truncation, a reset or a removal of the log is in flight, or with as many entry writes in flight as `with_writes`. `truncate`, `trim`, `reset` or `remove` while a change or a repair of the log is in flight, or its event not yet taken. `set_record` while one is in flight or its `RecordSet` not yet taken, or the log is being removed. `repair` while a repair or a change of the log is in flight, or its `Repaired` not yet taken. A read of an entry whose write has not completed, or with as many reads in flight and `Read` events not yet taken as `with_reads`. Any call when the file set has no operation free | Takes the events, and tries again after the next of that log |
| `Full` | An append: the log owns its quota of chunks, those a trim dropped among them until `Trimmed`; or it holds its quota of entries; or the pool has no free chunk; or its ops are used up (the last is `u64::MAX - 1`). `add`: the class has no free slot, or the events of the log its free slot held were not yet taken | Trims; removes a log; takes the events |
| `Window` | An append that would put more of the log beyond `flushed` than its class's window | Waits for a `Flushed` |
| `Held` | An append to a held log, or a trim of one | Repairs it, truncates it at or below its prefix, resets it or removes it |
| `Chain` | `append_sealed`: the entry's op is not the next, its parent not the last `sum`, its identity not the log's, or a checksum does not hold. `repair` of a held log: the entry is not the next after the prefix in the same way, nothing is missing, or it cannot be the entry the table names (it would end beyond its chunk's used blocks or beyond the target's place, or at `flushed` or the target it has not that op's `sum` and place). `repair` of an open log: it is not an entry the log holds, with the `sum` and the size the log has for it | Gets the entry its peer holds. If the prefix is not its peer's, truncates lower |
| `TooLarge` | An entry larger than its class's `entry_max`, or whose header gives a size below the header's own; an entry in more spans than `with_spans` (and than eight, for the repair of an open log); a record longer than `record_max()`; a read into less memory than the entry's blocks fill | A fault of its program, or of its plan |
| `Unaligned` | No span; a span that is empty, or whose offset or length is not whole blocks; spans that are not, together, the blocks the header's size fills | A fault of its program |
| `Extent` | An extent the caller no longer holds, or holds too many times, given to an append, a repair or a read; a page of the receive area given to the repair of an open log | A fault of its program; moves the entry to an extent |
| `BadPath` | A path that is empty, holds a NUL byte, or is longer than the set keeps: half of a small buffer less 256 bytes, less one, so 383 bytes with small buffers of 1,024 | Another path, or larger small buffers |
| `Range` | `add`: a class there is not, or an identity a log of the set has. `read`: an op the log does not hold, beyond a held log's prefix, or of a log still being added. `truncate`: an `after` below the op before the beginning or above the last op, or above a held log's prefix. `trim`: a `through` below the beginning or above `flushed`. `reset`: an `after` below the last op, or below a held log's target, or with no op left after it; a `parent` wider than the format's checksum | A fault of its program |

### Every `WalError`

| `WalError` | Where | When | Its user |
|---|---|---|---|
| `File(e)` | `Failed`, `Poisoned`, `Read` | The file operation that failed, as `longshore_file` reports it: a step of a creation (`Exists` for a path that names a file) or of an opening (`NotFound`), the write or the sync that poisoned the set (`SyncFailed`), or a read, which poisons nothing | As for the event it comes in |
| `NotAPool` | `Failed` of `open` | Neither copy of the pool's header verifies: the file is no pool, or a creation's that did not finish, or a pool that lost both copies | Removes what a failed creation left. Does not make a new pool in the place of one that was lost and go on as if nothing had been there |
| `Mismatch` | `Failed` of `open` | The header is a pool's of another plan (block, chunk size, chunks, classes) or of another format | Opens it with the plan and the format it was made with |
| `Short` | `Read`, `Poisoned`, `Failed` of `open` | A read ended before the entry did. A write of an entry, a record, a repair or a table block was done short. A write of an entry that an opening, or a repair's walk, was writing again did not complete whole | As for the event it comes in |
| `Corrupt { op }` | `Read` | The entry read does not verify against the checksum its log holds for it | Repairs it in place with the same entry from a peer (`repair`); the log goes on meanwhile |
| `Gone` | `Read` | The log dropped the entry while the read was in flight: a trim, a truncation, a reset or a removal | Nothing: the entry is no longer the log's |

## How it is checked

| Check | What it holds to | Run |
|---|---|---|
| Contract suite | A log that keeps what it is given across a close and an opening, the refusals, two sets on one backend; on the simulator, `kqueue`/`epoll` with real files, and `io_uring` | `cargo test -p ultragraphdb_transactions_wal --test unit utils::check`; `wal_uring` in `scripts/test-linux.sh` |
| Unit tests | The rows of the contract's tables on the simulator, all but those `ultragraphdb_transactions/ultragraphdb_transactions_wal/tests/README.md` lists as reached by no test: the plan and each of its refusals, the default format's bytes and a format of the user's, appending, the barrier, changes, events and their order, what each call refuses, the backend short of room, opening, holds, repairs | `cargo test -p ultragraphdb_transactions_wal --test unit` |
| Model test | Seeded operations on two logs against a model of the histories a crash may leave; nine campaigns (clean, power losses, failed syncs, flipped bits, silent faults, reported errors, process exits, crashes while opening, blocks torn within themselves); a failure replays with `WAL_MODEL=Campaign:seed` | `cargo test --release -p ultragraphdb_transactions_wal --test wal_model campaigns::` (`WAL_MODEL_SEEDS=n` for more seeds) |
| Explorations | Every order of completions, every power loss and exit, and the faults each scenario names, within stated bounds, against the same model: thirteen scenarios of logs and one of creating a pool; twenty-one deliberate bugs, each of which one must find | `scripts/explore.sh` (`--mutants` for the bugs), through Bazel under `--config=explore`; also in the Linux container |
| Allocation guard | Nothing allocated after build | `cargo test -p ultragraphdb_transactions_wal --test wal_alloc` |
| Property tests | The on-disk codecs, the plan, a body fed in pieces, and the walk over drawn histories with bits flipped | `cargo test -p ultragraphdb_transactions_wal --test property` |
| Scenarios | The change's scenarios (`openspec/changes/adopt-longshore-wal/specs/pooled-log/spec.md`): a log keeps what it is given, a set refuses at once what it cannot take, two sets share one backend; on the simulator | `cargo test -p ultragraphdb_transactions_wal --test bdd` |
| Fuzz targets | `wal_blocks`: the parsers of what opening reads. `wal_open`: the opening of a pool whose blocks the fuzzer edited, checksums made right | `scripts/fuzz.sh wal_blocks`, `scripts/fuzz.sh wal_open` |
