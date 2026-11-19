/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

use crate::errors::service_config_error::ServiceConfigError;
use crate::types::settings_reader::SettingsReader;

/// The `[compute]` table: what the node list holds of a compute node, which its Join names (`PROTOCOL.md` §13.1). Compute
/// listens at no role address (stage 5.9), so `compute.role_address` of a file written before is refused as an unknown
/// setting by its name. The forms of the address and the tags are the config service's to check, by the wire's rules.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ComputeTable {
    advertised_address: Option<String>,
    tags: Option<Vec<String>>,
}

impl ComputeTable {
    /// The one tag of a node whose settings name no `tags`: it serves query clients (`PROTOCOL.md` §11.14).
    pub const TAGS_DEFAULT: &'static str = "query";

    pub(crate) fn read(reader: &mut SettingsReader) -> Result<Self, ServiceConfigError> {
        Ok(Self {
            advertised_address: reader.string("compute", "advertised_address")?,
            tags: reader.strings("compute", "tags")?,
        })
    }

    /// `advertised_address`: the address clients reach the node at, `tcp://host:port`, which its Join names.
    #[must_use]
    pub fn advertised_address(&self) -> Option<&str> {
        self.advertised_address.as_deref()
    }

    /// `tags`: the node's tags in the order written, or [`Self::TAGS_DEFAULT`] alone when the table names none. A list
    /// written empty reads empty, for the config service to refuse.
    #[must_use]
    pub fn tags(&self) -> Vec<&str> {
        self.tags.as_ref().map_or_else(
            || vec![Self::TAGS_DEFAULT],
            |tags| tags.iter().map(String::as_str).collect(),
        )
    }
}
