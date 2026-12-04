# longshore_wal: appends, flushes and opening

Measured with `longshore-bench`'s `wal_bench` (task 5.1 of `add-wal`) on
2026-12-04 and 2026-12-05, one thread, three seconds a row, one run a row.
The raw lines are in `wal-macos-apple-silicon.jsonl` and
`wal-linux-container-uring.jsonl`.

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

## Not yet measured

A DGX Spark's NVMe, which task 5.1 names: neither Spark answered from
here when this was run (the VPN was down). The defaults (group syncs, a
window, a chunk size) are the plan's until that run; durable writes stay
off by default on what was measured.
