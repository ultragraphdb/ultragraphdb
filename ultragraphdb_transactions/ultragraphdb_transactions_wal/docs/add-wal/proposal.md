# Change: A write-ahead log crate, longshore_wal

## Why
`longshore_vsr` (`openspec/design/VSR Distribution Protocol.md`) needs a
journal for every replica group, and a core hosts many groups. Getting a
log right on top of `longshore_file` is subtle: writes complete out of
order, a sync covers only what completed before it, a power loss can tear
a write, a disk can corrupt what it holds, and a truncated suffix must not
come back after a restart. Done per group, it also costs a device cache
flush per group per batch, which on a drive without power-loss
protection is milliseconds each.

A log crate of its own, below `longshore_vsr`, does it once and is tested
alone on the simulator under every fault, as `longshore_file` is below
it. Its first user is `longshore_vsr`; through it, UltraGraphDB, whose
single node runs groups of one. A program without replication can use it
directly, with a default policy for what a restart finds.

The log is generic: it knows an entry only as a header and a body, laid
out by a format its user declares. What the entries mean, and any store
built from them, stay with the user.

## What Changes
- New crate `longshore_wal`, `publish = false` and not re-exported by the
  `longshore` facade until its explorations pass and it has been measured
  on a real drive:
  - `Logs`: a set of logs sharing one **pool file**, planned from `Limits`
    at build (`WalConfig::plan`, sizes per class of log) and driven like
    `Files` and `Net`: `on_completion`, `poll`, `next_event`. One set a
    core is the intended use.
  - The pool is a fixed number of **chunks**, reserved and written through
    when it is created. Each log owns a chain of chunks, appends into its
    newest and frees whole chunks when it trims.
  - **One sync for every log** of the set: a data sync of the pool covers
    every write completed before it, whatever log it belongs to. Or
    durable writes (`O_DSYNC`), refused on macOS, where they do not
    flush the drive's cache. The default is chosen by measurement.
  - **The table is the authority on every log's extent.** Each log has
    one entry in it: where it begins, the chunks it owns in order, and
    where it ends, as `flushed` and as the target of the barrier that
    wrote the entry, each with the checksum of the entry there. An entry
    lies in one block, kept in two copies and written only by a barrier,
    so it costs block writes and no sync of its own. A restart reads only
    what the table names, up to the target, and takes it only if its
    chain arrives at the checksum the table holds.
  - So **nothing on disk is ever undone**: truncating, trimming,
    resetting, adding and removing a log are each one change of its
    entry. Nothing is zeroed, chunks carry no headers, and what a log no
    longer names cannot be read as the log's again.
  - A `Format` trait, by which the user declares where an entry's size,
    op number, parent checksum, log identity and checksum lie; a default
    format with CRC-64/NVME from `longshore_crc`.
  - Entries start at a block, fill whole blocks, never cross a chunk's
    end, and are written with direct I/O from the registered memory they
    lie in. `append` seals an entry in place; `append_sealed` takes one
    sealed elsewhere and checks its chain. What is appended and not yet
    flushed, the dead space at a chunk's end included, is bounded by the
    log's window; an append beyond it is refused, never queued.
  - A log's identity given by its user when the log is added, so a
    replica group's logs share it; a log removed from its slot, and the
    slot used again.
  - A record per log, an area its user owns, in two copies, durable by
    the barrier, which is the set's only sync; `truncate` after an op, so
    a voided entry never returns; `trim` through an op; `reset` to
    continue after an op the log never held, as after a checkpoint; `read`
    of entries, verified.
  - Opening walks each log and reports its valid prefix, what its table
    entry shows flushed, the ops missing between them (durable and lost
    by the disk), and the unjudged range: what the log's last barrier
    alone can have reported. A log with either, or with a table block
    read from one copy, is held until its user resolves it. Before it
    reports, opening writes again what it cannot know to be durable, and
    syncs. The log never shortens itself unasked: its user repairs from a
    peer or truncates, or opens with the policy for a log without peers.
  - A failed sync or a failed write poisons every log of the set;
    it is closed and opened again to continue. One `WalError`, the same on every backend.
- Tests: a contract suite on `SimIo`, `PosixIo` and `UringIo`; a model test
  on the simulated disk with failed syncs, torn writes, corrupt bits, power
  losses and process exits, checking the invariants after every step; an
  exploration with deliberate bugs it must find; the allocation guard;
  property tests; a real-kernel self-check (`wal_uring`).
- Measured on this Mac and a DGX Spark's NVMe: appends a second and
  latency by entry size, writes in flight, number of logs, chunk size and
  durability mode, and the cost of a sync against the number of logs it
  covers; results in `bench/results/`; `docs/wal.md`.
- The design note is corrected where this change refines it.
- **Not in this change:** replication (`add-vsr`); a graph of the log's
  state machine for coverage (`add-statechart`); a set over several
  drives (a core builds a set a drive); salvage of entries beyond a lost
  one; compaction, checkpoints or any store built from entries.

## Impact
- Affected specs: `write-ahead-log` (ADDED); `model-checking` (ADDED: the
  log explored); `simulated-disk` (requirements added to the spec
  directly, after the archive: placed failure of a sync, misdirected
  reads, misdirections noted by kind, power loss keeping any sectors).
- Affected code: new `crates/longshore_wal`; the workspace `Cargo.toml`;
  `scripts/test-explore.sh`, `scripts/test-linux.sh`;
  `crates/longshore-bench` (a self-check and a bench); `docs/wal.md`;
  `openspec/project.md` (the crate list);
  `openspec/design/VSR Distribution Protocol.md` (*The write-ahead log*).
- Builds on `longshore_file` (`file-io`) and the simulated disk
  (`simulated-disk`), which its explorations and review changed: a
  placed `PlacedFault::MisdirectedRead`; misdirected writes and reads
  noted, and counted, by kind (`misdirected_write_count`,
  `misdirected_read_count`); `DiskFaults::with_any_sectors`, a power
  loss that keeps any of a write's unsynced sectors rather than a
  prefix; and a sync failed by a placed fault losing the writes it
  would have covered, as a failed sync by rate does. `simulated-disk`
  gives them as requirements.
