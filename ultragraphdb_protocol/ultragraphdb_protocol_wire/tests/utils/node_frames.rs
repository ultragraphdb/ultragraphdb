/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! Nodes (27) and Roster (537) frames laid out by hand from `PROTOCOL.md` §5.4 and §13.26, independently of the crate,
//! as `generate_bodies.py` and `generate_roles.py` lay out their golden frames: a node of 16 bytes (`address` u32,
//! `tags` u32, `tag_count` u16, `state` u8, 5 zero bytes), the tag references, the addresses' and the tags' string
//! lists. Only the frame around the body is the crate's, `Header::encode_frame`, which the golden frames pin.

use ultragraphdb_protocol_wire::{ABSENT, Command, ComputeNode, Header, NodeState};
use ultragraphdb_tool_bdd::{Context, TestResult};

use crate::utils::golden_bodies::{CLUSTER, join_sections};

/// A node as the tests name it: its advertised address, its tags and its state's number.
pub type Listed<'a> = (&'a str, &'a [&'a str], u8);

/// The golden list, `generate_bodies.py`'s `NODES`: an IPv4 literal serving with two tags, an IPv6 literal serving
/// with one, a DNS name draining with two whose references descend by index while their tags ascend by bytes.
pub const GOLDEN_NODES: [Listed<'static>; 3] = [
    ("tcp://192.0.2.7:7080", &["high_memory", "query"], 1),
    ("tcp://[2001:db8::7]:7080", &["query"], 1),
    ("tcp://c1.db.example:7080", &["gpu", "query"], 2),
];

/// The golden list's version, 42.
pub const GOLDEN_VERSION: u64 = 42;

/// The golden Nodes frame's `self`, node 1.
pub const GOLDEN_SELF: u32 = 1;

/// `values` as little-endian u32s.
pub fn u32s(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

/// `len` as a u32; every list here is far below 4 GiB.
pub fn as_u32(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

/// The two sections of a string list (§4.3) holding `strings` in order.
pub fn string_list(strings: &[&str]) -> [Vec<u8>; 2] {
    let mut ends = Vec::new();
    let mut text = Vec::new();
    for string in strings {
        text.extend_from_slice(string.as_bytes());
        ends.extend_from_slice(&as_u32(text.len()).to_le_bytes());
    }
    [ends, text]
}

/// One node's 16 bytes.
pub fn node_record(address: u32, tags: u32, tag_count: u16, state: u8) -> Vec<u8> {
    let mut record = Vec::with_capacity(16);
    record.extend_from_slice(&address.to_le_bytes());
    record.extend_from_slice(&tags.to_le_bytes());
    record.extend_from_slice(&tag_count.to_le_bytes());
    record.push(state);
    record.extend_from_slice(&[0; 5]);
    record
}

/// Sections 0 to 5 holding `nodes` in the order given: addresses interned in node order, tags at their first use.
pub fn node_sections(nodes: &[Listed<'_>]) -> Vec<Vec<u8>> {
    let mut tags: Vec<&str> = Vec::new();
    let mut records = Vec::new();
    let mut references = Vec::new();
    for (index, (_, node_tags, state)) in nodes.iter().enumerate() {
        records.extend(node_record(
            as_u32(index),
            as_u32(references.len()),
            u16::try_from(node_tags.len()).unwrap_or(u16::MAX),
            *state,
        ));
        for tag in *node_tags {
            let at = tags.iter().position(|t| t == tag).unwrap_or_else(|| {
                tags.push(tag);
                tags.len() - 1
            });
            references.push(as_u32(at));
        }
    }
    let addresses: Vec<&str> = nodes.iter().map(|(address, _, _)| *address).collect();
    let [address_ends, address_text] = string_list(&addresses);
    let [tag_ends, tag_text] = string_list(&tags);
    vec![
        records,
        u32s(&references),
        address_ends,
        address_text,
        tag_ends,
        tag_text,
    ]
}

/// The command header of a Nodes or a Roster: `version` u64 at 0, `self` u32 at 8.
pub fn list_header(version: u64, self_index: u32) -> [u8; 128] {
    let mut header = [0u8; 128];
    header[..8].copy_from_slice(&version.to_le_bytes());
    header[8..12].copy_from_slice(&self_index.to_le_bytes());
    header
}

/// The frame of `command` holding `fields` and the six `sections`, on `stream` with `flags`.
///
/// # Errors
///
/// When the frame cannot be encoded.
pub fn list_frame(
    command: Command,
    fields: [u8; 128],
    sections: &[Vec<u8>],
    stream: u64,
    flags: u8,
) -> TestResult<Vec<u8>> {
    Header::new(CLUSTER, command)
        .with_stream(stream)
        .with_flags(flags)
        .with_command_header(fields)
        .encode_frame(&join_sections(&[], sections))
        .ok()
        .context("the frame encodes")
}

/// A Nodes frame of `nodes` at `version` naming `self_index`, on stream 0, unflagged.
///
/// # Errors
///
/// When the frame cannot be encoded.
pub fn nodes_frame(version: u64, self_index: u32, nodes: &[Listed<'_>]) -> TestResult<Vec<u8>> {
    list_frame(
        Command::Nodes,
        list_header(version, self_index),
        &node_sections(nodes),
        0,
        0,
    )
}

/// A Roster reply of `nodes` at `version`, `self` [`ABSENT`], on stream 63.
///
/// # Errors
///
/// When the frame cannot be encoded.
pub fn roster_frame(version: u64, nodes: &[Listed<'_>]) -> TestResult<Vec<u8>> {
    list_frame(
        Command::Roster,
        list_header(version, ABSENT),
        &node_sections(nodes),
        63,
        0,
    )
}

/// `nodes` as the crate's owned nodes; a state number no state has is taken as serving, for a builder's refusal tested
/// elsewhere.
pub fn owned(nodes: &[Listed<'_>]) -> Vec<ComputeNode> {
    nodes
        .iter()
        .map(|(address, tags, state)| {
            ComputeNode::new(
                *address,
                tags.iter().map(|tag| (*tag).to_string()).collect(),
                NodeState::from_number(*state).unwrap_or(NodeState::Serving),
            )
        })
        .collect()
}
