/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

mod nodes_view_body_view;

use crate::types::node_list::NodeList;

/// The body of a received Nodes frame, read in place; see [`crate::Nodes`] for its layout.
// `Copy` over a cache line (Ultra rule 9): a `NodeList` and two fields, copied once per frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodesView<'a> {
    version: u64,
    self_index: u32,
    nodes: NodeList<'a>,
}

impl<'a> NodesView<'a> {
    /// The list's version, at least 1.
    #[must_use]
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The sender's index in the list, or [`crate::ABSENT`].
    #[must_use]
    pub fn self_index(&self) -> u32 {
        self.self_index
    }

    /// The nodes.
    #[must_use]
    pub fn nodes(&self) -> NodeList<'a> {
        self.nodes
    }
}
