/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

mod roster_view_body_view;

use crate::types::node_list::NodeList;

/// The body of a received Roster frame, read in place; see [`crate::Roster`] for its layout.
// `Copy` over a cache line (Ultra rule 9): a `NodeList` and its version, copied once per frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RosterView<'a> {
    version: u64,
    nodes: NodeList<'a>,
}

impl<'a> RosterView<'a> {
    /// The list's version; 0 for a request, or a reply holding no list yet.
    #[must_use]
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The nodes; none in a request.
    #[must_use]
    pub fn nodes(&self) -> NodeList<'a> {
        self.nodes
    }
}
