// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The set of logs: its tables, how it is built, and what it reports.

use crate::phase::Work;
use crate::{ConfigError, Event, Format, WalConfig};
use core::marker::PhantomData;
use longshore_common::io::extents::{Extent, Extents};
use longshore_common::io::Limits;
use longshore_file::{File, Files};
use std::collections::VecDeque;

/// What the set is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SetState {
    /// No pool.
    Empty,
    /// A pool is being created.
    Making,
    /// A pool: every call is taken.
    Ready,
    /// Poisoned: only `close`.
    Poisoned,
    /// Closing.
    Closing,
}

/// What a record of the file set is doing for the set of logs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Tag {
    /// Nothing of the set's.
    None,
    /// A step of creating or closing the pool.
    Pool,
}

/// A set of logs sharing one pool file.
///
/// Built once from a [`WalConfig`], then driven from the caller's loop:
/// give it every completion ([`Logs::on_completion`]), call
/// [`Logs::poll`], and take events until [`Logs::next_event`] is `None`.
pub struct Logs<F: Format> {
    pub(crate) config: WalConfig,
    pub(crate) files: Files,
    pub(crate) state: SetState,
    pub(crate) pool: Option<File>,
    pub(crate) dir: Option<File>,
    pub(crate) path: Box<[u8]>,
    pub(crate) path_len: usize,
    pub(crate) tags: Box<[Tag]>,
    /// Events of the set itself.
    pub(crate) set_events: VecDeque<Event>,
    /// A buffer of zeros.
    pub(crate) zero: Extent,
    /// The buffers opening's walks read into, one a walk.
    pub(crate) scan: Box<[Extent]>,
    /// The buffers the set stages its own blocks in.
    pub(crate) staging: Box<[Extent]>,
    /// Writes of the set in flight.
    pub(crate) writes_flying: u32,
    pub(crate) work: Work,
    pub(crate) format: PhantomData<F>,
}

/// Events of the set itself that can wait at once: ready or failed,
/// poisoned, closed.
const SET_EVENTS: usize = 4;

impl<F: Format> Logs<F> {
    /// The set for `config`, planned into `limits`. It takes
    /// [`WalConfig::own_extents`] buffers from `x` for itself; every table
    /// is made here, and nothing is allocated after.
    pub fn new(
        config: WalConfig,
        limits: &Limits,
        x: &mut Extents,
    ) -> Result<Logs<F>, ConfigError> {
        let block = config.geometry.block;
        if F::HEADER == 0 || F::HEADER > block as usize {
            return Err(ConfigError::Format);
        }
        let mut take = || x.take().ok_or(ConfigError::Extents);
        let zero = take()?;
        let reads = config.sizes.reads as usize;
        let mut scan = Vec::with_capacity(reads);
        for _ in 0..reads {
            scan.push(take()?);
        }
        let staged = config.own_extents as usize - 1 - reads;
        let mut staging = Vec::with_capacity(staged);
        for _ in 0..staged {
            staging.push(take()?);
        }
        let files = Files::new(config.files, limits);
        let records = usize::try_from(config.files.tokens()).map_err(|_| ConfigError::Tokens)?;
        Ok(Logs {
            config,
            files,
            state: SetState::Empty,
            pool: None,
            dir: None,
            path: vec![0; config.files.path_max() as usize].into_boxed_slice(),
            path_len: 0,
            tags: vec![Tag::None; records].into_boxed_slice(),
            set_events: VecDeque::with_capacity(SET_EVENTS),
            zero,
            scan: scan.into_boxed_slice(),
            staging: staging.into_boxed_slice(),
            writes_flying: 0,
            work: Work::IDLE,
            format: PhantomData,
        })
    }

    /// The plan this set was built from.
    pub const fn config(&self) -> &WalConfig {
        &self.config
    }

    /// The next outcome, if any.
    pub fn next_event(&mut self) -> Option<Event> {
        self.set_events.pop_front()
    }

    /// Report an event of the set itself.
    pub(crate) fn report(&mut self, event: Event) {
        debug_assert!(self.set_events.len() < SET_EVENTS, "a set event too many");
        if self.set_events.len() < SET_EVENTS {
            self.set_events.push_back(event);
        }
    }
}
