/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

mod join_view_body_view;

use ultragraphdb_core_body::StringList;

use crate::types::node_state::NodeState;
use crate::types::role_kind::RoleKind;
use crate::utils::whole_records::{record_at, record_count};

/// The body of a received Join frame, read in place; see [`crate::Join`] for its layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JoinView<'a> {
    parts: JoinParts<'a>,
}

/// What a Join holds of its kind: a storage process's role address and partitions, or a compute node's state,
/// advertised address and tags. The sections of the other kind are empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JoinParts<'a> {
    Storage {
        address: &'a str,
        partitions: &'a [u8],
    },
    Compute {
        state: NodeState,
        advertised: &'a str,
        tags: StringList<'a>,
    },
}

// A copy moves at most one cache line (Ultra rule 9).
const _: () = assert!(size_of::<JoinView<'static>>() <= 64);

impl<'a> JoinView<'a> {
    /// The role's kind: compute or storage.
    #[must_use]
    pub fn kind(&self) -> RoleKind {
        match self.parts {
            JoinParts::Storage { .. } => RoleKind::Storage,
            JoinParts::Compute { .. } => RoleKind::Compute,
        }
    }

    /// A compute node's state; `None` for storage.
    #[must_use]
    pub fn state(&self) -> Option<NodeState> {
        match self.parts {
            JoinParts::Storage { .. } => None,
            JoinParts::Compute { state, .. } => Some(state),
        }
    }

    /// A storage process's role address; empty for compute.
    #[must_use]
    pub fn address(&self) -> &'a str {
        match self.parts {
            JoinParts::Storage { address, .. } => address,
            JoinParts::Compute { .. } => "",
        }
    }

    /// The number of partitions it hosts; 0 for compute.
    #[must_use]
    pub fn partition_count(&self) -> usize {
        match self.parts {
            JoinParts::Storage { partitions, .. } => record_count::<4>(partitions),
            JoinParts::Compute { .. } => 0,
        }
    }

    /// Partition `index`; `None` past the last.
    #[must_use]
    pub fn partition(&self, index: usize) -> Option<u32> {
        match self.parts {
            JoinParts::Storage { partitions, .. } => {
                record_at::<4>(partitions, index).map(|p| u32::from_le_bytes(*p))
            }
            JoinParts::Compute { .. } => None,
        }
    }

    /// A compute node's advertised address; empty for storage.
    #[must_use]
    pub fn advertised(&self) -> &'a str {
        match self.parts {
            JoinParts::Storage { .. } => "",
            JoinParts::Compute { advertised, .. } => advertised,
        }
    }

    /// A compute node's tags, ascending by their bytes; an empty list for storage.
    #[must_use]
    pub fn tags(&self) -> StringList<'a> {
        match self.parts {
            JoinParts::Storage { .. } => StringList::EMPTY,
            JoinParts::Compute { tags, .. } => tags,
        }
    }
}
