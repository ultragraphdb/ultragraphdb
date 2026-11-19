/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! Lists of compute nodes drawn and laid out by hand for the laws of group 1 (`notes/laws.md`, L1.1 to L1.18), from
//! `PROTOCOL.md` §5.4: an advertised address of each host form, tags of `a` to `z`, `0` to `9` and `_`, a node of 16
//! bytes, the tag references and the two string lists. A drawn list is 0 to 16 nodes over 1 to 12 distinct tags.

use hegel::TestCase;
use hegel::generators as gs;
use ultragraphdb_protocol_wire::{Command, ComputeNode, NodeList, NodeState};

use crate::utils::layout::{frame, sections, u32s, within};

/// The bytes of a DNS name §5.4 allows.
const DNS: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789-.";

/// The bytes of a tag §5.4 allows.
const TAG: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789_";

/// `ABSENT`, a `self` naming no node.
pub const NONE: u32 = u32::MAX;

/// A node as drawn: its advertised address, its tags ascending by their bytes, and its state's number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drawn {
    pub address: String,
    pub tags: Vec<String>,
    pub state: u8,
}

/// `len` bytes drawn from `alphabet`.
pub fn drawn_text(tc: &TestCase, alphabet: &[u8], min: usize, max: usize) -> String {
    let picks: Vec<usize> = tc.draw(
        gs::vecs(gs::integers::<usize>().max_value(alphabet.len() - 1))
            .min_size(min)
            .max_size(max),
    );
    picks
        .iter()
        .filter_map(|at| alphabet.get(*at).map(|byte| char::from(*byte)))
        .collect()
}

/// A DNS name of 1 to `max` bytes beginning with a letter, so it is no IPv4 literal.
pub fn dns_name(tc: &TestCase, max: usize) -> String {
    format!("h{}", drawn_text(tc, DNS, 0, max - 1))
}

/// An IPv4 literal of four numbers without a leading zero, not the wildcard.
pub fn ipv4(tc: &TestCase) -> String {
    let mut numbers: Vec<usize> = (0..4).map(|_| within(tc, 0, 255)).collect();
    if numbers.iter().all(|n| *n == 0) {
        numbers[3] = 1;
    }
    numbers
        .iter()
        .map(usize::to_string)
        .collect::<Vec<_>>()
        .join(".")
}

/// An IPv6 literal in RFC 5952's form, in its brackets: `2001:db8::x`, its five zero groups the one run shortened.
pub fn ipv6(tc: &TestCase) -> String {
    format!("[2001:db8::{:x}]", within(tc, 1, 0xFFFF))
}

/// An advertised address of a drawn host form and a port of 1 to 65,535.
pub fn address(tc: &TestCase) -> String {
    let host = match within(tc, 0, 2) {
        0 => dns_name(tc, 24),
        1 => ipv4(tc),
        _ => ipv6(tc),
    };
    format!("tcp://{host}:{}", within(tc, 1, 65_535))
}

/// A tag of 1 to 8 bytes.
pub fn tag(tc: &TestCase) -> String {
    drawn_text(tc, TAG, 1, 8)
}

/// `min..=max` nodes over 1 to 12 distinct tags, each node 1 to 8 of them, at least `tags_min` where the pool allows,
/// ascending; the addresses distinct and ascending by their bytes.
pub fn list(tc: &TestCase, min: usize, max: usize, tags_min: usize) -> Vec<Drawn> {
    let mut pool: Vec<String> = (0..within(tc, tags_min.max(1), 12))
        .map(|_| tag(tc))
        .collect();
    pool.sort();
    pool.dedup();
    let mut spare = 0;
    while pool.len() < tags_min {
        let candidate = format!("zz{spare}");
        spare += 1;
        if !pool.contains(&candidate) {
            pool.push(candidate);
        }
    }
    pool.sort();
    let mut addresses: Vec<String> = (0..within(tc, min, max)).map(|_| address(tc)).collect();
    addresses.sort();
    addresses.dedup();
    while addresses.len() < min {
        addresses.push(format!("tcp://z{:02}:1", addresses.len()));
    }
    addresses
        .into_iter()
        .map(|address| {
            let most = pool.len().min(8);
            let count = within(tc, tags_min.min(most).max(1), most);
            let first = within(tc, 0, pool.len() - count);
            let mut tags: Vec<String> = pool.iter().skip(first).take(count).cloned().collect();
            tags.sort();
            Drawn {
                address,
                tags,
                state: if tc.draw(gs::booleans()) { 1 } else { 2 },
            }
        })
        .collect()
}

