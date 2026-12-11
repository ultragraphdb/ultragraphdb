# ultragraphdb_transactions_wal: appends, flushes and opening

> **Superseded.** The review of `add-wal`'s group 5 found that the bench
> these rows came from bounded most of them by a window of 64 entries,
> took one latency a `Flushed` rather than one an entry and started its
> clock after sealing, trimmed a log only once it was full, wrote zeros,
> had no warm-up, and ran the Mac's 1 MiB row with 16 MiB chunks and its
> sixteen-log row disturbed. Its ratios, its rule of sixteen times what
> a log has in flight, and its opening rates are not established by
> them. The comparisons are measured again with the fixed bench in
> `wal-compared.md`, and how much a sync should cover in
> `wal-batch-size.md`. The rows below are kept as they were measured.

Measured with `longshore-bench`'s `wal_bench` (task 5.1 of `add-wal`),
one thread, three seconds a row: on this Mac and in its Linux container
on 2026-12-04 and 2026-12-05, one run a row, and on a DGX Spark's NVMe
on 2026-12-07. The raw lines are in `wal-macos-apple-silicon.jsonl`,
`wal-linux-container-uring.jsonl` and `wal-dgx-spark-nvme.jsonl`.

Each row appends entries of one size round the logs, as many in flight as
the column says, and trims a log through what it has flushed when it is
at its quota of four chunks of 1 MiB. "Sets" is 1 when every log is in
one pool and shares one sync, and the number of logs when each log has a
set and a pool, and so a sync, of its own (`--per-log`): what one sync for
every log is compared with. "Flush" is the time from an append to its
`Flushed`. "Opening" is the time to open the pool again after the run,
closed cleanly.

## This Mac: an Apple-silicon laptop's internal SSD, `kqueue` backend

A sync here is `F_FULLFSYNC`, which flushes the drive's cache: some 6 to
7 ms. The portable backend runs file operations one after another, so a
barrier's sync waits behind the entry writes submitted before it.

| Logs | Sets | Entry | In flight | Durable writes | Appends/s | MB/s | Flush p50 | Flush p99 | Barriers/s | Entries a barrier | Opening |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 1 | 4 KiB | 1 | no | 322 | 1.3 | 12.19 ms | 15.87 ms | 161 | 2.0 | 41.5 ms |
| 1 | 1 | 4 KiB | 16 | no | 4,324 | 17.7 | 13.56 ms | 16.80 ms | 143 | 30.2 | 23.5 ms |
| 1 | 1 | 64 KiB | 16 | no | 1,781 | 116.7 | 13.94 ms | 18.62 ms | 139 | 12.8 | 9.6 ms |
| 1 | 1 | 1 MiB | 8 | no | 990 | 1038.0 | 18.86 ms | 25.05 ms | 98 | 10.1 | 25.5 ms |
| 16 | 1 | 4 KiB | 64 | no | 3,750 | 15.4 | 25.76 ms | 468.84 ms | 29 | 127.5 | 489.0 ms |
| 16 | 16 | 4 KiB | 64 | no | 1,281 | 5.2 | 199.68 ms | 205.19 ms | 163 | 7.9 | 387.9 ms |
| 100 | 1 | 4 KiB | 200 | no | 8,302 | 34.0 | 76.84 ms | 89.34 ms | 21 | 396.8 | 786.5 ms |
| 100 | 100 | 4 KiB | 200 | no | 1,220 | 5.0 | 652.96 ms | 2407.77 ms | 188 | 6.5 | 895.8 ms |

With one sync for every log, 100 logs append 8,302 entries a second
against 1,220 with a sync a log, and an entry is flushed in
77 ms at the median against 653 ms; with 16 logs, 3,750 against
1,281. A barrier covers 397 entries of 100 logs where a sync a
log covers 6.5. This is the drive the design's argument is about: one
on which a flush costs milliseconds.

## Linux in a container on the same Mac: `io_uring`, a virtual disk

The rust:1-bookworm image under OrbStack. The disk is the virtual
machine's: a sync costs a fraction of a millisecond and does not reach a
drive's cache flush, so these rows show the `io_uring` path working, not
a drive.

