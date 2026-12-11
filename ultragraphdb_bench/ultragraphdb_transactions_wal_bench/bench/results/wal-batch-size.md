# ultragraphdb_transactions_wal: how much a sync should cover

Measured on 2026-12-07 on `donbot`, a DGX Spark (20 cores, Ubuntu 24.04,
kernel 7.0.0-1019-nvidia), its Samsung MZALC4T0HBL1 4 TB NVMe under ext4,
the machine otherwise idle. The drive has a volatile write cache
(`write_cache` reads `write back`) and no power-loss protection, so a
sync is a flush of that cache.

`file_bench` is the tree's at `438644ac`, `wal_bench` the one of
`f7a2de33` (`--batch`), both built for AArch64 in the rust:1-bookworm
container. The rows are those of `bench/spikes/wal/batch.sh`: three
seconds each, after a second of warm-up for the log's, with four to six
seconds of rest before each, **one run a row**. The raw lines are in
`wal-dgx-spark-batch.jsonl`. Both programs write bytes that do not
compress. GB and MB are powers of ten, MiB of two.

The flush percentiles of `wal_bench` here were taken one sample above the
nearest rank (the sample at position `count * p / 100` counting from
0); the bench now takes the nearest rank. With the thousands of
samples a row holds, each is at most one sample high.

## The drive by itself

`file_bench --api raw --direct`: writes submitted to `io_uring` directly,
in order, over a file written once before.

| Write | In flight | A sync | GB/s | Syncs/s | MiB a sync | Sync p50 | Sync p99 |
|---|---|---|---|---|---|---|---|
| 1 MiB | 16 | none but the last | 13.10 | – | – | – | – |
| 1 MiB | 64 | none but the last | 13.08 | – | – | – | – |
| 4 KiB | 1 | as soon as the last is done | 0.007 | 800 | 0.009 | 1.11 ms | 2.42 ms |
| 4 KiB | 16 | as soon as the last is done | 0.112 | 864 | 0.12 | 1.02 ms | 2.29 ms |
| 4 KiB | 64 | as soon as the last is done | 0.369 | 863 | 0.41 | 1.02 ms | 2.23 ms |
| 64 KiB | 16 | as soon as the last is done | 1.78 | 815 | 2.1 | 1.08 ms | 2.49 ms |
| 1 MiB | 8 | as soon as the last is done | 4.84 | 426 | 10.8 | 2.36 ms | 3.41 ms |
| 1 MiB | 32 | as soon as the last is done | 6.80 | 176 | 36.8 | 5.50 ms | 12.85 ms |
| 1 MiB | 16 | every 64 writes | 9.71 | 143 | 64.6 | 3.28 ms | 4.85 ms |
| 1 MiB | 16 | every 256 writes | 12.04 | 45 | 255 | 3.28 ms | 4.72 ms |
| 1 MiB | 16 | every 1,024 writes | 12.85 | 12 | 1,022 | 3.47 ms | 4.59 ms |

Two figures bound a log on this drive: **13.1 GB/s** written in order
with no sync, and a sync of **1.0 to 1.1 ms** with nothing else in
flight, some 860 a second. A sync asked while large writes are in flight
takes longer: 2.4 ms with eight writes of 1 MiB in flight, 5.5 ms with
thirty-two.

## The log, a sync for a batch of a chosen size

One log, `wal_bench --batch N`: N entries appended, one barrier when all
have landed, the next batch when it is done. As many entries are in
flight as the batch has, up to 256 of 4 KiB, 64 of 64 KiB and 32 of 1 MiB
but where a row says otherwise. "Flush" is the time from an
append to its `Flushed`, for every entry. No row was refused an append by
the window or by the quota.

