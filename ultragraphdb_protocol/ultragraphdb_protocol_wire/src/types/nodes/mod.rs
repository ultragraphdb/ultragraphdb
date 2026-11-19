/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

mod nodes_body_builder;

use crate::types::compute_node::ComputeNode;

/// The cluster's compute nodes (`PROTOCOL.md` §5.4), which a compute node sends a client on stream 0, unasked and with
/// `flags` 0, once the client has authenticated and whenever it holds a list of a higher version.
///
/// | Command header | Field | Type |
/// |---|---|---|
/// | 0 | `version` | epoch: the list's version, the epoch of the close that announced it, at least 1 |
/// | 8 | `self` | u32: the sender's own node, its index in section 0, or [`crate::ABSENT`] when the list does not hold it |
///
/// The sections are [`crate::NodeList`]'s. Nodes come in the order of their addresses' UTF-8 bytes, at least one and at
/// most [`crate::NODES_MAX`]; each carries 1 to [`crate::NODE_TAGS_MAX`] tags, ascending by their bytes, out of at most
/// [`crate::TAGS_MAX`]. The builder interns the addresses in node order and the tags at their first use, reading the
/// nodes in order, and refuses what [`crate::NodesView`] refuses (`BodyBuilder`'s rule), a header with any flag among
/// it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nodes {
    version: u64,
    self_index: u32,
    nodes: Vec<ComputeNode>,
}

impl Nodes {
    /// The list `nodes` at `version`, the sender being node `self_index` of it, or [`crate::ABSENT`].
    #[must_use]
    pub fn new(version: u64, self_index: u32, nodes: Vec<ComputeNode>) -> Self {
        Self {
            version,
            self_index,
            nodes,
        }
    }

    /// The list's version.
    #[must_use]
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The sender's index in the list, or [`crate::ABSENT`].
    #[must_use]
    pub fn self_index(&self) -> u32 {
        self.self_index
    }

    /// The nodes, in order.
    #[must_use]
    pub fn nodes(&self) -> &[ComputeNode] {
        &self.nodes
    }
}
