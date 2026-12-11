// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

//! Entries of the default format made, appended and read back on the
//! rig, and the logs an opening reported.

use crate::utils_test::must::must;
use crate::utils_test::set_rig::{Rig, release};
use longshore_common::io::Io;
use longshore_common::io::extents::Extent;
use longshore_file::Span;
use ultragraphdb_tool_bdd::{Context, TestResult};
use ultragraphdb_transactions_wal::{Event, Format, Log, Plain, PlainBody, Report, WalError};

impl Rig<Plain> {
    /// An entry of `size` bytes in an extent of its own, its body bytes
    /// following `tag`; unsealed. The extent and the bytes it spans.
    pub fn entry(&mut self, size: u32, tag: u8) -> TestResult<(Extent, u32)> {
        let ext = self.x.take().context("an extent")?;
        let len = size.div_ceil(self.block) * self.block;
        let buf = &mut self.io.buf(ext.buf())[..len as usize];
        buf.fill(0);
        for (i, b) in buf[Plain::HEADER..size as usize].iter_mut().enumerate() {
            *b = tag.wrapping_add((i as u8).wrapping_mul(31));
        }
        buf[40..44].copy_from_slice(&size.to_le_bytes());
        Ok((ext, len))
    }

    /// An entry as [`Rig::entry`] makes it, sealed with `op`, `parent`
    /// and `identity`.
    pub fn sealed(
        &mut self,
        size: u32,
        tag: u8,
        op: u64,
        parent: u128,
        identity: u64,
    ) -> TestResult<(Extent, u32)> {
        let (ext, len) = self.entry(size, tag)?;
        let buf = &mut self.io.buf(ext.buf())[..size as usize];
        let (head, body_bytes) = buf.split_at_mut(Plain::HEADER);
        let mut body = PlainBody::default();
        Plain::body_add(&mut body, body_bytes);
        Plain::seal(head, &body, op, parent, identity);
        Ok((ext, len))
    }

    /// Append an entry of `size` bytes following `tag`; its op, if taken.
    pub fn append(&mut self, log: Log, size: u32, tag: u8) -> TestResult<Option<u64>> {
        let (ext, len) = self.entry(size, tag)?;
        let spans = [Span::Extent {
            extent: ext,
            at: 0,
            len,
        }];
        let res = self
            .logs
            .append(&mut self.io, &mut self.x, log, &spans)
            .ok();
        release(&mut self.x, ext)?;
        Ok(res)
    }

    /// Read `op` of `log` and wait for it: its size, the op, log and sum
    /// its header gives, and its body.
    pub fn read(&mut self, log: Log, op: u64) -> TestResult<Result<Readback, WalError>> {
        let ext = self.x.take().context("an extent")?;
        let cap = self.limits.aligned_buffer_size();
        must(
            self.logs
                .read(&mut self.io, &mut self.x, log, op, (ext, 0, cap)),
            "read accepted",
        )?;
        let events = self.settle()?;
        let res = events.into_iter().find_map(|ev| {
            if let Event::Read {
                log: l,
                op: o,
                result,
            } = ev
            {
                (l == log && o == op).then_some(result)
            } else {
                None
            }
        });
        let out = res.context("the read's event")?.map(|size| {
            let buf = &self.io.buf(ext.buf())[..size as usize];
            let hdr = &buf[..Plain::HEADER];
            Readback {
                size,
                op: Plain::op(hdr),
                log: Plain::log(hdr),
                body: buf[Plain::HEADER..].to_vec(),
            }
        });
        release(&mut self.x, ext)?;
        Ok(out)
    }
}

/// An entry read back.
pub struct Readback {
    pub size: u32,
    pub op: u64,
    pub log: u64,
    pub body: Vec<u8>,
}

/// Every log an opening reported, with its report, in their order.
pub fn opened_logs(events: &[Event]) -> Vec<(Log, Report)> {
    events
        .iter()
        .filter_map(|e| {
            if let Event::Opened { log, report } = *e {
                Some((log, report))
            } else {
                None
            }
        })
        .collect()
}