| A sync covers | Entry | Entries a sync | GB/s | Appends/s | Syncs/s | Flush p50 | Flush p99 |
|---|---|---|---|---|---|---|---|
| 64 KiB | 4 KiB | 16 | 0.042 | 10,161 | 635 | 1.48 ms | 2.63 ms |
| 256 KiB | 4 KiB | 64 | 0.169 | 41,188 | 644 | 1.39 ms | 2.77 ms |
| 256 KiB | 64 KiB | 4 | 0.155 | 2,361 | 590 | 1.64 ms | 2.88 ms |
| 1 MiB | 4 KiB | 256 | 0.596 | 145,564 | 569 | 1.67 ms | 2.72 ms |
| 1 MiB | 64 KiB | 16 | 0.655 | 9,997 | 625 | 1.50 ms | 2.68 ms |
| 4 MiB | 4 KiB | 1,024 | 1.58 | 386,092 | 377 | 2.11 ms | 3.58 ms |
| 4 MiB | 64 KiB | 64 | 2.39 | 36,456 | 570 | 1.58 ms | 2.69 ms |
| 4 MiB | 1 MiB | 4 | 2.12 | 2,021 | 505 | 1.87 ms | 3.29 ms |
| 16 MiB | 64 KiB | 256 | 5.50 | 83,899 | 328 | 2.43 ms | 4.30 ms |
| 16 MiB | 1 MiB | 16 | 5.01 | 4,777 | 299 | 2.93 ms | 5.12 ms |
| 64 MiB | 64 KiB | 1,024 | 9.91 | 151,234 | 148 | 4.25 ms | 10.87 ms |
| 64 MiB | 1 MiB | 64 | 8.69 | 8,289 | 130 | 6.33 ms | 14.09 ms |
| 256 MiB | 64 KiB | 4,096 | 12.09 | 184,421 | 45 | 11.85 ms | 27.12 ms |
| 256 MiB | 1 MiB | 256 | 11.72 | 11,173 | 44 | 13.87 ms | 29.07 ms |
| 256 MiB | 1 MiB | 256, 64 in flight | 11.08 | 10,567 | 41 | 16.74 ms | 30.81 ms |
| 1 GiB | 1 MiB | 1,024 | 12.59 | 12,006 | 12 | 47.29 ms | 89.49 ms |

The rows of entries of 64 KiB and more follow one rule within a fifth:

    bytes a second = batch / (1.55 ms + batch / 13.1 GB/s)

1.55 ms is what a barrier costs the log beside its entries: a block of
the table written, then the sync. So a batch of **19 MiB**, the drive's
rate times that cost, gives half of what the drive takes, four times it
some three quarters, and sixteen times it nine tenths:

| A sync covers | Of the drive's 13.1 GB/s | Flush p50 |
|---|---|---|
| 1 MiB | 5% | 1.5 ms |
| 4 MiB | 12 to 18% | 1.6 to 2.1 ms |
| 16 MiB | 38 to 42% | 2.4 to 2.9 ms |
| 64 MiB | 66 to 76% | 4.3 to 6.3 ms |
| 256 MiB | 85 to 92% | 12 to 17 ms |
| 1 GiB | 96% | 47 ms |

Below 1 MiB a sync the median stays at one barrier, 1.4 to 1.7 ms, and
the bytes a second are the batch times some 600. With entries of 4 KiB
the entries cost too: 1.58 GB/s at 4 MiB a sync where entries of 64 KiB
give 2.39.

## The log at its own pace

No `--batch`: a barrier starts as soon as the last is done and covers
what landed meanwhile, which is how a set runs. The window was four
times what is in flight for one log. **Every row but the first and the
eighth was refused appends by the window**, so their rates are what that
window allowed, not the most the log does.

| Logs | Entry | In flight | GB/s | Appends/s | MiB a sync | Syncs/s | Flush p50 | Flush p99 |
|---|---|---|---|---|---|---|---|---|
| 1 | 4 KiB | 1 | 0.011 | 2,737 | 0.013 | 814 | 2.29 ms | 3.71 ms |
| 1 | 4 KiB | 16 | 0.160 | 39,003 | 0.21 | 714 | 2.59 ms | 4.49 ms |
| 1 | 4 KiB | 64 | 0.442 | 107,776 | 0.62 | 678 | 2.77 ms | 4.30 ms |
| 1 | 4 KiB | 256 | 1.30 | 318,446 | 2.0 | 608 | 3.09 ms | 4.99 ms |
| 1 | 64 KiB | 16 | 1.32 | 20,203 | 2.0 | 631 | 3.00 ms | 4.55 ms |
| 1 | 64 KiB | 64 | 4.08 | 62,244 | 7.8 | 500 | 3.77 ms | 5.98 ms |
| 1 | 64 KiB | 256 | 6.73 | 102,700 | 28.9 | 222 | 8.51 ms | 16.61 ms |
| 1 | 1 MiB | 8 | 6.82 | 6,503 | 19.3 | 337 | 5.76 ms | 12.57 ms |
| 1 | 1 MiB | 32 | 8.13 | 7,752 | 55.2 | 140 | 13.67 ms | 25.21 ms |
| 16 | 4 KiB | 256 | 1.30 | 316,801 | 2.0 | 619 | 2.99 ms | 4.37 ms |
| 16 | 4 KiB | 1,024 | 2.98 | 727,120 | 7.6 | 372 | 4.84 ms | 7.20 ms |
| 16 | 64 KiB | 256 | 6.87 | 104,860 | 28.3 | 232 | 8.26 ms | 15.71 ms |
| 16 | 1 MiB | 64 | 8.83 | 8,418 | 109 | 77 | 25.19 ms | 40.89 ms |
| 100 | 4 KiB | 2,048 | 2.46 | 599,453 | 12.1 | 194 | 9.68 ms | 13.65 ms |

