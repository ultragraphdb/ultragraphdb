// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

use crate::types::ev::Ev;
use crate::types::life::State;
use crate::types::log_state::LogState;
use crate::types::slot::Slot;

impl LogState {
    /// A new log in the slot: empty, of the identity its user gave it.
    pub(crate) fn begin(&mut self, ev: &Ev) {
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
    pub(crate) fn unhold(&mut self, _: &Ev) {
        self.hold = 0;
        self.hold_prefix = 0;
    }

    /// A held log repaired to its target: all of it is taken, and durable.
    pub(crate) fn whole(&mut self, _: &Ev) {
        self.last = self.landed;
        self.flushed = self.landed;
    }

    /// The slot's log is gone: its handles are stale, and a held log's
    /// mark goes with it, so that the slot's next log is written without.
    pub(crate) fn forget(&mut self, ev: &Ev) {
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
