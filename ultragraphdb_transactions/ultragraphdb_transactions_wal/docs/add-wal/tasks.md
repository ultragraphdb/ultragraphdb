Each group ends with a review of its own diff; its findings are fixed before
the next group starts. The no-mistakes gate runs once, at the end of the
change.

## 0. The contract
- [x] 0.1 (C1 to C13 completed against `longshore_file` as built; state tables of the set, a log slot, a chunk and an index entry; the outcome table; the bounds table; ten corrections, listed in the design) `design.md`: state tables of a set, a log, a chunk and an operation; the table of every `Files` outcome against what the set does; an answer for every bound that can be reached, completing C1 to C13 and W1 to W9
- [x] 0.2 (independent review: not ready; ten faults and eleven gaps, each met in the design's *What tasks 0.1 and 0.2 changed*: cuts by epoch in place of zeroing, a chunk's second entry only after its header is durable, the flush table with targets, the barrier as the only sync, opening that writes back, cuts and runs a barrier before it reports, a held log's table entry kept, the fill synced before the header; the note's *The write-ahead log* brought in line. A second review of the corrected contract is task 0.3) Independent review of the contract, the bounds of C7 above all; corrections made there first, and in `openspec/design/VSR Distribution Protocol.md` (*The write-ahead log*, already brought in line with this proposal) where the review changes the contract
- [x] 0.3 (the review came back not ready: nine faults, four without any disk fault, several brought in by 0.2's corrections, and seven gaps. Their common cause was a log's extent put together at a restart from chunk headers, a record and a table written at different moments. The contract was reworked around one rule, the table as the authority on every log's extent: one entry a log, in one block, holding its beginning, its chain and its two ends with their checksums; no chunk headers, epochs or floors; a restart reads only what the table names. Every finding is listed in the design's *What the reviews changed*) Independent review of the contract as corrected in 0.2, since the corrections replaced the truncation and opening protocols; corrections made there first
- [x] 0.4 (the third review: no fault on the main path without a fault of the disk; three faults at the edges without one (a half-made pool opening, a record lost across `remove` and `add`, a truncation taking effect under a barrier), six with one (a hold lost when its block is rewritten, a held log writing into another's chunk, both copies of a block under one misdirected write, repairs trusted as durable, the lone policy cutting on one flipped read), thirteen gaps. Each is met in the design's *What the reviews changed*; what was built so far follows the reworked layout) Independent review of the contract as reworked in 0.3; corrections made there first, and in `openspec/design/VSR Distribution Protocol.md` (*The write-ahead log*); what is built (the plan, the block codecs, creating a pool, their property tests and fuzz target) brought in line
- [x] 0.5 (no fault without a fault of the disk remained; four narrow ones with one, around repairs and hold marks, and the byte layouts, each met in the design: the mark `repairing`, a claim in doubt by its reason, opening confirming and clearing, *Layouts*) The third review's reviewer checks its corrections, and the parts they changed, once more

## 1. The crate, its plan and its format
- [ ] 1.1 `crates/longshore_wal` (Apache headers, workspace lints, `publish = false`, not in the facade); `openspec/project.md`'s crate list
- [x] 1.2 (`src/sizes.rs`, `config.rs`, `geometry.rs`; `wal_units` `plan::*`: what the plan adds and every refusal but durable writes on macOS, which the tests' `sim` feature lifts; clippy with all features and with none) `WalSizes` with classes of logs, `WalConfig::plan` on top of `FileConfig::plan`, with typed refusals; durable writes refused on macOS
- [x] 1.3 (`src/format.rs`; a body fed in pieces in place of `Spans`, as the contract now has it; `wal_units` `format::*`: a sealed entry holds, a flipped bit in any byte does not, the sum is the next entry's parent) `Format`, `Spans`, and the default format `Plain` with `longshore_crc`
- [ ] 1.4 `Logs::new`, handles with generations, `on_completion`, `poll`, `next_event`, `usage`
- [ ] 1.5 Review of group 1

## 2. Writing
- [x] 2.1 (`make.rs`, `ops.rs` `add`; `wal_units` `create::*`, `change::a_log_is_removed_and_its_slot_and_identity_taken_again`) Creating a pool: the file reserved and written through, its header, both copies of every table block and record, syncs of file and directory; adding a log to a slot
- [x] 2.2 (`chunks.rs`, `state.rs`; `log::a_log_at_its_quota_is_full_until_it_trims`) Chunks: chains with `used`, quotas, the free list, `Full`; a dropped chunk free only when its barrier has completed
- [x] 2.3 (`append.rs`; `log::entries_are_appended_in_a_chain_*`, `a_sealed_entry_is_taken_only_in_the_chain`, `spans_that_are_no_entry_are_refused`) `append` and `append_sealed`: sealing, the chain check, block layout, a chunk's end and its dead space
- [x] 2.4 (`barrier.rs`; barriers start in `poll`, so one takes a turn's completions; `log::one_sync_covers_every_log`, `an_append_is_refused_beyond_the_window_*`, `change::a_barrier_raises_nothing_for_a_log_truncated_under_it`; durable writes are built and not yet tested) Flushing: the barrier as the set's only sync, the table blocks that changed and then the sync, entries with `flushed`, target, checksums and places, durable writes, `flushed` over out-of-order completions, a log changed under a barrier, confirming, the window, `Landed`
- [x] 2.5 (`area.rs`; `change::a_record_is_durable_by_a_barrier_and_reads_back`) Records: two copies, the copy written, `born`, durable by the barrier, `set_record`
- [x] 2.6 (`read.rs`; `change::an_entry_reads_back_verified_and_a_flipped_bit_is_reported`) `read` with verification; each log's index
- [x] 2.7 (`route.rs` `poison`, `close`; `change::a_failed_sync_poisons_every_log`, `a_close_completes_what_is_in_flight_and_then_reports`) Failures: poisoning the set, `WalError`
- [ ] 2.8 Review of group 2

## 3. Opening, truncating, trimming
- [ ] 3.1 `open`: the pool's header, both copies of every table block and record, each log's chain from its entry, the walk to `flushed` and from there to the target, missing ops and the unjudged range, a block read from one copy, a chunk named twice, what was read written again and synced before any report
- [ ] 3.1b The walks side by side, as many as reads are planned, each in its own scan buffer
- [ ] 3.2 `repair` at the place the table names, refused when it cannot be the lost entry, the walk going on from it, the hold ending at the target; a held log's table entry not written
- [ ] 3.3 `Policy::Alone`
- [x] 3.4 (`ops.rs`; `change::a_truncated_log_ends_there_*`, `a_truncation_waits_for_the_logs_writes_in_flight`; across a restart with task 3.1) `truncate`: appends refused, writes in flight waited for, the entry's ends lowered, chunks dropped, appends again at the new end once its barrier has completed
- [ ] 3.5 `trim` with the beginning's place, and chunks back to the pool; `reset` after an op the log never held; a record copy that does not verify reported
- [ ] 3.5b `remove`: the entry holding no log, chunks freed, the slot added to again with a `born` of its own; an identity refused twice; `close` with work in flight
- [ ] 3.6 Review of group 3

## 4. Tests
- [ ] 4.1 The contract suite, generic over `IO: Io`, on `SimIo`, `PosixIo` (macOS and Linux) and `UringIo` (`wal_uring`, added to `scripts/test-linux.sh`); two sets on one backend among its checks
- [ ] 4.2 The model test on the simulated disk: several logs in one pool, seeded operations (truncations followed by the same entries appended again among them), failed syncs, torn writes, corrupt bits, power losses and process exits, and a campaign of silent faults (writes lost, torn and misdirected and reported done), W1 to W12 after every step and every reopening, replay by seed
- [ ] 4.3 The exploration (`model-checking`, *Log explored*), its part in `scripts/test-explore.sh`, run on macOS and in the Linux container, and its deliberate bugs, each found
- [ ] 4.4 Under the allocation guard: nothing allocated after build
- [ ] 4.5 (so far, `wal_props`: the pool's header, a chunk's header, a record and the flush table of the superseded contract read back as written, and a block with any one bit flipped is not taken; arbitrary bytes parse without a panic; the plan against C2's table with one size put wrong at a time, which catches fourteen of fifteen faults planted in the plan, the fifteenth, a block size that is no power of two, being the unit test's. Still to come: a log's chain) Property tests (Hegel): the default format, the record and table block codecs, the plan, and a log's walk over random disks against a model of its history of appends, truncations and trims
- [ ] 4.5b (so far, `wal_blocks`: the four block parsers, through the crate's hidden `raw` surface; 60 s clean on this Mac. Still to come: a log's chain and the walk) Fuzz targets in `fuzz/` for what opening parses from the disk, which is input the set does not control: the pool's header, a table block, a record, a log's chain from an arbitrary table entry, and the walk over arbitrary bytes of a chunk; none may panic, read out of bounds or take an entry that does not verify
- [ ] 4.6 `tests/README.md`: every row of the contract's tables with its tests, and what no test reaches
- [ ] 4.7 Review of group 4

## 5. Measurement and documentation
- [ ] 5.1 A bench in `longshore-bench`, on this Mac and on a DGX Spark's NVMe: appends a second and latency (median, p99) by entry size, writes in flight, number of logs and chunk size; group syncs against durable writes; the cost of one sync against the number of logs it covers, and against a sync per log; opening time by pool size; results in `bench/results/`; defaults set from them
- [ ] 5.2 `docs/wal.md`: the API, sizing and classes, the format, the pool and its chunks, durability, what opening reports and what a user does with it, the policy for a log alone, what the log does not do
- [ ] 5.3 Review of group 5
