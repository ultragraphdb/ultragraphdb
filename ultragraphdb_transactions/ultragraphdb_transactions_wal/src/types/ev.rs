// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

use crate::types::life::Sig;
use ultrastate_graph::Event;

/// One change of a log's life.
#[derive(Clone, Copy, Debug)]
pub enum Ev {
    /// Its user adds a log of this identity in the slot.
    Add(u64),
    /// The barrier that wrote the new log's entry completed.
    Added,
    /// An opening found a log in the slot's entry.
    Found,
    /// The opening cannot vouch for the log: it is held.
    Held,
    /// A truncation or a reset is in effect: of a held log, its user's
    /// resolution.
    Cut,
    /// The last repair of a held log made it whole to its target.
    Repaired,
    /// The barrier that wrote the log's removal completed.
    Removed,
}

impl Event for Ev {
    type Signal = Sig;
    fn signal(&self) -> Sig {
        match self {
            Ev::Add(_) => Sig::ADD,
            Ev::Added => Sig::ADDED,
            Ev::Found => Sig::FOUND,
            Ev::Held => Sig::HELD,
            Ev::Cut => Sig::CUT,
            Ev::Repaired => Sig::REPAIRED,
            Ev::Removed => Sig::REMOVED,
        }
    }
}
