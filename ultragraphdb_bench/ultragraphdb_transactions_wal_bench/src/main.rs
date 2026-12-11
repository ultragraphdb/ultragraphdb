// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Appends entries to the logs of `ultragraphdb_transactions_wal` on one thread and prints
//! one JSON line a run: appends a second, MB/s, the latency of an entry
//! (median, p99, max), barriers a second, entries a barrier, and how long
//! the pool takes to open again, with what it held.
//!
//!   ultragraphdb_transactions_wal_bench [--backend uring|posix] [--logs N]
//!       [--entry N] [--depth N] [--window N] [--batch N] [--chunk N]
//!       [--quota N] [--reads N] [--dsync] [--per-log] [--trim ahead|full]
//!       [--warm S] [--secs S] [--runs N] [--dir P]
//!
//! Sizes take `k`, `m` or `g`. `--depth` is the entry writes in flight
//! over all logs, and the buffers the entries are appended from.
//! `--window` is a log's window in entries (64): what it may have appended
//! and not flushed. A log appends at most about half its window a barrier,
//! so the window, the depth or a log's room bounds a row: `refused_window`,
//! `refused_busy` (a set's writes in flight at their bound) and
//! `refused_full` count the appends refused for each, and with none
//! refused it was the buffers, of which there are `--depth`, that ran out.
//! `--reads` is the logs walked at once when the pool is opened (4).
//! `--per-log` gives each log a set and a pool of its own, so each has its
//! own sync: what one sync for every log is compared with. Each set then
//! has its share of the depth (`set_depth`), so that the sets together ask
//! of the one backend what one set would.
//!
//! **The latency** is an entry's own, of every entry: from before its
//! header is started and the entry sealed (its body's checksum is in it)
//! to the turn that takes the `Flushed` covering it. `Flushed` reports a
//! log durable through an op, so each one is a sample for every entry of
//! the log since the last; `samples` counts them. An entry appended in the
//! measured window that its end finds not flushed has no latency and is
//! counted in `unflushed`: `appends` is `samples` and `unflushed` together.
//! Latencies are exact to the microsecond below 1.05 s and within a
//! sixty-fourth above.
//!
//! **A run** is a warm-up of `--warm` seconds (1), whose samples and counts
//! are thrown away, then the measured window of `--secs`, then the pool
//! closed, opened (`open_ms`) and closed. `held_entries` and `held_bytes`
//! are what the logs held when the pool was closed, which is what the
//! opening read. Every entry's body is filled before the warm-up from a
//! generator, a different one a buffer, and each entry carries its number
//! in its header and its body's first bytes.
//!
//! **A batch**: without `--batch` the sets are polled every turn, so a
//! barrier covers what happened to land while the one before it ran, and
//! `entries_per_barrier` and `bytes_per_barrier` say how much that was.
//! `--batch N` holds it at N entries, over all logs: N are appended, at
//! most `--depth` in flight, with no set polled; when all have landed the
//! sets are polled once, so one barrier covers them all; their `Flushed`
//! is waited for, and then the next N. That is a drive's "write so many
//! bytes, sync, repeat" with the log between: for D writes in flight and D
//! a barrier, `--depth D --batch D`. The window is to hold a log's share
//! of a batch, or the run is refused, and a log's room (`--quota` times
//! `--chunk`) some four of them: with less, a log fills, a barrier is
//! started early for its trim, and `refused_full` is not 0.
//!
//! **Trimming**: with `--trim ahead` (the default) a log is trimmed
//! through what it has flushed as soon as it holds more than half of what
//! its quota has room for and no trim of it is under way; with `--trim
//! full` only when an append was refused because the log is full, which
//! makes a row with little room a cycle of filling, waiting and trimming.
//!
//! `blocks_per_barrier` is the table blocks a barrier wrote: what the
//! backend was given in the window that was neither an entry's write nor a
//! barrier's sync, so it is off by a sync for each set whose barrier
//! straddles the window's start or its end. Nothing is allocated from the
//! warm-up's first append to the window's end; the run is aborted if
//! something is. See `docs/wal.md`.

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn main() {
    eprintln!("ultragraphdb_transactions_wal_bench needs Linux or macOS");
    std::process::exit(2);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[global_allocator]
static ALLOC: longshore_common::io::alloc_guard::Guard = longshore_common::io::alloc_guard::Guard;

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod die;

/// This program's name, which `die` puts before each message.
#[cfg(any(target_os = "linux", target_os = "macos"))]
const PROGRAM: &str = "ultragraphdb_transactions_wal_bench";

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod bench;

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod opts;

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod run;

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod sample;

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn main() {
    use die::OrDie;
    use longshore_common::io::posix::PosixIo;
    let o = opts::Opts::parse(std::env::args().skip(1));
    for n in 0..o.runs {
        let limits = opts::limits(&o);
        match o.backend.as_str() {
            #[cfg(target_os = "linux")]
            "uring" => {
                let io = longshore_common::io::uring::UringIo::new(limits.0).or_die("UringIo::new");
                run::run(io, &o, limits, n);
            }
            "posix" => {
                let io = PosixIo::new(limits.0).or_die("PosixIo::new");
                run::run(io, &o, limits, n);
            }
            other => die::die(format_args!("no backend {other} here")),
        }
    }
}
