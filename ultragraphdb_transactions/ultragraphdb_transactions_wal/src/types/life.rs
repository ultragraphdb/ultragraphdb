// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! A log's life, as a machine (`statechart!`): a slot is free; a log is
//! being added to it, until a barrier has written its entry; then the
//! table keeps it, open, or held from an opening until its user resolves
//! it or repairs it whole; and a removal's barrier frees the slot again.
//! What changes a log's life is one of seven signals, each sent where
//! the set learns of it; nothing else writes the state.

use crate::types::ev::Ev;
use crate::types::log_state::LogState;
use ultrastate_graph::{signals, statechart};

signals! {
    /// What changes a log's life.
    pub enum Sig { ADD, ADDED, FOUND, HELD, CUT, REPAIRED, REMOVED }
}

statechart! {
    machine Life, context LogState, event Ev, signal Sig;
    initial -> free;
    state free {
        ADD -> adding / begin;
        FOUND -> kept;
    }
    state adding {
        ADDED -> kept;
    }
    state kept {
        initial -> open;
        CUT -> open / unhold;
        REMOVED -> free / forget;
    }
    state open : kept {
        HELD -> held;
    }
    state held : kept {
        REPAIRED -> open / whole;
    }
}
