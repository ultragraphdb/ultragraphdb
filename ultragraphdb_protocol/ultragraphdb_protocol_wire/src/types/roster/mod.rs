/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

mod roster_body_builder;

use crate::types::compute_node::ComputeNode;

/// A compute node reads the list of compute nodes from the system group (`PROTOCOL.md` §13.26). The request is
/// `version` 0 and six empty sections; the reply the command header and the sections of [`crate::Nodes`], `self`
/// [`crate::ABSENT`], the list as the latest close that named a change left it at that close's epoch. Before any close
/// named a change the reply is the request's bytes, no list yet; once the last node has left, a reply of a `version`
/// of 1 or more holds no node.
///
/// The builder refuses what [`crate::RosterView`] refuses (`BodyBuilder`'s rule).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Roster {
    version: u64,
    nodes: Vec<ComputeNode>,
}

impl Roster {
    /// The request; as a reply, no list yet.
    #[must_use]
    pub fn request() -> Self {
        Self::reply(0, Vec::new())
    }

    /// The reply holding `nodes` at `version`.
    #[must_use]
    pub fn reply(version: u64, nodes: Vec<ComputeNode>) -> Self {
        Self { version, nodes }
    }

    /// The list's version; 0 for a request, or a reply holding no list yet.
    #[must_use]
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The nodes, in order.
    #[must_use]
    pub fn nodes(&self) -> &[ComputeNode] {
        &self.nodes
    }
}
