# ultragraphdb_transactions_wal

A write-ahead log for Rust programs that keep their own state: databases,
replicated state machines, queues. It writes entries straight from the
memory they are in, makes many logs durable with one sync, and tells you
exactly what it found when it opens again after a crash.

> **Status:** built, explored and measured on a real drive. It was built
> in [longshore](https://github.com/carverauto/longshore) as
> `longshore_wal` by the OpenSpec change [`add-wal`](docs/add-wal/), whose
> `design.md` is its contract, and moved here with its history
> (carverauto/longshore#96). It runs on longshore's generic crates
> (`longshore_common`, `longshore_file`, `longshore_crc`), and its
> explorations on longshore's explorer (`longshore_explore`).

## Features

- **Many logs, one sync.** A set of logs shares one file, so a hundred
  logs that each append an entry cost one sync, not a hundred.
- **No copies.** An entry is written with direct I/O from the buffer it
  was received or built in. The bytes on the wire, in memory and on disk
  are the same.
- **Your format.** You declare an entry's header and checksums through the
  `Format` trait; `Plain` is a ready-made one with CRC-64 checksums.
- **Predictable memory.** Everything is allocated when the set is built;
  nothing allocates afterwards.
- **Honest recovery.** Opening reports, log by log, what it found. A log
  it cannot fully vouch for is held, with the part that is sound, until
  your program decides what to do. The file's header, its table and each
  log's record are kept in two copies, so a damaged one is repaired from
  the other.
- **Fits your event loop.** Driven from your own loop on your own thread,
  like the rest of longshore: it never blocks, never reads a clock and
  never draws a random number.
- **Runs everywhere longshore does.** Linux `io_uring`, the portable
  `kqueue`/`epoll` backend, and the deterministic simulator.

## How it is used

A set is planned, built and then driven by your loop:

```text
WalConfig::plan(limits, sizes)             once: size the set
Logs::<F>::new(config, &limits, &mut x)    once: allocate everything
logs.create(...) or logs.open(...)         make a pool, or open one and see what it holds
loop {
    io.tick(...)                           collect completions
    logs.on_completion(...)                give the set its own
    logs.poll(...)                         start a sync for what landed
    logs.next_event()                      take Landed, Flushed, Opened, ...
}
```

You append with `append`, and an entry is durable when its `Flushed`
event arrives. [The write-ahead log](../../docs/wal.md) walks through
sizing, the format, appending, durability, opening and every error.

## Performance

On a DGX Spark's NVMe drive, whose sync costs about a millisecond:

| Entries | Entries a sync | Throughput | Flushed after (median) |
|---|---|---|---|
| 1 MiB | 4 | 2.1 GB/s | 1.9 ms |
| 1 MiB | 16 | 5.0 GB/s | 2.9 ms |
| 64 KiB | 256 | 5.5 GB/s | 2.4 ms |
| 1 MiB | 1,024 | 12.6 GB/s | 47 ms |

The drive itself takes 13.1 GB/s. How much one sync should cover, and the
full set of measurements, are in
[`ultragraphdb_bench/ultragraphdb_transactions_wal_bench/bench/results/wal-batch-size.md`](../../ultragraphdb_bench/ultragraphdb_transactions_wal_bench/bench/results/wal-batch-size.md).

## How it is tested

Every change runs against the simulator's disk, which loses power, tears
and misplaces writes, flips bits and fails operations on purpose. Seeded
campaigns run tens of thousands of such histories, exhaustive
explorations (with [stateright](https://github.com/stateright/stateright))
try every order of events within set bounds, and twenty-one deliberate
bugs must each be caught. [`tests/README.md`](tests/README.md) maps every
part of the contract to its tests, and lists what no test reaches yet.

## What it is not

A log and nothing built on one. It does not replicate, does not know
what your entries mean, keeps no checkpoints and compacts nothing. Its
checksums find damage, not forgery. One set is one file on one drive.

## License

Licensed under the [Apache License 2.0](../../LICENSE).
