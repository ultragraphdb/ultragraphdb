// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The tests of the default format's own fields (`src/types/plain/mod.rs`, contract C3).

use ultragraphdb_tool_bdd::{Context, TestError, TestResult};
use ultragraphdb_transactions_wal::{Format, Plain, PlainBody};

// From `units/golden.rs`:
// The default format's bytes (contract C3), pinned: a pool written by one
// build is read by the next only if every field of `Plain` stays where
// the layout puts it and both checksums stay what they are.
#[test]
fn starting_a_header_zeroes_what_it_does_not_set() -> TestResult {
    let mut header = [0xEE_u8; 80];
    Plain::start(&mut header, 0x0403_0201, 0x0605, [7; 16]);
    let mut expected = [0u8; 80];
    expected[40..44].copy_from_slice(&[1, 2, 3, 4]);
    expected[44..46].copy_from_slice(&[5, 6]);
    expected[48..64].fill(7);
    // Beyond the header nothing is touched: the body is its user's.
    expected[64..].fill(0xEE);
    assert_eq!(header, expected);
    Ok(())
}
