/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

mod join_body_builder;

use crate::types::node_state::NodeState;
use crate::types::role_kind::RoleKind;

/// A storage or compute process registers with the system group (`PROTOCOL.md` §13.1). A storage process names its
/// kind, its role address and the partitions it hosts; a compute node its kind and what the node list holds of it: its
/// state, the address it advertises to clients and its tags. The system group answers with the same fields.
///
/// | Command header | Field | Type |
/// |---|---|---|
/// | 0 | `kind` | u8: 2 compute, 3 storage |
/// | 1 | `state` | u8: for compute, 1 serving or 2 draining ([`NodeState`]); 0 for storage |
///
/// | Section | Contents |
/// |---|---|
/// | 0 | for storage, its role address, UTF-8: `tcp://host:port` or `unix:///path`; empty for compute |
/// | 1 | for storage, the partitions it hosts, u32s, ascending; empty for compute |
/// | 2 | for compute, its advertised address, `tcp://host:port` ([`crate::is_advertised_address`]); empty for storage |
/// | 3 | for compute, its tags: string list `ends`; empty for storage |
/// | 4 | its tags: string list `text` |
///
/// The builder refuses what [`crate::JoinView`] refuses (`BodyBuilder`'s rule): a compute node's tags are 1 to 8,
/// ascending by their bytes without repeat, each [`crate::is_tag`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Join {
    kind: RoleKind,
    state: Option<NodeState>,
    address: String,
    partitions: Vec<u32>,
    advertised: String,
    tags: Vec<String>,
}

impl Join {
    /// A compute node joining in `state`, advertising `advertised` to clients and carrying `tags`, ascending by their
    /// bytes.
    pub fn compute(state: NodeState, advertised: impl Into<String>, tags: Vec<String>) -> Self {
        Self {
            kind: RoleKind::Compute,
            state: Some(state),
            address: String::new(),
            partitions: Vec::new(),
            advertised: advertised.into(),
            tags,
        }
    }

    /// A storage process joining from `address`, hosting `partitions`, ascending.
    pub fn storage(address: impl Into<String>, partitions: Vec<u32>) -> Self {
        Self {
            kind: RoleKind::Storage,
            state: None,
            address: address.into(),
            partitions,
            advertised: String::new(),
            tags: Vec::new(),
        }
    }

    /// The role's kind: compute or storage.
    #[must_use]
    pub fn kind(&self) -> RoleKind {
        self.kind
    }

    /// A compute node's state; `None` for storage.
    #[must_use]
    pub fn state(&self) -> Option<NodeState> {
        self.state
    }

    /// A storage process's role address; empty for compute.
    #[must_use]
    pub fn address(&self) -> &str {
        &self.address
    }

    /// The partitions it hosts; none for compute.
    #[must_use]
    pub fn partitions(&self) -> &[u32] {
        &self.partitions
    }

    /// A compute node's advertised address; empty for storage.
    #[must_use]
    pub fn advertised(&self) -> &str {
        &self.advertised
    }

    /// A compute node's tags, ascending by their bytes; none for storage.
    #[must_use]
    pub fn tags(&self) -> &[String] {
        &self.tags
    }
}
