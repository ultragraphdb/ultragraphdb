// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The write-ahead log's contract suite on a real kernel: `io_uring`, and
//! with `--posix` also `epoll`, with pools in `--dir` (the current
//! directory by default), which must take direct I/O.

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("wal_uring needs Linux (io_uring)");
    std::process::exit(2);
}

#[cfg(target_os = "linux")]
#[path = "die.rs"]
mod die;
/// This program's name, which `die` puts before each message.
#[cfg(target_os = "linux")]
const PROGRAM: &str = "wal_uring";
#[cfg(target_os = "linux")]
use die::OrDie;

#[cfg(target_os = "linux")]
struct WorkDir(std::path::PathBuf);

#[cfg(target_os = "linux")]
impl WorkDir {
    fn create(base: &std::path::Path, tag: &str) -> WorkDir {
        if !base.is_dir() {
            die::die(format_args!("directory does not exist: {}", base.display()));
        }
        let dir = base.join(format!(".longshore-wal-uring-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).or_die("create the work directory");
        WorkDir(dir)
    }

    /// The directory as the checks take it: ending in `/`.
    fn root(&self) -> String {
        format!("{}/", self.0.display())
    }
}

#[cfg(target_os = "linux")]
impl Drop for WorkDir {
    fn drop(&mut self) {
        // Best-effort cleanup; Drop must not panic over a leftover file.
        let _: Option<()> = std::fs::remove_dir_all(&self.0).ok();
    }
}

#[cfg(target_os = "linux")]
fn parse_args() -> (Option<std::path::PathBuf>, bool) {
    let mut args = std::env::args().skip(1);
    let (mut dir, mut posix) = (None, false);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dir" => {
                let Some(val) = args.next() else {
                    eprintln!("--dir requires a path argument");
                    std::process::exit(2);
                };
                dir = Some(std::path::PathBuf::from(val));
            }
            "--posix" => posix = true,
            other => {
                eprintln!("unknown flag: {other}");
                std::process::exit(2);
            }
        }
    }
    (dir, posix)
}

#[cfg(target_os = "linux")]
fn main() {
    use longshore_common::io::posix::PosixIo;
    use longshore_common::io::uring::UringIo;
    use ultragraphdb_transactions_wal::check_all;

    let (dir, posix) = parse_args();
    let base = dir.unwrap_or_else(|| std::env::current_dir().or_die("cwd"));
    let ring = WorkDir::create(&base, "ring");
    check_all(
        &mut |l| UringIo::new(l).or_die("UringIo::new"),
        &ring.root(),
    )
    .or_die("the contract on io_uring");
    if posix {
        let portable = WorkDir::create(&base, "posix");
        check_all(
            &mut |l| PosixIo::new(l).or_die("PosixIo::new"),
            &portable.root(),
        )
        .or_die("the contract on epoll");
    }
    let on = if posix {
        "io_uring and epoll"
    } else {
        "io_uring"
    };
    println!("ok wal_uring (the log's contract on {on})");
}
