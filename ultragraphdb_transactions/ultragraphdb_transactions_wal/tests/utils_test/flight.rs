// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Completions kept back from the set while the disk has carried their operations out, and given to
//! it later.

use crate::utils_test::must::must;
use crate::utils_test::probe::fill;
use longshore_common::io::{Completion, Io};
use longshore_file::check::{Kind, Submitted};
use ultragraphdb_tool_bdd::{Context, TestError, TestResult};
use ultragraphdb_transactions_wal::{Event, Log, Policy, RefusedError, TestRig, WalError};

/// The operation completion `c` answers: the last one submitted with its
/// token.
pub fn answered(rig: &TestRig, c: Completion) -> Option<Submitted> {
    rig.io().since(0).filter(|s| s.token() == c.token()).last()
}

/// Turn the set until nothing is in flight in the backend, as
/// [`TestRig::settle`] does, but keep back from it the completions of the
/// operations `keep` picks: to the set they are still in flight. The
/// events it reported, and what was kept back.
pub fn settle_keeping(
    rig: &mut TestRig,
    keep: impl Fn(&Submitted) -> bool,
) -> TestResult<(Vec<Event>, Vec<Completion>)> {
    let mut kept = Vec::new();
    for _ in 0..10_000 {
        let wait = rig.io().outstanding() > 0;
        rig.tick(wait)?;
        while let Some(c) = rig.next_completion() {
            if answered(rig, c).is_some_and(|s| keep(&s)) {
                kept.push(c);
            } else {
                let _: bool = rig.call(|logs, io, x| logs.on_completion(io, x, c));
            }
        }
        rig.call(|logs, io, x| logs.poll(io, x));
        if rig.io().outstanding() == 0 {
            rig.call(|logs, io, x| logs.poll(io, x));
            if rig.io().outstanding() == 0 {
                return Ok((rig.drain(), kept));
            }
        }
    }
    Ok(return Err(TestError::new(format!("the set did not settle"))))
}

/// Tell the set of the completions kept back, poll it once, and give
/// what it reports then, before anything more completes.
pub fn give(rig: &mut TestRig, kept: Vec<Completion>) -> Vec<Event> {
    for c in kept {
        let _: bool = rig.call(|logs, io, x| logs.on_completion(io, x, c));
    }
    rig.call(|logs, io, x| logs.poll(io, x));
    rig.drain()
}

/// The token of the operation the set submitted as its `n`-th, which
/// must be of `kind`.
pub fn token_of(rig: &TestRig, n: u64, kind: Kind) -> TestResult<longshore_common::io::Token> {
    let sent = (rig.io().at(n)).context("the operation")?;
    assert_eq!(sent.describe().0, kind, "{sent:?}");
    Ok(sent.token())
}
