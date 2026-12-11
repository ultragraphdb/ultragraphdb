/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

use longshore_common::io::extents::Extents;
use longshore_common::io::{Completion, Io};
use longshore_common::sim::SimIo;
use longshore_file::check::Spy;

use crate::errors::check_error::CheckError;
use crate::traits::format::Format;
use crate::types::event::Event;
use crate::types::logs::Logs;
use crate::types::wal_config::WalConfig;
use crate::utils::check::must;
use crate::utils_test::test_rig::TestRig;

impl<F: Format> TestRig<F> {
    /// Call the set with its backend and its buffers, as its user's loop does.
    pub fn call<V>(
        &mut self,
        f: impl FnOnce(&mut Logs<F>, &mut Spy<SimIo>, &mut Extents) -> V,
    ) -> V {
        f(&mut self.logs, &mut self.io, &mut self.x)
    }

    /// The set.
    #[must_use]
    pub const fn logs(&self) -> &Logs<F> {
        &self.logs
    }

    /// The set, to call what takes neither the backend nor the buffers.
    pub const fn logs_mut(&mut self) -> &mut Logs<F> {
        &mut self.logs
    }

    /// The backend, behind its spy.
    #[must_use]
    pub const fn io(&self) -> &Spy<SimIo> {
        &self.io
    }

    /// The backend, behind its spy: its buffers, its disk and its faults.
    pub const fn io_mut(&mut self) -> &mut Spy<SimIo> {
        &mut self.io
    }

    /// The buffers.
    #[must_use]
    pub const fn x(&self) -> &Extents {
        &self.x
    }

    /// The buffers, to take and release an extent.
    pub const fn x_mut(&mut self) -> &mut Extents {
        &mut self.x
    }

    /// The set's plan.
    #[must_use]
    pub const fn config(&self) -> &WalConfig {
        &self.config
    }

    /// Plan the set as `config` says from here on, as a test of a pool of another plan does.
    pub const fn set_config(&mut self, config: WalConfig) {
        self.config = config;
    }

    /// Bytes of a block of the pool.
    #[must_use]
    pub const fn block(&self) -> u32 {
        self.block
    }

    /// The number of the last sync [`TestRig::turn`] told the set of: what was written before it is durable.
    #[must_use]
    pub const fn synced(&self) -> Option<u64> {
        self.synced
    }

    /// The events [`TestRig::turn`] kept and no call has taken yet.
    pub const fn events(&self) -> &[Event] {
        self.events.as_slice()
    }

    /// The events [`TestRig::turn`] kept and no call has taken yet.
    pub const fn events_mut(&mut self) -> &mut Vec<Event> {
        &mut self.events
    }

    /// Turn the backend once, `wait`ing for a completion if asked, routing nothing: what completed waits in
    /// [`TestRig::next_completion`].
    ///
    /// # Errors
    ///
    /// The backend's failure to turn.
    pub fn tick(&mut self, wait: bool) -> Result<(), CheckError> {
        must(self.io.tick(wait, &mut self.out), "tick")
    }

    /// The next completion a [`TestRig::tick`] left, if any.
    pub fn next_completion(&mut self) -> Option<Completion> {
        self.out.pop()
    }
}
