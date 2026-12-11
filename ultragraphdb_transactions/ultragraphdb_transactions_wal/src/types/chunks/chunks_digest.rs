// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

use crate::types::chunks::Chunks;
use longshore_common::sim::digest::{Digest, Digester};

/// The chunk table whole: who owns each chunk, and where the search for
/// a free one goes on.
impl Digest for Chunks {
    fn digest(&self, d: &mut Digester) {
        self.digest_parts(d);
    }
}
