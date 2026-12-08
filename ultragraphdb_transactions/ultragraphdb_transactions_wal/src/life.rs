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

use crate::state::{LogState, Slot};
use longshore_statechart::{signals, statechart, Event};

signals! {
    /// What changes a log's life.
    pub enum Sig { ADD, ADDED, FOUND, HELD, CUT, REPAIRED, REMOVED }
}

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

impl LogState {
    /// A new log in the slot: empty, of the identity its user gave it.
    fn begin(&mut self, ev: &Ev) {
        if let Ev::Add(identity) = *ev {
            self.identity = identity;
        }
        self.born = 0;
        self.unhold(ev);
        self.empty_after(0, 0);
        self.flying = 0;
        self.shown = 0;
        self.ride = None;
        self.area.len = 0;
    }

    /// The log is held no more, and bears no mark.
    fn unhold(&mut self, _: &Ev) {
        self.hold = 0;
        self.hold_prefix = 0;
    }

    /// A held log repaired to its target: all of it is taken, and durable.
    fn whole(&mut self, _: &Ev) {
        self.last = self.landed;
        self.flushed = self.landed;
    }

    /// The slot's log is gone: its handles are stale, and a held log's
    /// mark goes with it, so that the slot's next log is written without.
    fn forget(&mut self, ev: &Ev) {
        self.generation = self.generation.wrapping_add(1);
        self.identity = 0;
        self.area.len = 0;
        self.unhold(ev);
    }

    /// Send the log's life one change: whether its state took it.
    ///
    /// The machine is copied out of `self.life` and put back once the
    /// change has run, so while it runs `self.life`, and so
    /// `LogState::slot`, still shows the state before it. No action
    /// reads either; one that did would see the old state, where the
    /// assignments this replaced had set the new one first.
    pub(crate) fn life(&mut self, ev: Ev) -> bool {
        let Some(mut life) = self.life else {
            return false;
        };
        let taken = life.dispatch(self, &ev).is_some();
        self.life = Some(life);
        taken
    }

    /// Where the log's life stands.
    pub(crate) fn slot(&self) -> Slot {
        match self.life.map(|life| life.leaf()) {
            Some(State::adding) => Slot::Adding,
            Some(State::open) => Slot::Open,
            Some(State::held) => Slot::Held,
            // `kept` has substates and an initial transition, so it is
            // never a leaf (`statechart!` refuses a state with substates
            // and none); it stands here only for the `match` to be whole.
            // `None` is a slot whose machine is not yet started, inside
            // `LogState::recycled` alone.
            Some(State::free | State::kept) | None => Slot::Free,
        }
    }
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
