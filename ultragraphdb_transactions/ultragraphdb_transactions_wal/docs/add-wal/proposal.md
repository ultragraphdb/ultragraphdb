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
    newest and frees whole chunks when it trims. Chunks describe
    themselves, so no allocation table is written.
  - **One sync for every log** of the set: a data sync of the pool covers
    every write completed before it, whatever log it belongs to. Or
    durable writes (`O_DSYNC`), refused on macOS, where they do not
    flush the drive's cache. The default is chosen by measurement.
  - A **flush table**, written with each batch, records how far every
    log's `flushed` had reached at the last completed sync. It costs one
    block write a batch and no sync of its own, and lets a restart tell
    a flushed entry the disk lost from one a power loss cut, for all but
    the last batch.
  - A `Format` trait, by which the user declares where an entry's size,
    op number, parent checksum, log identity and checksum lie; a default
    format with CRC-64/NVME from `longshore_crc`.
  - Entries start at a block, fill whole blocks, never cross a chunk's
    end, and are written with direct I/O from the registered memory they
    lie in. `append` seals an entry in place; `append_sealed` takes one
    sealed elsewhere and checks its chain. Unsynced bytes, the dead space
    at a chunk's end included, are bounded by the log's window.
  - A log's identity given at creation, so a replica group's logs share
    it, or drawn at random.
  - A state record per log in two copies; `truncate` after an op, durable,
    waiting for writes in flight, so a voided entry never returns; `trim`
    through an op; `reset` to continue after an op the log never held, as
    after a checkpoint; `read` of entries, verified.
  - Opening reports, for each log, its valid prefix, what the flush table
    says it had flushed, every hole (corrupt, or possibly torn), and the
    range a restart cannot judge: the last batch. The log never shortens
    itself unasked: its user truncates or repairs, or opens with the
    default policy for a log without peers.
  - A failed sync poisons every log of the set; they are reopened to
    continue. One `WalError`, the same on every backend.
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
  state machine for coverage (`add-statechart`); compaction, checkpoints
  or any store built from entries.

## Impact
- Affected specs: `write-ahead-log` (ADDED); `model-checking` (ADDED: the
  log explored).
- Affected code: new `crates/longshore_wal`; the workspace `Cargo.toml`;
  `scripts/test-explore.sh`, `scripts/test-linux.sh`;
  `crates/longshore-bench` (a self-check and a bench); `docs/wal.md`;
  `openspec/project.md` (the crate list);
  `openspec/design/VSR Distribution Protocol.md` (*The write-ahead log*).
- Builds on `longshore_file` (`file-io`) and the simulated disk
  (`simulated-disk`), unchanged.
