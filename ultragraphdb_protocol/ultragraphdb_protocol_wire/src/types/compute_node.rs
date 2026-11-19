/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

use crate::types::node_state::NodeState;

/// One compute node of the node list (`PROTOCOL.md` §5.4): its advertised address, its tags, ascending by their bytes,
/// and its state.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ComputeNode {
    address: String,
    tags: Vec<String>,
    state: NodeState,
}

impl ComputeNode {
    /// The node advertising `address`, carrying `tags` and in `state`.
    pub fn new(address: impl Into<String>, tags: Vec<String>, state: NodeState) -> Self {
        Self {
            address: address.into(),
            tags,
            state,
        }
    }

    /// The node's advertised address, its identity in the list.
    #[must_use]
    pub fn address(&self) -> &str {
        &self.address
    }

    /// The node's tags, ascending by their bytes.
    #[must_use]
    pub fn tags(&self) -> &[String] {
        &self.tags
    }

    /// The node's state.
    #[must_use]
    pub fn state(&self) -> NodeState {
        self.state
    }
}
