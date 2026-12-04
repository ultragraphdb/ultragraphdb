Each group ends with a review of its own diff; its findings are fixed before
the next group starts. The no-mistakes gate runs once, at the end of the
change.

## 0. The contract
- [x] 0.1 (C1 to C13 completed against `longshore_file` as built; state tables of the set, a log slot, a chunk and an index entry; the outcome table; the bounds table; ten corrections, listed in the design) `design.md`: state tables of a set, a log, a chunk and an operation; the table of every `Files` outcome against what the set does; an answer for every bound that can be reached, completing C1 to C13 and W1 to W9
- [x] 0.2 (independent review: not ready; ten faults and eleven gaps, each met in the design's *What tasks 0.1 and 0.2 changed*: cuts by epoch in place of zeroing, a chunk's second entry only after its header is durable, the flush table with targets, the barrier as the only sync, opening that writes back, cuts and runs a barrier before it reports, a held log's table entry kept, the fill synced before the header; the note's *The write-ahead log* brought in line. A second review of the corrected contract is task 0.3) Independent review of the contract, the bounds of C7 above all; corrections made there first, and in `openspec/design/VSR Distribution Protocol.md` (*The write-ahead log*, already brought in line with this proposal) where the review changes the contract
- [ ] 0.3 (the review is back: not ready; nine faults, four without any disk fault, several brought in by 0.2's corrections: a reused chunk can still chain truncated entries; the table and the floor claim `flushed` before it is durable; the window can refuse every append after a cut; a barrier in flight can raise `flushed` back over a cut; a cut where no chunk exists is undefined; one lost chunk header can put truncated entries in place of flushed ones; the write-back leaves chunk headers and records undurable; an opening erases the evidence of an unjudged tail; a stale record is seen in one case of four. The contract is still to be corrected for them, and reviewed again) Independent review of the contract as corrected in 0.2, since the corrections replaced the truncation and opening protocols; corrections made there first

## 1. The crate, its plan and its format
- [ ] 1.1 `crates/longshore_wal` (Apache headers, workspace lints, `publish = false`, not in the facade); `openspec/project.md`'s crate list
- [x] 1.2 (`src/sizes.rs`, `config.rs`, `geometry.rs`; `wal_units` `plan::*`: what the plan adds and every refusal but durable writes on macOS, which the tests' `sim` feature lifts; clippy with all features and with none) `WalSizes` with classes of logs, `WalConfig::plan` on top of `FileConfig::plan`, with typed refusals; durable writes refused on macOS
- [x] 1.3 (`src/format.rs`; a body fed in pieces in place of `Spans`, as the contract now has it; `wal_units` `format::*`: a sealed entry holds, a flipped bit in any byte does not, the sum is the next entry's parent) `Format`, `Spans`, and the default format `Plain` with `longshore_crc`
- [ ] 1.4 `Logs::new`, handles with generations, `on_completion`, `poll`, `next_event`, `usage`
- [ ] 1.5 Review of group 1

## 2. Writing
- [ ] 2.1 Creating a pool: the file reserved and written through, its header, flush table and record copies, syncs of file and directory; creating a log in a slot
- [ ] 2.2 Chunks: headers with epoch and `prev_end`, chains, quotas, the free list, `Full`; a chunk's second entry only after its header is durable
- [ ] 2.3 `append` and `append_sealed`: sealing, the chain check, block layout, a chunk's end and its dead space
- [ ] 2.4 Flushing: the barrier as the set's only sync, the flush table with `flushed` and targets, durable writes, `flushed` over out-of-order completions, the window, `Landed`
- [ ] 2.5 Records: two copies, the copy written, durable by the barrier, the floor, `set_record`
- [ ] 2.6 `read` with verification; each log's index
- [ ] 2.7 Failures: poisoning the set, `WalError`
- [ ] 2.8 Review of group 2

## 3. Opening, truncating, trimming
- [ ] 3.1 `open`: the pool's header, both copies of the flush table, the records, every chunk's header, each log's chain by epoch and sequence number, the walk with entries above the table's `flushed` written back, missing ops and the unjudged range, the cut and the opening barrier before any report
- [ ] 3.1b The walks side by side, as many as reads are planned, each in its own scan buffer; chunk headers read many in flight
- [ ] 3.2 `repair`, the walk going on from it, the hold ending with a cut; a held log's table entry kept
- [ ] 3.3 `Policy::Alone`
- [ ] 3.4 `truncate`: waiting for writes in flight, the cut record with its epoch and floor, the next entry in a new chunk
- [ ] 3.5 `trim` with the beginning's place, and chunks back to the pool; `reset` after an op the log never held; a stale record reported
- [ ] 3.5b `remove`: the record's mark, the epoch kept, chunks freed, the slot added to again; an identity refused twice
- [ ] 3.6 Review of group 3

## 4. Tests
- [ ] 4.1 The contract suite, generic over `IO: Io`, on `SimIo`, `PosixIo` (macOS and Linux) and `UringIo` (`wal_uring`, added to `scripts/test-linux.sh`); two sets on one backend among its checks
- [ ] 4.2 The model test on the simulated disk: several logs in one pool, seeded operations, failed syncs, torn writes, corrupt bits, power losses and process exits, W1 to W9 after every step and every reopening, replay by seed
- [ ] 4.3 The exploration (`model-checking`, *Log explored*), its part in `scripts/test-explore.sh`, run on macOS and in the Linux container, and its deliberate bugs, each found
- [ ] 4.4 Under the allocation guard: nothing allocated after build
- [ ] 4.5 (so far, `wal_props`: the pool's header, a chunk's header, a record and the flush table read back as written, and a block with any one bit flipped is not taken; arbitrary bytes parse without a panic; the plan against C2's table with one size put wrong at a time, which catches fourteen of fifteen faults planted in the plan, the fifteenth, a block size that is no power of two, being the unit test's. Still to come: a log's chain) Property tests (Hegel): the default format, the record and table codecs, the plan, chunk headers, a log's chain from random sets of chunk headers against a model of its history of cuts and trims
- [ ] 4.5b (so far, `wal_blocks`: the four block parsers, through the crate's hidden `raw` surface; 60 s clean on this Mac. Still to come: a log's chain and the walk) Fuzz targets in `fuzz/` for what opening parses from the disk, which is input the set does not control: the pool's header, a flush table copy, a record, a chunk's header, a log's chain from arbitrary chunk headers, and the walk over arbitrary bytes of a chunk; none may panic, read out of bounds or take an entry that does not verify
- [ ] 4.6 `tests/README.md`: every row of the contract's tables with its tests, and what no test reaches
- [ ] 4.7 Review of group 4

## 5. Measurement and documentation
- [ ] 5.1 A bench in `longshore-bench`, on this Mac and on a DGX Spark's NVMe: appends a second and latency (median, p99) by entry size, writes in flight, number of logs and chunk size; group syncs against durable writes; the cost of one sync against the number of logs it covers, and against a sync per log; opening time by pool size; results in `bench/results/`; defaults set from them
- [ ] 5.2 `docs/wal.md`: the API, sizing and classes, the format, the pool and its chunks, durability, what opening reports and what a user does with it, the policy for a log alone, what the log does not do
- [ ] 5.3 Review of group 5
