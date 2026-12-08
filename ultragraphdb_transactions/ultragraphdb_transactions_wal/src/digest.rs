// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! The set in a model checker's digest: everything that can change what it
//! does next, and nothing that only records how it came to be so. Only
//! with the `sim` feature.

use crate::chunks::Chunks;
use crate::logs::SetState;
use crate::state::{LogState, Slot};
use crate::{Format, Logs};
use longshore_common::sim::digest::{Digest, Digester};

/// Every field is named, so that a new one cannot be left out without a
/// decision.
impl<F: Format> Digest for Logs<F> {
    fn digest(&self, d: &mut Digester) {
        let Logs {
            // Fixed when the set is built, but for the sizes read here.
            config,
            limits: _,
            files,
            state,
            pool,
            dir,
            path,
            path_len,
            tags,
            set_events,
            // Which buffers the set took, fixed when it is built; what
            // they hold is the backend's to digest.
            zero: _,
            scan: _,
            staging: _,
            writes_flying,
            busy,
            work,
            logs,
            chunks,
            blocks,
            barrier,
            // A count for `usage()`: it records how many barriers ran, and
            // nothing the set does next depends on it.
            barriers_done: _,
            due,
            eventful,
            reads,
            read_events,
            areas,
            poisoned,
            closing_sent,
            fail_error,
            fail_closing,
            // Set only within a call of `poll`.
            polling: _,
            ready_pending,
            opening,
            jobs,
            repairs,
            format: _,
        } = self;
        files.digest(d);
        d.add(&(state, pool, dir, &path[..*path_len], tags));
        d.add(&(set_events, writes_flying, busy, work));
        // Opening reads every slot's entry as it was read; after it, only
        // a held log's is written again.
        let opening_now = *state == SetState::Opening;
        let area = crate::geometry::record_area(config.geometry.block) as usize;
        for (slot, l) in logs.iter().enumerate() {
            digest_log(l, opening_now, d);
            let at = slot * area;
            d.add(&areas[at..at + (l.area.len as usize).min(area)]);
        }
        chunks.digest(d);
        d.add(&(blocks, barrier, due, eventful, reads, read_events));
        d.add(&(
            poisoned,
            closing_sent,
            fail_error,
            fail_closing,
            ready_pending,
            opening,
            jobs,
            repairs,
        ));
    }
}

/// A log: its chain by the chunks it holds, its index by the entries it
/// holds, and its count of changes by whether the barrier in flight saw
/// the last of them.
fn digest_log(l: &LogState, opening: bool, d: &mut Digester) {
    let LogState {
        life,
        generation,
        // Fixed when the set is built.
        class: _,
        identity,
        born,
        begin_op,
        begin_parent,
        begin,
        // By its live chunks, below.
        chain: _,
        ring_head: _,
        first_pos,
        links,
        owned,
        last,
        landed,
        flushed,
        index,
        flying,
        change,
        stage,
        changes,
        ride,
        shown,
        area,
        notes,
        hold,
        hold_prefix,
        raw,
        report,
        repair,
        spans,
        // Settled again by every opening before a chunk is given, and
        // read nowhere else.
        doubt: _,
    } = l;
    d.add(&(life, generation, identity, born, begin_op, begin_parent));
    d.add(&(begin, first_pos, links, owned, last, landed, flushed));
    d.add(&(flying, change, stage, shown, area, notes, hold, hold_prefix));
    // The count only ever tells whether the log changed under a barrier.
    d.add(&ride.map(|r| (r.barrier, r.target, r.shown, r.changes == *changes)));
    d.add(&(report, repair, spans));
    for k in 0..*links {
        d.add(&l.link(first_pos.wrapping_add(k)));
    }
    // The entries the log holds, and those a held log's table names
    // beyond them, which a repair's walk takes.
    let upto = last.op.max(landed.op);
    let held = upto.saturating_add(1).saturating_sub(*begin_op);
    let held = usize::try_from(held).map_or(index.len(), |n| n.min(index.len()));
    for op in (*begin_op..).take(held) {
        d.add(l.note(op));
    }
    if opening || l.slot() == Slot::Held {
        d.add(raw);
    }
}

/// The chunk table whole: who owns each chunk, and where the search for
/// a free one goes on.
impl Digest for Chunks {
    fn digest(&self, d: &mut Digester) {
        self.digest_parts(d);
    }
}