| Logs | Sets | Entry | In flight | Durable writes | Appends/s | MB/s | Flush p50 | Flush p99 | Barriers/s | Entries a barrier | Opening |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 1 | 4 KiB | 16 | no | 23,381 | 95.8 | 1.59 ms | 7.18 ms | 738 | 31.7 | 8.1 ms |
| 1 | 1 | 4 KiB | 16 | yes | 695 | 2.8 | 46.79 ms | 60.49 ms | 44 | 15.8 | 5.9 ms |
| 1 | 1 | 64 KiB | 16 | no | 10,885 | 713.4 | 2.41 ms | 3.79 ms | 689 | 15.8 | 1.5 ms |
| 16 | 1 | 4 KiB | 64 | no | 57,167 | 234.2 | 4.83 ms | 12.73 ms | 246 | 232.4 | 17.5 ms |
| 16 | 16 | 4 KiB | 64 | no | 83,577 | 342.3 | 8.77 ms | 28.56 ms | 2670 | 31.3 | 19.3 ms |
| 100 | 1 | 4 KiB | 200 | no | 59,733 | 244.7 | 16.24 ms | 30.40 ms | 80 | 746.7 | 5.6 ms |
| 100 | 1 | 4 KiB | 200 | yes | 451 | 1.8 | 1210.66 ms | 1422.37 ms | 2 | 225.3 | 318.5 ms |

Here a sync a log is faster than one for all with 16 logs: the virtual
disk takes sixteen cheap syncs side by side, and one barrier of sixteen
logs waits for more writes. That is the opposite of the Mac's drive, and
is why the default is to be chosen on a real drive. Durable writes
(`O_DSYNC`) are far slower on this disk. The row of 100 sets did not run:
a hundred sets ask for more operations than one ring takes
(`io_uring_setup` refused 65,536 entries).

## A DGX Spark's NVMe: `io_uring` on a real drive

`donbot`, 2026-12-07: a DGX Spark (20 cores, Ubuntu 24.04, kernel
7.0.0-1019-nvidia), its Samsung MZALC4T0HBL1 4 TB NVMe under ext4, the
machine otherwise idle. The bench was built in the container (AArch64,
glibc) from commit `1131e9a7`, run from a directory of its own and that
directory removed afterwards. Three passes, 62 runs in all, three seconds
each; the raw lines, each with its pass, are in
`wal-dgx-spark-nvme.jsonl`.

A sync on this drive takes 1.2 to 1.4 ms. The drive is slower for a
while after a row that wrote much: in the first pass the rows after the
durable writes ran at half their speed, and a row run straight after
another pass did too. So the rows that matter were run again, three
times in turn (the second pass) and with six seconds' rest before each
(the third). Where a row has several runs the table gives the median and
the range; the low ends of the ranges are those runs.

| Logs | Sets | Entry | In flight | Durable writes | Runs | Appends/s | Range | MB/s | Flush p50 | Flush p99 | Barriers/s | Entries a barrier |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 1 | 1 | 4 KiB | 1 | no | 1 | 2,978 | – | 12.2 | 1.85 ms | 2.75 ms | 814 | 3.7 |
| 1 | 1 | 4 KiB | 16 | no | 4 | 22,226 | 11,883 to 22,763 | 91.0 | 2.40 ms | 4.33 ms | 722 | 30.8 |
| 1 | 1 | 4 KiB | 16 | yes | 4 | 25,440 | 15,174 to 25,585 | 104.2 | 1.34 ms | 2.58 ms | 1,722 | 14.8 |
| 1 | 1 | 64 KiB | 16 | no | 5 | 10,027 | 9,776 to 10,843 | 657.1 | 2.60 ms | 4.54 ms | 670 | 14.9 |
| 1 | 1 | 64 KiB | 16 | yes | 1 | 7,728 | – | 506.4 | 2.80 ms | 4.30 ms | 759 | 10.2 |
| 1 | 1 | 1 MiB | 8 | no | 2 | 712 | 708 to 716 | 746.6 | 2.87 ms | 4.69 ms | 712 | 1.0 |
| 16 | 1 | 4 KiB | 64 | no | 5 | 320,712 | 309,942 to 331,413 | 1,313.6 | 1.45 ms | 3.67 ms | 782 | 410.1 |
| 16 | 16 | 4 KiB | 64 | no | 4 | 52,800 | 47,808 to 54,357 | 216.2 | 19.01 ms | 29.94 ms | 1,652 | 32.0 |
| 16 | 1 | 4 KiB | 64 | yes | 4 | 87,852 | 79,232 to 97,128 | 359.9 | 1.55 ms | 2.72 ms | 1,401 | 62.7 |
| 100 | 1 | 4 KiB | 200 | no | 1 | 562,049 | – | 2,302.2 | 1.77 ms | 2.94 ms | 654 | 859.0 |
| 100 | 1 | 4 KiB | 200 | yes | 1 | 174,807 | – | 716.0 | 2.60 ms | 3.68 ms | 881 | 198.3 |

