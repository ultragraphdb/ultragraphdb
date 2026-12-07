// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A log's life as it is drawn: `model/log.txt`, kept beside the crate
//! and reviewed with the machine's declaration (`src/life.rs`).
//! `LONGSHORE_REDRAW=1` writes it again.

use longshore_statechart::{check_drawing, View};
use longshore_wal::machine::GRAPH;
use std::path::Path;

#[test]
fn a_logs_life_is_drawn_as_its_file_has_it() {
    let kept = Path::new(env!("CARGO_MANIFEST_DIR")).join("model/log.txt");
    assert_eq!(check_drawing(GRAPH.rows(), &View::new(), &kept), Ok(()));
}
