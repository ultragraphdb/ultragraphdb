/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! The checks of a list of compute nodes, `PROTOCOL.md` §5.4's Order line from the string lists on, shared by Nodes and
//! a Roster reply.

use ultragraphdb_core_body::{Sections, StringList};
use ultragraphdb_error_protocol::ProtocolError;

use crate::types::node_list::{NODE_SIZE, NodeList};
use crate::types::node_state::NodeState;
use crate::utils::body::read_string_list;
use crate::utils::constants::{ABSENT, NODE_TAGS_MAX, NODES_MAX, TAGS_MAX};
use crate::utils::fields::count;
use crate::utils::node_text::{is_advertised_address, is_tag};
use crate::utils::whole_records::whole_records;

/// `len` as the u64 a refusal names; a `usize` is at most 64 bits.
fn as_u64(len: usize) -> u64 {
    len as u64
}

impl<'a> NodeList<'a> {
    /// The list of `sections`, a body of `command`, checked in §5.4's order: the string lists (2, 3) and (4, 5);
    /// section 0 whole nodes, at least one (none allowed where `empty` holds) and at most 1,024; as many addresses as
    /// nodes; at most 256 tags; `self_index` below the nodes' count or [`ABSENT`], where it is given; section 1 whole
    /// u32s below the tags' count; each node; each address; each node's tags; the references ending with section 1;
    /// each tag.
    pub(crate) fn read(
        command: u16,
        sections: &Sections<'a, 6>,
        self_index: Option<u32>,
        empty: bool,
    ) -> Result<Self, ProtocolError> {
        let addresses = read_string_list(command, (2, 3), sections.get(2), sections.get(3))?;
        let tags = read_string_list(command, (4, 5), sections.get(4), sections.get(5))?;
        let nodes = whole_records::<NODE_SIZE>(command, 0, sections.get(0))?;
        let n = nodes.len();
        if (n == 0 && !empty) || n > NODES_MAX {
            let bound = if n == 0 { 1 } else { NODES_MAX };
            return Err(ProtocolError::count_mismatch(
                command,
                "nodes",
                as_u64(n),
                as_u64(bound),
            ));
        }
        if addresses.len() != n {
            return Err(ProtocolError::count_mismatch(
                command,
                "addresses",
                as_u64(addresses.len()),
                as_u64(n),
            ));
        }
        if tags.len() > TAGS_MAX {
            return Err(ProtocolError::count_mismatch(
                command,
                "tag strings",
                as_u64(tags.len()),
                as_u64(TAGS_MAX),
            ));
        }
        let limit = count(command, "nodes", n)?;
        if let Some(index) = self_index.filter(|index| *index != ABSENT && *index >= limit) {
            return Err(ProtocolError::field_value(command, "self", index.into()));
        }
        let references = read_references(command, sections.get(1), &tags)?;
        let list = Self {
            nodes: sections.get(0),
            references: sections.get(1),
            addresses,
            tags,
        };
        let summed = list.check_nodes(command, sections.offset(0), references)?;
        list.check_addresses(command)?;
        list.check_node_tags(command)?;
        if summed != references {
            return Err(ProtocolError::count_mismatch(
                command,
                "tags",
                as_u64(references),
                as_u64(summed),
            ));
        }
        list.check_tags(command)?;
        Ok(list)
    }

    /// Each node in order, at body offset `at` of section 0: bytes 11 to 15 zero; `address` its own index; `tags` where
    /// the node before's references end; `tag_count` 1 to 8 within the `references`; `state` 1 or 2. The references the
    /// nodes take.
    fn check_nodes(
        &self,
        command: u16,
        at: usize,
        references: usize,
    ) -> Result<usize, ProtocolError> {
        let mut end = 0usize;
        for index in 0..self.len() {
            let Some(record) = self.record(index) else {
                break;
            };
            if let Some(byte) = record.padding.iter().position(|byte| *byte != 0) {
                let offset = at
                    .saturating_add(index.saturating_mul(NODE_SIZE))
                    .saturating_add(11)
                    .saturating_add(byte);
                return Err(ProtocolError::padding_not_zero(command, offset));
            }
            let tag_count = usize::from(record.tag_count);
            let next = end.saturating_add(tag_count);
            // Lossless: a `usize` is at least 32 bits.
            let holds = record.address as usize == index
                && record.tags as usize == end
                && (1..=NODE_TAGS_MAX).contains(&tag_count)
                && next <= references
                && NodeState::from_number(record.state).is_some();
            if !holds {
                return Err(ProtocolError::field_value(command, "node", as_u64(index)));
            }
            end = next;
        }
        Ok(end)
    }

    /// Each address in its one encoding and above the one before by its bytes.
    fn check_addresses(&self, command: u16) -> Result<(), ProtocolError> {
        let mut before: Option<&str> = None;
        for (index, address) in self.addresses.iter().enumerate() {
            if !is_advertised_address(address) || before.is_some_and(|before| address <= before) {
                return Err(ProtocolError::field_value(
                    command,
                    "address",
                    as_u64(index),
                ));
            }
            before = Some(address);
        }
        Ok(())
    }

    /// Each node's tags ascending by their bytes without repeat.
    fn check_node_tags(&self, command: u16) -> Result<(), ProtocolError> {
        for index in 0..self.len() {
            let mut before: Option<&str> = None;
            for at in 0..self.tag_count(index) {
                let tag = self.tag(index, at).unwrap_or_default();
                if before.is_some_and(|before| tag <= before) {
                    return Err(ProtocolError::field_value(
                        command,
                        "node tags",
                        as_u64(index),
                    ));
                }
                before = Some(tag);
            }
        }
        Ok(())
    }

    /// Each tag well formed and referenced by a node.
    fn check_tags(&self, command: u16) -> Result<(), ProtocolError> {
        let mut referenced = [false; TAGS_MAX];
        for reference in whole_records::<4>(command, 1, self.references)? {
            // Lossless: a `usize` is at least 32 bits; every reference is below the tags' count, at most 256.
            if let Some(slot) = referenced.get_mut(u32::from_le_bytes(*reference) as usize) {
                *slot = true;
            }
        }
        for (index, tag) in self.tags.iter().enumerate() {
            if !is_tag(tag) || !referenced.get(index).copied().unwrap_or(false) {
                return Err(ProtocolError::field_value(command, "tag", as_u64(index)));
            }
        }
        Ok(())
    }
}

/// Section 1: whole u32s, each below the tags' count. Its number of references.
fn read_references(
    command: u16,
    bytes: &[u8],
    tags: &StringList<'_>,
) -> Result<usize, ProtocolError> {
    let references = whole_records::<4>(command, 1, bytes)?;
    let limit = count(command, "tag strings", tags.len())?;
    for (at, reference) in references.iter().enumerate() {
        let index = u32::from_le_bytes(*reference);
        if index >= limit {
            return Err(ProtocolError::index_out_of_range(
                command, 1, at, index, limit,
            ));
        }
    }
    Ok(references.len())
}
