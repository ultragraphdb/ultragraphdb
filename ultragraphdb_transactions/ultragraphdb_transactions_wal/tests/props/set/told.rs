// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A change reports what was earned before it (C10, C12, W7): entries
//! appended, turned some or all of the way without their events taken,
//! then a trim, a truncation or a reset; once the set settles, every op
//! appended has been told landed and flushed, each once and in order,
//! and none it never held. `lifecycle` reaches this state rarely; here
//! every case is in it.

use super::lifecycle::{add, append_extents, reset, state, trim, truncate};
use super::{cases, int, pick};
use hegel::generators as gs;
use hegel::TestCase;

#[hegel::test(cases(150), derandomize = true, database = None::<String>)]
fn a_change_reports_what_was_earned_before_it(tc: TestCase) {
    let mut st = state(&tc);
    add(&mut st, false, 1);
    let added = st.rig.settle();
    st.check_events(&added);
    for _ in 0..int(&tc, 1, 6) {
        let (size, tag) = (int(&tc, 64, 4096), tc.draw(gs::integers::<u8>()));
        append_extents(&mut st, 0, size as u32, 1, tag);
    }
    // Some of the way, or until nothing is in flight; no event taken.
    st.rig.step_no_drain(int(&tc, 1, 80) as usize);
    match pick(&tc, &[0u8, 1, 2]) {
        // Through the last op, when it is flushed: the log is emptied.
        0 => trim(&mut st, 0, 6),
        // To nothing, or keeping some.
        1 => truncate(&mut st, 0, int(&tc, 0, 6)),
        _ => reset(&mut st, 0, pick(&tc, &[0u64, 3, 20])),
    }
    let events = st.rig.settle();
    st.check_events(&events);
    st.check_all_told();
}