At its own pace the log is flushed later than a batch of the same size:
3.77 ms at 7.8 MiB a sync and 8.5 ms at 29 MiB, where batches of 16 MiB
and of 64 MiB are flushed in 2.4 and 4.3 ms. Two things are at work, and
these rows do not tell them apart: an entry that lands while a sync is
in flight waits for the next one, and a sync asked while writes are in
flight takes the drive longer (above). The most appends a second seen
are 727,120, of sixteen logs.

## Entries the size of a database's rounds

UltraGraphDB logs one frame a round, 256 bytes to 1 MiB, and 256 KiB at
most on a drive with power-loss protection; each partition has a log.
These rows have entries of those two bounds. `wal_bench --batch` takes
two entries at least, so one entry a sync has no row: the barriers a
second of the rows of two are what it would give at most.

| Logs | Entry | A sync covers | Entries/s | GB/s | Syncs/s | Flush p50 | Flush p99 |
|---|---|---|---|---|---|---|---|
| 1 | 1 MiB | 2 entries, exactly | 1,307 | 1.37 | 654 | 1.35 ms | 2.60 ms |
| 1 | 1 MiB | 3.9, one write in flight | 2,742 | 2.88 | 708 | 2.62 ms | 4.13 ms |
| 16 | 1 MiB | 36, one write in flight a log | 7,763 | 8.14 | 215 | 9.05 ms | 17.60 ms |
| 64 | 1 MiB | 132, one write in flight a log | 9,286 | 9.74 | 70 | 28.82 ms | 43.53 ms |
| 1 | 256 KiB | 2 entries, exactly | 1,191 | 0.31 | 595 | 1.70 ms | 2.79 ms |
| 1 | 256 KiB | 4 entries, exactly | 2,450 | 0.64 | 613 | 1.54 ms | 2.65 ms |
| 1 | 256 KiB | 16 entries, exactly | 8,360 | 2.19 | 522 | 1.83 ms | 3.06 ms |
| 1 | 256 KiB | 64 entries, exactly | 19,226 | 5.04 | 300 | 3.08 ms | 4.38 ms |
| 1 | 256 KiB | 3.7, one write in flight | 2,966 | 0.78 | 796 | 2.30 ms | 4.16 ms |
| 16 | 256 KiB | 60, one write in flight a log | 23,002 | 6.03 | 383 | 4.80 ms | 7.89 ms |
| 64 | 256 KiB | 157, one write in flight a log | 32,450 | 8.51 | 207 | 9.11 ms | 18.51 ms |

"One write in flight a log" is the next entry appended when the last has
landed, not when it is flushed, so several of a log are covered by one
sync.

## Opening

Each row opened its pool again after a clean close. One log of 4 KiB
entries was read at some 5,000 entries a second (4,942 in 0.99 s), as
`wal-compared.md` finds; sixteen such logs, four walked at once, at some
20,000 (45,339 in 2.27 s), still some 1,250 a log. One log of 64 KiB
entries was read at some 5,000 (8,192 in 1.64 s, 0.33 GB/s), one of
1 MiB entries at 3,500 (4,096 in 1.18 s, 3.6 GB/s). The walk reads an
entry at a time, so small entries open slowly.

## What this says, and what it does not

- What a sync covers does not decide what survives a power loss: an
  entry is reported `Flushed` only when its barrier is done, at every
  size. A larger batch means more appended and not yet flushed, which is
  lost and was promised to no one, and a longer wait for `Flushed`.
- On this drive a sync is worth 16 to 64 MiB: two fifths to three
  quarters of what the drive takes, flushed in 2.4 to 6.3 ms at the
  median. Past 256 MiB nothing is gained but latency.
- The size follows the drive: the batch that gives half the drive's rate
  is the rate times a barrier's cost. A drive whose flush costs a tenth
  needs a tenth of the batch; none was measured.
- One run a row, three seconds each, on one drive; the drive is slower
  for a while after heavy writing, which the rest before each row is
  for. The own-pace rows are bounded by the window chosen.
