// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Appends entries to the logs of `longshore_wal` on one thread and prints
//! one JSON line a run: appends a second, MB/s, the latency from an append
//! to its `Flushed` (median, p99, max), barriers a second, entries a
//! barrier, and how long the pool takes to open again.
//!
//!   wal_bench [--backend uring|posix] [--logs N] [--entry N] [--depth N]
//!             [--chunk N] [--quota N] [--dsync] [--per-log] [--secs S]
//!             [--runs N] [--dir P]
//!
//! Sizes take `k`, `m` or `g`. `--depth` is the entries in flight over all
//! logs. `--per-log` gives each log a set and a pool of its own, so each
//! has its own sync: what one sync for every log is compared with. A log
//! at its quota is trimmed through what it has flushed. See `docs/wal.md`.

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn main() {
    eprintln!("wal_bench needs Linux or macOS");
    std::process::exit(2);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[path = "../die.rs"]
mod die;

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[path = "wal_bench/run.rs"]
mod run;

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn main() {
    use die::OrDie;
    use longshore::io::posix::PosixIo;
    let o = run::Opts::parse(std::env::args().skip(1));
    for n in 0..o.runs {
        let limits = run::limits(&o);
        match o.backend.as_str() {
            #[cfg(target_os = "linux")]
            "uring" => {
                let io = longshore::io::uring::UringIo::new(limits.0).or_die("UringIo::new");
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
