// Copyright 2026 Carver Automation Corporation.
//
// Licensed under the Apache License, Version 2.0 (the "License").
// SPDX-License-Identifier: Apache-2.0

use longshore_crc::Crc64Nvme;

/// A body's CRC-64/NVME as it is fed.
#[derive(Default)]
pub struct PlainBody(pub(crate) Crc64Nvme);
