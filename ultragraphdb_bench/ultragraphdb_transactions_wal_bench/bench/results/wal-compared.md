# ultragraphdb_transactions_wal: one sync for all logs, a sync a log, durable writes, and opening

Measured on 2026-12-07 with `wal_bench` as fixed after the review of
`add-wal`'s group 5 (commits `3a6c7449`, `f7a2de33`): every entry's
latency from its append to its `Flushed` is counted, from before its
header is sealed; a second of warm-up is thrown away; bodies do not
compress; a log is trimmed through what it flushed once it holds more
than half its room; and every row prints how often an append was refused
by the window, by the quota or for a busy set, so a row that a limit of
the bench bounds says so. The rows are those of
`bench/spikes/wal/batch.sh` (parts `compare`, `opening` and
`compare-posix`), three seconds each, four seconds of rest before each,
**one run a row**. Raw lines: `wal-dgx-spark-compared.jsonl` and
`wal-macos-compared.jsonl`.

The flush percentiles of `wal_bench` here were taken one sample above the
nearest rank (the sample at position `count * p / 100` counting from
0); the bench now takes the nearest rank. With the thousands of
samples a row holds, each is at most one sample high.

These supersede the comparisons of `wal-first-measurements.md`, whose
bench bounded most rows by a window of 64 entries, measured one latency
a `Flushed` rather than one an entry, trimmed only after a log was full,
wrote zeros and had no warm-up.

## The machines

- **DGX Spark** (`donbot`): a Samsung MZALC4T0HBL1 4 TB NVMe under ext4,
  volatile write cache, no power-loss protection, `io_uring`. On its own
  the drive takes 13.1 GB/s in order and a sync costs it 1.0 to 1.1 ms
  (`wal-batch-size.md`).
- **This Mac**: an Apple-silicon laptop's internal SSD, the portable
  `kqueue` backend, which runs file operations one after another; a sync
  is `F_FULLFSYNC`, a flush of the drive's cache. Durable writes are
  refused on macOS.

## One sync for every log, a sync a log, and durable writes

Entries of 4 KiB. "One set": every log in one pool, one sync covering
all. "A set a log" (`--per-log`): each log in a pool of its own with its
own sync, the writes in flight shared out among the sets. "Durable
writes" (`--dsync`): one set, every write `O_DSYNC`, the barrier only
the table's writes. The window was 1,024 entries a log for sixteen logs
and 256 for a hundred, and no append of a one-set row was refused by it.

**DGX Spark**

| Logs | In flight | Sets | Appends/s | MB/s | Flush p50 | Flush p99 | Syncs/s | Entries a sync |
|---|---|---|---|---|---|---|---|---|
| 16 | 256 | one set | 623,282 | 2,553 | 3.12 ms | 4.66 ms | 565 | 1,104 |
| 16 | 256 | a set a log | 316,260 | 1,295 | 19.60 ms | 34.92 ms | 1,277 | 248 |
| 16 | 256 | one set, durable writes | 171,638 | 703 | 4.07 ms | 5.54 ms | 671 | 256 |
| 100 | 1,000 | one set | 737,423 | 3,021 | 7.35 ms | 10.81 ms | 248 | 2,974 |
| 100 | 1,000 | a set a log | 344,617 | 1,412 | 36.49 ms | 54.71 ms | 4,449 | 78 |
| 100 | 1,000 | one set, durable writes | 200,141 | 820 | 12.51 ms | 15.91 ms | 200 | 1,002 |

With durable writes "Syncs/s" counts barriers, which sync nothing. The
rows of a set a log were refused appends for a busy set: each of their
sets has the in-flight writes divided among them (16 each of sixteen,
10 each of a hundred), which is what that layout gives a log.

**This Mac**

| Logs | In flight | Sets | Appends/s | MB/s | Flush p50 | Flush p99 | Syncs/s | Entries a sync |
|---|---|---|---|---|---|---|---|---|
| 16 | 256 | one set | 14,522 | 59.5 | 63 ms | 95 ms | 28 | 519 |
| 16 | 256 | a set a log | 3,921 | 16.1 | 245 ms | 360 ms | 131 | 30 |
| 100 | 1,000 | one set | 16,286 | 66.7 | 875 ms | 1,901 ms | 2 | 9,811 |
| 100 | 1,000 | a set a log | 12,300 | 50.4 | 1,393 ms | 2,621 ms | 94 | 131 |

Both rows of a hundred logs on the Mac were refused appends by the
window, so they are bounded by it.

**One log, group syncs against durable writes (DGX Spark)**