Every row here has chunks of 1 MiB and a quota of four, as on the Mac.
The row of a hundred sets did not run, as in the container: a hundred
sets ask for more operations than one ring takes.

**One sync for every log.** Sixteen logs in one pool append 320,712
entries a second, and each is flushed in 1.45 ms at the median; with a
set and a sync a log, 52,800 and 19 ms. A barrier covers 410 entries of
sixteen logs where a sync a log covers 32. A hundred logs append 562,049
entries a second, 2.3 GB/s, flushed in 1.77 ms: the barrier rate stays
at the drive's, some 650 to 800 a second, and each barrier carries more.
What the Mac showed on a drive whose flush costs milliseconds holds on
one whose flush costs a millisecond.

**Group syncs against durable writes.** With one log the two are close:
durable writes are a little ahead at 4 KiB (25,440 against 22,226, and
1.34 ms against 2.40 ms) and behind at 64 KiB (7,728 against 10,027).
With many logs group syncs are far ahead: 320,712 against 87,852 with
sixteen, 562,049 against 174,807 with a hundred. Group syncs stay the
default; a set of one log of small entries is where durable writes may
be worth a try.

### By the room a log has

The same rows with other chunk sizes, the quota at four but where a row
says otherwise, from the third pass. "Room" is the quota in bytes: what
a log may hold before it must trim.

| Logs | Entry | In flight | Chunk | Quota | Room a log | Appends/s | MB/s | Flush p50 | Entries a barrier |
|---|---|---|---|---|---|---|---|---|---|
| 1 | 64 KiB | 16 | 256 KiB | 4 | 1 MiB | 3,429 | 224.7 | 1.67 ms | 5.3 |
| 1 | 64 KiB | 16 | 1 MiB | 4 | 4 MiB | 9,776 | 640.7 | 2.92 ms | 15.5 |
| 1 | 64 KiB | 16 | 4 MiB | 4 | 16 MiB | 20,293 | 1,329.9 | 2.47 ms | 28.0 |
| 1 | 64 KiB | 16 | 16 MiB | 4 | 64 MiB | 21,824 | 1,430.3 | 2.50 ms | 30.8 |
| 1 | 64 KiB | 16 | 1 MiB | 64 | 64 MiB | 20,965 | 1,374.0 | 2.56 ms | 31.0 |
| 1 | 64 KiB | 16 | 64 MiB | 4 | 256 MiB | 22,512 | 1,475.3 | 2.55 ms | 31.5 |
| 1 | 64 KiB | 16 | 1 MiB | 256 | 256 MiB | 22,768 | 1,492.1 | 2.56 ms | 31.7 |
| 1 | 1 MiB | 8 | 1 MiB | 4 | 4 MiB | 708 | 742.4 | 2.99 ms | 1.0 |
| 1 | 1 MiB | 8 | 4 MiB | 4 | 16 MiB | 2,421 | 2,539.0 | 2.90 ms | 4.0 |
| 1 | 1 MiB | 8 | 16 MiB | 4 | 64 MiB | 4,688 | 4,915.7 | 4.36 ms | 10.7 |
| 1 | 1 MiB | 8 | 64 MiB | 4 | 256 MiB | 6,178 | 6,477.8 | 4.66 ms | 17.3 |
| 16 | 4 KiB | 64 | 256 KiB | 4 | 1 MiB | 314,407 | 1,287.8 | 1.19 ms | 375.0 |
| 16 | 4 KiB | 64 | 1 MiB | 4 | 4 MiB | 323,911 | 1,326.7 | 1.32 ms | 405.2 |
| 16 | 4 KiB | 64 | 4 MiB | 4 | 16 MiB | 368,891 | 1,511.0 | 1.23 ms | 459.2 |
| 16 | 4 KiB | 64 | 16 MiB | 4 | 64 MiB | 347,763 | 1,424.4 | 1.27 ms | 443.4 |
| 16 | 4 KiB | 64 | 1 MiB | 16 | 16 MiB | 337,785 | 1,383.6 | 1.57 ms | 456.9 |
| 16 | 4 KiB | 64 | 1 MiB | 64 | 64 MiB | 337,606 | 1,382.8 | 1.67 ms | 472.6 |