/// The tags `nodes` use, interned at their first use reading the nodes in order.
pub fn interned(nodes: &[Drawn]) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    for tag in nodes.iter().flat_map(|node| &node.tags) {
        if !tags.contains(tag) {
            tags.push(tag.clone());
        }
    }
    tags
}

/// The two sections of a string list holding `strings` (§4.3).
pub fn string_list(strings: &[String]) -> [Vec<u8>; 2] {
    let mut ends = Vec::new();
    let mut text = Vec::new();
    for string in strings {
        text.extend_from_slice(string.as_bytes());
        ends.extend_from_slice(&u32::try_from(text.len()).unwrap_or(u32::MAX).to_le_bytes());
    }
    [ends, text]
}

/// One node's 16 bytes.
pub fn record(address: u32, tags: u32, tag_count: u16, state: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(16);
    out.extend_from_slice(&address.to_le_bytes());
    out.extend_from_slice(&tags.to_le_bytes());
    out.extend_from_slice(&tag_count.to_le_bytes());
    out.push(state);
    out.extend_from_slice(&[0; 5]);
    out
}

/// Sections 0 to 5 of `nodes` with the tags `tags` in that order, each node's references into them.
pub fn layout_with(nodes: &[Drawn], tags: &[String]) -> Vec<Vec<u8>> {
    let mut records = Vec::new();
    let mut references: Vec<u32> = Vec::new();
    for (index, node) in nodes.iter().enumerate() {
        records.extend(record(
            u32::try_from(index).unwrap_or(u32::MAX),
            u32::try_from(references.len()).unwrap_or(u32::MAX),
            u16::try_from(node.tags.len()).unwrap_or(u16::MAX),
            node.state,
        ));
        for name in &node.tags {
            let at = tags.iter().position(|t| t == name).unwrap_or(tags.len());
            references.push(u32::try_from(at).unwrap_or(u32::MAX));
        }
    }
    let addresses: Vec<String> = nodes.iter().map(|node| node.address.clone()).collect();
    let [address_ends, address_text] = string_list(&addresses);
    let [tag_ends, tag_text] = string_list(tags);
    vec![
        records,
        u32s(&references),
        address_ends,
        address_text,
        tag_ends,
        tag_text,
    ]
}

/// Sections 0 to 5 of `nodes`, the tags interned at their first use.
pub fn layout(nodes: &[Drawn]) -> Vec<Vec<u8>> {
    layout_with(nodes, &interned(nodes))
}

/// The command header of a Nodes or a Roster: `version` at 0, `self` at 8.
pub fn list_header(version: u64, self_index: u32) -> [u8; 128] {
    let mut out = [0u8; 128];
    out[..8].copy_from_slice(&version.to_le_bytes());
    out[8..12].copy_from_slice(&self_index.to_le_bytes());
    out
}

/// The frame of `command` holding `fields` and `parts`, flagged `flags`.
pub fn list_frame(
    command: Command,
    fields: [u8; 128],
    parts: &[Vec<u8>],
    flags: u8,
) -> Option<Vec<u8>> {
    frame(command, fields, &sections(parts), flags)
}

/// `nodes` as the crate's owned nodes.
pub fn owned(nodes: &[Drawn]) -> Vec<ComputeNode> {
    nodes
        .iter()
        .map(|node| {
            let state = if node.state == 2 {
                NodeState::Draining
            } else {
                NodeState::Serving
            };
            ComputeNode::new(node.address.clone(), node.tags.clone(), state)
        })
        .collect()
}

/// Each node's address, tags and state's number, as a view's list reads them back.
pub fn as_read(nodes: &[Drawn]) -> Vec<(String, Vec<String>, u8)> {
    nodes
        .iter()
        .map(|node| (node.address.clone(), node.tags.clone(), node.state))
        .collect()
}

/// Each node of `list` as [`as_read`] gives a drawn one; `None` when a node cannot be read whole.
pub fn read_list(list: &NodeList<'_>) -> Option<Vec<(String, Vec<String>, u8)>> {
    (0..list.len())
        .map(|index| {
            let tags = (0..list.tag_count(index))
                .map(|at| list.tag(index, at).map(str::to_string))
                .collect::<Option<Vec<_>>>()?;
            Some((
                list.address(index)?.to_string(),
                tags,
                list.state(index)?.number(),
            ))
        })
        .collect()
}