| Entry | In flight | | Appends/s | MB/s | Flush p50 | Flush p99 | Syncs/s |
|---|---|---|---|---|---|---|---|
| 4 KiB | 16 | group syncs | 44,864 | 184 | 2.28 ms | 3.73 ms | 816 |
| 4 KiB | 16 | durable writes | 27,703 | 114 | 1.35 ms | 1.99 ms | 1,844 |
| 64 KiB | 16 | group syncs | 44,893 | 2,942 | 2.63 ms | 4.13 ms | 691 |
| 64 KiB | 16 | durable writes | 9,862 | 646 | 3.50 ms | 4.90 ms | 696 |

**One log on this Mac**

| Entry | In flight | Appends/s | MB/s | Flush p50 | Flush p99 |
|---|---|---|---|---|---|
| 4 KiB | 16 | 4,383 | 18.0 | 14.4 ms | 18.3 ms |
| 64 KiB | 16 | 1,424 | 93.3 | 18.4 ms | 1,011 ms |
| 1 MiB | 8 | 1,184 | 1,241 | 25.3 ms | 33.6 ms |

The p99 of the 64 KiB row is one of the drive's stalls; the bench's
author saw them on this Mac with either trimming policy.

What these rows show:

- **One sync for every log is ahead on both drives.** On the Spark it
  appends about twice as much as a set a log (623,282 against 316,260
  with sixteen logs, 737,423 against 344,617 with a hundred) and
  flushes 5.0 to 6.3 times sooner at the median. On the Mac sixteen
  logs append 3.7 times as much in a quarter of the time.
- **Group syncs append more than durable writes in every row**, by 1.6
  times with one log of 4 KiB entries and 3.6 to 4.6 times otherwise.
  Durable writes flush sooner in one case only: one log of small entries
  (1.35 ms against 2.28 ms), where a write is durable when it lands and
  no sync is waited for.
- **A window that binds costs, with sixteen logs and with one.** A
  first run of these rows had windows of 80 entries a log for sixteen
  logs, 64 for a hundred and 128 for one (the lines whose part is
  `compare-first`). Its one-set rows were refused by the window. With
  sixteen logs and with one they appended less: 364,573 a second with
  sixteen logs against 623,282 with a window of 1,024, and 41,941 with
  one log against 44,864. With a hundred logs they did not: the window
  of 64 appended 776,757 a second, more than the 737,423 of the window
  of 256, one run each, so these rows do not show what a window that
  binds costs a hundred logs. With the larger windows nothing was
  refused, and what each of sixteen logs had appended and not flushed
  at the end was some 165 entries, two to three syncs' worth.

## Opening

Each row closed its pool cleanly at the end and opened it again; the
pool held what its logs held at the close, about half their room. The
time is from `open` to `Ready`.

| Logs | Entry | Walked at once | Entries held | Bytes held | Opening | Entries a second |
|---|---|---|---|---|---|---|
| 1 | 4 KiB | 1 | 384 | 1.6 MB | 79 ms | 4,850 |
| 1 | 4 KiB | 1 | 1,792 | 7.3 MB | 361 ms | 4,970 |
| 1 | 4 KiB | 1 | 7,296 | 29.9 MB | 1,462 ms | 4,990 |
| 1 | 4 KiB | 1 | 9,856 | 40.4 MB | 1,974 ms | 4,990 |
| 1 | 64 KiB | 1 | 236 | 15.5 MB | 49 ms | 4,790 |
| 1 | 64 KiB | 1 | 1,528 | 100 MB | 308 ms | 4,960 |
| 1 | 64 KiB | 1 | 1,768 | 116 MB | 356 ms | 4,970 |
| 1 | 1 MiB | 1 | 77 | 81 MB | 19 ms | 4,030 |
| 1 | 1 MiB | 1 | 372 | 390 MB | 89 ms | 4,170 |
| 16 | 4 KiB | 4 | 97,131 | 398 MB | 4,873 ms | 19,930 |
| 16 | 4 KiB | 16 | 108,361 | 444 MB | 340 ms | 318,520 |
| 100 | 4 KiB | 4 | 157,062 | 643 MB | 7,867 ms | 19,960 |

- **One log is walked at some 5,000 entries a second, whatever their
  size up to 1 MiB**: about 200 µs an entry, one read after another.
  Its bytes a second are the entry's size times that: 20 MB/s at 4 KiB,
  4.4 GB/s at 1 MiB.
- **Logs walked at once add up**: four at once give some 20,000 entries a
  second, four times one, with sixteen logs and with a hundred.
- **Sixteen at once gave 318,520 entries a second, sixteen times what
  four gave rather than four times.** One run; it is not explained, and
  is to be measured again before anything rests on it.
- The walk reads one entry at a time and waits for it. A walk that kept
  several reads of one log in flight is what the single-log rows ask
  for; it is not built.

## What these rows do not settle

- One run a row, three seconds each, on two drives, both without
  power-loss protection.
- The bench appends entries round the logs evenly; a load that favours
  some logs is not measured.
- Sustained writing past the drive's fast cache is not measured.
