// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The contract suite on the simulator and on the portable backend, with
//! real files; the ring runs it from `longshore-bench`'s `wal_uring`.

use longshore_common::io::Limits;
use longshore_common::sim::{DiskConfig, Faults, SimIo};
use ultragraphdb_tool_bdd::{Context, TestResult};
use ultragraphdb_transactions_wal::check_all;

fn sim(l: Limits) -> SimIo {
    let mut s = SimIo::new(l, 5, Faults::NONE);
    s.setup_disk(
        DiskConfig::BASE
            .with_max_files(8)
            .with_max_dirs(4)
            .with_max_bytes_per_file(1 << 20)
            .with_max_name_len(64)
            .with_write_log_entries(256)
            .with_write_log_bytes(2 << 20)
            .with_read_error_sectors(8)
            .with_sector_size(512),
    );
    s
}

#[test]
fn the_contract_holds_on_the_simulator() -> TestResult {
    check_all(&mut sim, "/")?;
    Ok(())
}

#[cfg(unix)]
#[test]
#[expect(
    clippy::expect_used,
    reason = "`check_all` takes a `make` that returns a backend, not a result: a portable backend the system cannot \
              build fails the test there, as nothing else can be returned from it"
)]
fn the_contract_holds_on_the_portable_backend() -> TestResult {
    use longshore_common::io::posix::PosixIo;
    let dir = std::env::temp_dir().join(format!(
        "ultragraphdb_transactions_wal_contract_{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).context("the work directory")?;
    let root = format!("{}/", dir.display());
    check_all(&mut |l| PosixIo::new(l).expect("the backend"), &root)?;
    let _: Option<()> = std::fs::remove_dir_all(&dir).ok();
    Ok(())
}
