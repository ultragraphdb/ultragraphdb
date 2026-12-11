// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

use crate::traits::format::Format;
use crate::types::plain::BODY;
use crate::types::plain::LOG;
use crate::types::plain::OP;
use crate::types::plain::PARENT;
use crate::types::plain::Plain;
use crate::types::plain::SIZE;
use crate::types::plain::SUM;
use crate::types::plain::put_u64;
use crate::types::plain::u64_at;
use crate::types::plain_body::PlainBody;
use longshore_crc::crc64_nvme;

impl Format for Plain {
    const TAG: u64 = u64::from_le_bytes(*b"LSPLAIN1");
    const HEADER: usize = 64;
    const SUM_BITS: u32 = 64;
    type Body = PlainBody;

    fn size(header: &[u8]) -> u32 {
        let mut b = [0u8; 4];
        b.copy_from_slice(&header[SIZE..SIZE + 4]);
        u32::from_le_bytes(b)
    }

    fn op(header: &[u8]) -> u64 {
        u64_at(header, OP)
    }

    fn parent(header: &[u8]) -> u128 {
        u128::from(u64_at(header, PARENT))
    }

    fn log(header: &[u8]) -> u64 {
        u64_at(header, LOG)
    }

    fn sum(header: &[u8]) -> u128 {
        u128::from(u64_at(header, SUM))
    }

    fn header_holds(header: &[u8]) -> bool {
        u64_at(header, SUM) == crc64_nvme(&header[BODY..Self::HEADER])
    }

    fn body_add(body: &mut PlainBody, bytes: &[u8]) {
        body.0.update(bytes);
    }

    fn body_holds(header: &[u8], body: &PlainBody) -> bool {
        u64_at(header, BODY) == body.0.finish()
    }

    fn seal(header: &mut [u8], body: &PlainBody, op: u64, parent: u128, log: u64) {
        put_u64(header, BODY, body.0.finish());
        // A set gives no parent wider than `SUM_BITS`: it refuses one at
        // `reset`. Of one given by anything else the low 64 bits are kept,
        // which is not that parent, so the entry does not chain to it.
        let low = u64::try_from(parent & u128::from(u64::MAX)).unwrap_or(0);
        put_u64(header, PARENT, low);
        put_u64(header, OP, op);
        put_u64(header, LOG, log);
        let sum = crc64_nvme(&header[BODY..Self::HEADER]);
        put_u64(header, SUM, sum);
    }
}
