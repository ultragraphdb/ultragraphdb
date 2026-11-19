/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

mod node_list_read;

use ultragraphdb_core_body::{StringList, StringWriter, u32_bytes, write_sections};

use crate::types::compute_node::ComputeNode;
use crate::types::node_state::NodeState;
use crate::utils::whole_records::{record_at, record_count};

/// The size of one node in section 0.
pub(crate) const NODE_SIZE: usize = 16;

/// The list of compute nodes a Nodes frame or a Roster reply holds, read in place (`PROTOCOL.md` §5.4): sections 0 to 5
/// of either body, checked whole by its view.
///
/// | Section | Contents |
/// |---|---|
/// | 0 | nodes, 16 bytes each: `address` u32, its index in the addresses; `tags` u32, the index in section 1 of its first tag reference; `tag_count` u16, 1 to 8; `state` u8, 1 serving or 2 draining; 5 zero bytes |
/// | 1 | tag references, u32s, each an index into the tags |
/// | 2, 3 | addresses: a string list, interned in node order |
/// | 4, 5 | tags: a string list, interned at their first use |
// `Copy` over a cache line (Ultra rule 9): 96 bytes, four borrowed slices of the frame, copied as a view is, never on
// a per-entry path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NodeList<'a> {
    nodes: &'a [u8],
    references: &'a [u8],
    addresses: StringList<'a>,
    tags: StringList<'a>,
}

/// One node of section 0, as its 16 bytes hold it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct NodeRecord {
    pub(crate) address: u32,
    pub(crate) tags: u32,
    pub(crate) tag_count: u16,
    pub(crate) state: u8,
    pub(crate) padding: [u8; 5],
}

impl NodeRecord {
    pub(crate) fn decode(bytes: &[u8; NODE_SIZE]) -> Self {
        let [
            a0,
            a1,
            a2,
            a3,
            t0,
            t1,
            t2,
            t3,
            c0,
            c1,
            state,
            p0,
            p1,
            p2,
            p3,
            p4,
        ] = *bytes;
        Self {
            address: u32::from_le_bytes([a0, a1, a2, a3]),
            tags: u32::from_le_bytes([t0, t1, t2, t3]),
            tag_count: u16::from_le_bytes([c0, c1]),
            state,
            padding: [p0, p1, p2, p3, p4],
        }
    }
}

impl<'a> NodeList<'a> {
    /// The list of no node, a Roster request's.
    pub(crate) const EMPTY: Self = Self {
        nodes: &[],
        references: &[],
        addresses: StringList::EMPTY,
        tags: StringList::EMPTY,
    };

    /// The number of nodes.
    #[must_use]
    pub fn len(&self) -> usize {
        record_count::<NODE_SIZE>(self.nodes)
    }

    /// Whether the list holds no node: a Roster reply once the last node has left.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    fn record(&self, index: usize) -> Option<NodeRecord> {
        record_at::<NODE_SIZE>(self.nodes, index).map(NodeRecord::decode)
    }

    /// Node `index`'s advertised address; `None` past the last.
    #[must_use]
    pub fn address(&self, index: usize) -> Option<&'a str> {
        // Lossless: a `usize` is at least 32 bits.
        self.addresses.get(self.record(index)?.address as usize)
    }

    /// Node `index`'s state; `None` past the last.
    #[must_use]
    pub fn state(&self, index: usize) -> Option<NodeState> {
        NodeState::from_number(self.record(index)?.state)
    }

    /// The number of node `index`'s tags, 1 to 8; 0 past the last.
    #[must_use]
    pub fn tag_count(&self, index: usize) -> usize {
        self.record(index)
            .map_or(0, |record| usize::from(record.tag_count))
    }

    /// Node `index`'s tag `at`, its tags ascending by their bytes; `None` past the last node or tag.
    #[must_use]
    pub fn tag(&self, index: usize, at: usize) -> Option<&'a str> {
        let record = self.record(index)?;
        if at >= usize::from(record.tag_count) {
            return None;
        }
        // Lossless: a `usize` is at least 32 bits.
        let reference = record_at::<4>(self.references, (record.tags as usize).checked_add(at)?)?;
        self.tags.get(u32::from_le_bytes(*reference) as usize)
    }

    /// The nodes as owned values, in order.
    #[must_use]
    pub fn to_nodes(&self) -> Vec<ComputeNode> {
        (0..self.len())
            .filter_map(|index| {
                let tags = (0..self.tag_count(index))
                    .filter_map(|at| self.tag(index, at).map(str::to_string))
                    .collect();
                Some(ComputeNode::new(
                    self.address(index)?,
                    tags,
                    self.state(index)?,
                ))
            })
            .collect()
    }
}

/// Sections 0 to 5 of `nodes`, as a sender lays them out (`PROTOCOL.md` §4.7): each address in node order, its index
/// the node's, and the tags interned at their first use, reading the nodes in order. A node's tags are written as given,
/// so a body its view refuses is laid out as given and refused there.
pub(crate) fn write_list(nodes: &[ComputeNode]) -> Vec<u8> {
    let mut addresses = StringWriter::default();
    let mut tags = StringWriter::default();
    let mut records = Vec::with_capacity(nodes.len().saturating_mul(NODE_SIZE));
    let mut references: Vec<u32> = Vec::new();
    for node in nodes {
        let address = addresses.push(node.address());
        let first = u32::try_from(references.len()).unwrap_or(u32::MAX);
        references.extend(node.tags().iter().map(|tag| tags.intern(tag)));
        let count = u16::try_from(node.tags().len()).unwrap_or(u16::MAX);
        records.extend(address.to_le_bytes());
        records.extend(first.to_le_bytes());
        records.extend(count.to_le_bytes());
        records.push(node.state().number());
        records.extend([0u8; 5]);
    }
    let (address_ends, address_text) = addresses.sections();
    let (tag_ends, tag_text) = tags.sections();
    write_sections(
        &[],
        &[
            &records,
            &u32_bytes(&references),
            &address_ends,
            &address_text,
            &tag_ends,
            &tag_text,
        ],
    )
}