**It is the room that counts, not the chunk.** A log of 64 MiB appends
the same in chunks of 1 MiB and of 16 MiB. What slows a log is too
little room for what it has in flight: a log that fills must wait for a
trim's barrier, and then a barrier carries few entries. With entries of
64 KiB and sixteen in flight, 1 MiB in flight, a log with room for four
times that appends 9,776 a second and one with sixteen times 20,293,
beyond which little is gained. With entries of 1 MiB and eight in flight
the gain goes on to thirty-two times (6,178 a second, 6.5 GB/s, more
than the drive's rated sequential write for as long as its cache takes
it). Small entries on many logs hardly notice: the barrier is full
either way. The rule the docs give from this: **a log's quota in bytes
at least sixteen times what it has in flight**, and the chunk as large
as the largest entry needs and the table's block allows.

### Opening

Opening walks every entry a log holds. The bench closes cleanly with
whatever each log held when its three seconds ended, which the lines do
not record, so these are observations of how the time grows, not a
curve. The first and third rows give every run of theirs; the others
give the third pass's, and four of them have a first-pass run too in
`wal-dgx-spark-nvme.jsonl`: 100 ms against 102, 35 ms against 20, and
two that contradict their row, 1.3 s against 9.6 s for 16 MiB chunks
and 146 ms against 714 ms for 256 MiB of 64 KiB entries.

| Logs | Entry | Room a log | Opening |
|---|---|---|---|
| 16 | 4 KiB | 4 MiB | 254 to 627 ms |
| 16 | 4 KiB | 16 MiB | 1.3 s |
| 16 | 4 KiB | 64 MiB | 11.5 and 11.8 s |
| 16 | 4 KiB | 16 MiB chunks, 64 MiB | 9.6 s |
| 1 | 64 KiB | 64 MiB | 102 ms |
| 1 | 64 KiB | 256 MiB | 714 ms |
| 1 | 1 MiB | 256 MiB | 20 ms |

Sixteen logs full of 4 KiB entries, 1 GiB in all, take some 11.6 s to
open: about 22,000 entries a second, four logs walked at once, one read
an entry. A log of 64 KiB entries is walked at some 5,000 entries a
second, 360 to 630 MB/s. So **opening is paid by the entry, not by the
byte**, at a read's round trip an entry, and a pool that keeps millions
of small entries opens in minutes. That is what the contract asks for,
and it is not what the drive could give: a walk that read a chunk at a
time and judged the entries in its buffer would read at the drive's
speed. Nothing in the contract stands against it, since an entry is
already written again from the buffer it was verified in. It is not
built; until it is, a log of small entries is kept short by trimming.

## What is left

The bench ran on one drive of one kind. A hundred sets in one ring, the
row a sync a log is compared with at a hundred logs, does not fit a
ring's size, on the Spark as in the container.
