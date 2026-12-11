// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The rig's own count of what the set submitted, past what its spy's
//! record holds.

use super::rig::Rig;
use longshore_wal::Policy;

/// Operations the spy's record holds: [`Rig::built`]'s.
const KEPT: u64 = 4096;

/// `Rig::submitted` counts every operation, not only those the record
/// still holds: a fault placed by it lands where it is meant to.
#[test]
fn the_rig_counts_past_what_its_spy_keeps() {
    let (mut rig, _log) = Rig::with_log();
    let mut opened = 0;
    while rig.io.submitted() <= KEPT + 64 {
        let before = rig.io.submitted();
        let _events = rig.reopen(Policy::Report);
        assert!(rig.io.submitted() > before, "an opening submits");
        opened += 1;
        assert!(opened < 10_000, "openings until the record wraps");
    }
    assert_eq!(rig.submitted(), rig.io.submitted());
    assert!(rig.submitted() > KEPT, "{}", rig.submitted());
}
