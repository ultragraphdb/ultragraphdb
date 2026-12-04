Each group ends with a review of its own diff; its findings are fixed before
the next group starts. The no-mistakes gate runs once, at the end of the
change.

## 0. The contract
- [ ] 0.1 `design.md`: state tables of a set, a log, a chunk and an operation; the table of every `Files` outcome against what the set does; an answer for every bound that can be reached, completing C1 to C13 and W1 to W9
- [ ] 0.2 Independent review of the contract, the bounds of C7 above all; corrections made there first, and in `openspec/design/VSR Distribution Protocol.md` (*The write-ahead log*, already brought in line with this proposal) where the review changes the contract

## 1. The crate, its plan and its format
- [ ] 1.1 `crates/longshore_wal` (Apache headers, workspace lints, `publish = false`, not in the facade); `openspec/project.md`'s crate list
- [ ] 1.2 `WalSizes` with classes of logs, `WalConfig::plan` on top of `FileConfig::plan`, with typed refusals; durable writes refused on macOS
- [ ] 1.3 `Format`, `Spans`, and the default format `Plain` with `longshore_crc`
- [ ] 1.4 `Logs::new`, handles with generations, `on_completion`, `poll`, `next_event`, `usage`
- [ ] 1.5 Review of group 1

## 2. Writing
- [ ] 2.1 Creating a pool: the file reserved and written through, its header, flush table and record copies, syncs of file and directory; creating a log in a slot
- [ ] 2.2 Chunks: headers, chains, quotas, the free list, `Full`
- [ ] 2.3 `append` and `append_sealed`: sealing, the chain check, block layout, a chunk's end and its dead space
- [ ] 2.4 Flushing: the flush table before each sync, one sync for the set, durable writes, `flushed` over out-of-order completions, the window
- [ ] 2.5 Records: two copies, the copy written, `set_record`
- [ ] 2.6 `read` with verification; each log's index
- [ ] 2.7 Failures: poisoning the set, `WalError`
- [ ] 2.8 Review of group 2

## 3. Opening, truncating, trimming
- [ ] 3.1 `open`: the pool's header, the flush table, the records, every chunk's header, each log's scan, the prefix, the search after it, holes classed, the unjudged range
- [ ] 3.2 `repair`, and resolving holes before appends
- [ ] 3.3 `Policy::Alone`
- [ ] 3.4 `truncate`: waiting for writes in flight, its record in progress, the voiding, the restart that finishes it
- [ ] 3.5 `trim`, and chunks back to the pool; `reset` after an op the log never held
- [ ] 3.6 Review of group 3

## 4. Tests
- [ ] 4.1 The contract suite, generic over `IO: Io`, on `SimIo`, `PosixIo` (macOS and Linux) and `UringIo` (`wal_uring`, added to `scripts/test-linux.sh`)
- [ ] 4.2 The model test on the simulated disk: several logs in one pool, seeded operations, failed syncs, torn writes, corrupt bits, power losses and process exits, W1 to W9 after every step and every reopening, replay by seed
- [ ] 4.3 The exploration (`model-checking`, *Log explored*), its part in `scripts/test-explore.sh`, run on macOS and in the Linux container, and its deliberate bugs, each found
- [ ] 4.4 Under the allocation guard: nothing allocated after build
- [ ] 4.5 Property tests (Hegel): the default format, the record and table codecs, the plan, chunk headers, the classification of holes against a model of batches and windows
- [ ] 4.6 `tests/README.md`: every row of the contract's tables with its tests, and what no test reaches
- [ ] 4.7 Review of group 4

## 5. Measurement and documentation
- [ ] 5.1 A bench in `longshore-bench`, on this Mac and on a DGX Spark's NVMe: appends a second and latency (median, p99) by entry size, writes in flight, number of logs and chunk size; group syncs against durable writes; the cost of one sync against the number of logs it covers, and against a sync per log; opening time by pool size; results in `bench/results/`; defaults set from them
- [ ] 5.2 `docs/wal.md`: the API, sizing and classes, the format, the pool and its chunks, durability, what opening reports and what a user does with it, the policy for a log alone, what the log does not do
- [ ] 5.3 Review of group 5
