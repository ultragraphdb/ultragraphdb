# The write-ahead log

`longshore_wal` is a write-ahead log for programs that keep their own
state: logs of entries in op order, in a format the program declares,
written from the memory they lie in and checked on restart. Its first user
is `longshore_vsr`, which keeps a journal a replica group in it. This page
describes the API, sizing, the format, the pool on disk, durability, what
opening reports and what its user does with that, and what the crate does
not do. Its contract is `openspec/changes/add-wal/design.md`.

The crate is not published and not part of the `longshore` facade until
its explorations pass and it has been measured on a real drive.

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

Every call answers at once: with what was asked for, or with a `Refused`
that says why, and then nothing was submitted and nothing is held. What an
accepted operation led to comes later as one `Event`. `poll` is called
once a turn, after the turn's completions were given to the set: that is
when a barrier starts, so one barrier takes everything the turn landed.

Events are kept one a log and kind, and one a read, so not pulling them
loses none; an operation of a log is refused with `Busy` while the event
of its last is not taken.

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
the file, the operations, the tokens and the block-aligned buffers the
set needs, and refuses, each with its own `ConfigError`, what cannot work:

| Refused | Why |
|---|---|
| `chunk_bytes` or a window that is not whole blocks | Direct I/O |
| An entry larger than a block-aligned buffer or than a chunk | An entry is scanned in one buffer and lies in one chunk |
| A window below twice the largest entry | The dead space a chunk's end leaves and one entry must fit |
| Quotas that together exceed the pool, or a quota below 2 | Every log can own its quota |
| A quota whose table entry does not fit a block | Some 490 chunks with blocks of 4,096, 43 with blocks of 512 |
| Durable writes on macOS | `O_DSYNC` does not flush the drive's cache there |

The pool's block is the backend's block size (`Limits::block_size`), and
is to be the drive's unit of atomic write: a logical block, as NVMe
promises. Nothing is lost where it is not; see *What a torn block costs*.

`logs.usage()` says how many slots hold a log, how many chunks are free
and what is in flight.

How large to make a log, from the measurements on an NVMe drive
(`bench/results/wal-first-measurements.md`):

- **Room, not chunk size, sets the speed.** A log that fills waits for a
  trim's barrier. Give a log a quota, in bytes, of at least sixteen
  times what it has in flight (entries in flight times their size);
  with entries of 1 MiB the gain goes on to thirty-two times. Chunks of
  1 MiB and of 16 MiB that give the same room append the same.
- **Opening is paid by the entry.** Every entry a log holds is read and
  verified, one read an entry, some 22,000 small entries a second over
  four logs on that drive: a gibibyte of 4 KiB entries opens in about
  twelve seconds, a quarter of one of 64 KiB entries in under one. A
  log of small entries is kept short by trimming.

## The format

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

The header's checksum covers the body's checksum and the parent, so `sum`
is an entry's identity and the parent of its successor, and the `sum` of
one entry fixes every entry before it. The default format, `Plain`, has a
64-byte header with CRC-64/NVME checksums and 18 bytes of its user's.

A log's identity is given by its user when the log is added, and should
be drawn at random. Logs that hold copies of one sequence of entries, such
as a replica group's, are given the same identity, so an entry sealed by
one is appended to the others as it is, with `append_sealed`.

## Appending

`append(log, spans)` seals the entry in place with the next op, the last
entry's `sum` as its parent and the log's identity, and submits its write.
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
Which is faster is a property of the drive; the bench measures both. On
an NVMe drive whose sync takes a good millisecond, group syncs appended
three to four times as much as durable writes with sixteen and with a
hundred logs, and the two were close with one log; on a laptop's drive,
whose sync takes six, one sync for a hundred logs is the whole point.
Group syncs are the default.

A failed sync, or a failed write of an entry, a record or a table block,
**poisons** the set: nothing more is reported flushed, every operation in
flight reports `Dropped`, and every call but `close` and reads is refused
with `Poisoned`. The set is closed and opened again to go on, and the
opening says what survived.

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
| `add(class, identity)` | A log in a free slot of the class | `Added` |
| `truncate(log, after)` | The log ends after `after`; appends are refused until it is durable, and the log's writes in flight are waited for first | `Truncated` |
| `trim(log, through)` | The log begins after `through`, at or below `flushed`; appends go on | `Trimmed` |
| `reset(log, after, parent)` | The log is empty and continues after `after`, at or above its last op, as after a checkpoint | `Reset` |
| `remove(log)` | The slot holds no log; the handle is stale | `Removed` |
| `set_record(log, bytes)` | The log's record: a few words of its user's state, a block less 48 bytes | `RecordSet` |
| `read(log, op, into)` | The entry, verified against the checksum the index holds | `Read` |

Each change of a log is in effect, and reported, when its barrier
completes; a crash before that leaves the log as it was, and never
between. `record(log)` gives the record as it was last reported durable.
A read of an entry that does not verify reports `Corrupt { op }` and
poisons nothing; one of an entry its log dropped meanwhile reports `Gone`.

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
| `conflict()` | The log names a chunk, or has an identity, that another log has: the drive lost a table block it reported written | Truncates, resets or removes |

A held log refuses appends with `Held`, and stays held across every
barrier and every restart until its user resolves it: the hold is marked
in the log's table entry before it is reported.

- `repair(log, entry)` writes a sealed copy of the first entry after the
  prefix where the table places it. It is refused with `Chain` if it
  cannot be the entry the table names. The walk then goes on over what is
  intact beyond it; `Repaired { log, prefix }` reports the new prefix once
  a barrier has covered what was written. When the prefix reaches the
  target and nothing else held the log, the log is open.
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
loss during a barrier holds logs that nothing happened to.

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
| A block of the table | `Unreadable` for each slot of the block |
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

## How it is checked

| Check | What it holds to | Run |
|---|---|---|
| Contract suite | A log that keeps what it is given across a close and an opening, the refusals, two sets on one backend; on the simulator, `kqueue`/`epoll` with real files, and `io_uring` | `cargo test -p longshore_wal --test wal_contract`; `wal_uring` in `scripts/test-linux.sh` |
| Unit tests | Each row of the contract's tables on the simulator: appending, the barrier, changes, events, opening, holds, repairs | `cargo test -p longshore_wal --test wal_units` |
| Model test | Seeded operations on two logs against a model of the histories a crash may leave; campaigns clean, power losses, failed syncs, flipped bits; a failure replays with `WAL_MODEL=Campaign:seed` | `cargo test --release -p longshore_wal --test wal_model` (`WAL_MODEL_SEEDS=n` for more seeds) |
| Allocation guard | Nothing allocated after build | `cargo test -p longshore_wal --test wal_alloc` |
| Property tests | The on-disk codecs and the plan | `cargo test -p longshore_wal --test wal_props` |
| Fuzz targets | `wal_blocks`: the parsers of what opening reads. `wal_open`: the opening of a pool whose blocks the fuzzer edited, checksums made right | `scripts/fuzz.sh wal_blocks`, `scripts/fuzz.sh wal_open` |
