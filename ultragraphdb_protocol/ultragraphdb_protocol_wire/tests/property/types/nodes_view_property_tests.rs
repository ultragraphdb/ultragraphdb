/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! Nodes (27), `PROTOCOL.md` §5.4: laws L1.1, L1.7, L1.11, L1.16, L1.17 and L1.18 of
//! `openspec/changes/stage-5-9-compute-role/notes/laws.md`. Order: `flags` 0; unused bytes 12–127; `version`; sections;
//! the string lists; section 0 whole nodes, 1 to 1,024; the addresses; at most 256 tags; `self`; section 1 whole u32s
//! below the tags' count; each node; each address; each node's tags; the references ending with section 1; each tag.

use hegel::TestCase;
use hegel::generators as gs;
use ultragraphdb_error_protocol::ProtocolErrorEnum;
use ultragraphdb_protocol_wire::{BodyBuilder, Command, Header, Nodes, NodesView};

use crate::utils::layout::{
    CLUSTER, EPOCH_MAX, assert_builds_as_laid_out, built, count, field, nonzero_byte, outcome,
    read_back, reserved, section_length, viewed, within,
};
use crate::utils::node_lists::{
    Drawn, NONE, as_read, interned, layout, layout_with, list, list_frame, list_header, owned,
    read_list, string_list,
};

/// Command 27.
const NODES: u16 = 27;

/// The body offset of section 0 in a body of six sections: the table's 48 bytes.
const NODES_AT: usize = 48;

/// A drawn `self`: a node's index, or none.
fn drawn_self(tc: &TestCase, nodes: usize) -> u32 {
    if nodes == 0 || tc.draw(gs::booleans()) {
        NONE
    } else {
        u32::try_from(within(tc, 0, nodes - 1)).unwrap_or(NONE)
    }
}

/// L1.1: a Nodes of a drawn list of at least one node, a `version` of at least 1 and a drawn `self` is the bytes laid
/// out by hand, reads back to its fields, and builds again to the same bytes.
#[hegel::test]
fn test_a_nodes_round_trips(tc: TestCase) {
    let nodes = list(&tc, 1, 16, 1);
    let version = tc.draw(gs::integers::<u64>().min_value(1).max_value(EPOCH_MAX));
    let self_index = drawn_self(&tc, nodes.len());
    let expected = list_frame(
        Command::Nodes,
        list_header(version, self_index),
        &layout(&nodes),
        0,
    );
    let body = Nodes::new(version, self_index, owned(&nodes));
    assert!(expected.is_some());
    assert_eq!(built(&body).ok(), expected);
    let bytes = expected.unwrap_or_default();
    assert_eq!(
        viewed::<NodesView, _>(&bytes, |view| (
            view.version(),
            view.self_index(),
            read_list(&view.nodes())
        )),
        Ok((version, self_index, Some(as_read(&nodes))))
    );
    let again = read_back::<NodesView>(&bytes);
    assert_eq!(again, Some(body));
    assert_eq!(again.and_then(|rebuilt| built(&rebuilt).ok()), Some(bytes));
}

/// `len` rounded up to 8.
fn align8(len: usize) -> usize {
    len.div_ceil(8) * 8
}

/// The frame of a body of `len` bytes, laid out by hand: the header, the body, and a chunk table of 8 bytes a chunk
/// when the body takes more than one chunk of 3,840 then 4,096 bytes.
fn frame_len(len: usize) -> usize {
    let table = if len <= 3_840 {
        0
    } else {
        8 * (1 + (len - 3_840).div_ceil(4_096))
    };
    256 + len + table
}

/// L1.7: a list at its bounds in a drawn mix, up to 1,024 nodes, addresses up to 265 bytes, up to 8 tags a node out of
/// up to 256 tags of up to 32 bytes, builds a frame of the size laid out by hand, at most 524,288 bytes.
#[hegel::test(test_cases = 8)]
fn test_a_list_within_its_bounds_fits_one_frame(tc: TestCase) {
    let count = within(&tc, 1_000, 1_024);
    let tag_count = within(&tc, 200, 256);
    let tag_len = within(&tc, 1, 29);
    let tags: Vec<String> = (0..tag_count)
        .map(|t| format!("{t:03}{}", "t".repeat(tag_len)))
        .collect();
    let host_len = within(&tc, 200, 249);
    let per_node = within(&tc, 1, 8);
    let nodes: Vec<Drawn> = (0..count)
        .map(|n| {
            let mut mine: Vec<String> = (0..per_node)
                .filter_map(|k| tags.get((n * per_node + k) % tag_count).cloned())
                .collect();
            mine.sort();
            mine.dedup();
            Drawn {
                address: format!("tcp://{n:04}{}:65535", "h".repeat(host_len)),
                tags: mine,
                state: 1,
            }
        })
        .collect();
    let references: usize = nodes.iter().map(|node| node.tags.len()).sum();
    let used = interned(&nodes);
    let address_bytes: usize = nodes.iter().map(|node| node.address.len()).sum();
    let tag_bytes: usize = used.iter().map(String::len).sum();
    let body = [
        16 * count,
        4 * references,
        4 * count,
        address_bytes,
        4 * used.len(),
    ]
    .iter()
    .fold(48, |at, len| align8(at + len))
        + tag_bytes;
    let frame = built(&Nodes::new(1, NONE, owned(&nodes)));
    assert_eq!(frame.as_ref().map(Vec::len).ok(), Some(frame_len(body)));
    assert!(frame_len(body) <= 524_288, "{} bytes", frame_len(body));
}

/// A drawn list's laid-out sections and command header, and the frame they make; shared with Roster's laws.
pub struct Parts {
    pub fields: [u8; 128],
    pub sections: Vec<Vec<u8>>,
}

impl Parts {
    pub fn of(nodes: &[Drawn], version: u64, self_index: u32) -> Self {
        Self {
            fields: list_header(version, self_index),
            sections: layout(nodes),
        }
    }

    pub fn frame(&self, command: Command) -> Option<Vec<u8>> {
        list_frame(command, self.fields, &self.sections, 0)
    }

    /// The little-endian u32 at `at` of section `section`.
    fn u32_at(&self, section: usize, at: usize) -> u32 {
        self.sections
            .get(section)
            .and_then(|bytes| bytes.get(at..at + 4))
            .map_or(0, |bytes| {
                u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
            })
    }

    /// Section `section`'s bytes `at..` overwritten by `bytes`.
    fn put(&mut self, section: usize, at: usize, bytes: &[u8]) {
        if let Some(target) = self
            .sections
            .get_mut(section)
            .and_then(|s| s.get_mut(at..at + bytes.len()))
        {
            target.copy_from_slice(bytes);
        }
    }

    /// The string list of sections `ends` and `ends + 1` replaced by `strings`.
    fn strings(&mut self, ends: usize, strings: &[String]) {
        let [e, t] = string_list(strings);
        self.sections[ends] = e;
        self.sections[ends + 1] = t;
    }
}

/// One rule of a list's body, shared by Nodes and a Roster reply, broken in `parts` of `nodes`, and its refusal by
/// `command`. Rules 0 to 17 are those that follow `self` in §5.4's Order line.
pub fn break_list_rule(
    tc: &TestCase,
    command: u16,
    nodes: &[Drawn],
    parts: &mut Parts,
    rule: usize,
) -> ProtocolErrorEnum {
    let node = within(tc, 0, nodes.len() - 1);
    match rule {
        0..=4 => break_list_sections(tc, command, nodes, parts, rule),
        5..=10 => break_node_record(tc, command, nodes, parts, node, rule),
        _ => break_addresses_and_tags(tc, command, nodes, parts, node, rule),
    }
}

/// Rules 0 to 4 of [`break_list_rule`]: a section's length, the count of addresses or tag strings, or a tag reference
/// past the tags.
fn break_list_sections(
    tc: &TestCase,
    command: u16,
    nodes: &[Drawn],
    parts: &mut Parts,
    rule: usize,
) -> ProtocolErrorEnum {
    let n = nodes.len();
    let tags = interned(nodes);
    let references: usize = nodes.iter().map(|node| node.tags.len()).sum();
    let as64 = |value: usize| value as u64;
    match rule {
        0 => {
            let extra = within(tc, 1, 15);
            parts.sections[0].extend(vec![0xEE; extra]);
            section_length(command, 0, 16 * n + extra, 16)
        }
        1 => {
            let mut more: Vec<String> = nodes.iter().map(|node| node.address.clone()).collect();
            more.push("tcp://zzz:1".to_string());
            parts.strings(2, &more);
            count(command, "addresses", as64(n + 1), as64(n))
        }
        2 => {
            let mut more = tags.clone();
            more.extend((tags.len()..257).map(|t| format!("x{t:03}")));
            parts.strings(4, &more);
            count(command, "tag strings", 257, 256)
        }
        3 => {
            let extra = within(tc, 1, 3);
            parts.sections[1].extend(vec![0; extra]);
            section_length(command, 1, 4 * references + extra, 4)
        }
        _ => {
            let at = within(tc, 0, references - 1);
            let value = u32::try_from(tags.len() + within(tc, 0, 3)).unwrap_or(u32::MAX);
            parts.put(1, 4 * at, &value.to_le_bytes());
            ProtocolErrorEnum::IndexOutOfRange {
                command,
                section: 1,
                at,
                index: value,
                limit: u32::try_from(tags.len()).unwrap_or(u32::MAX),
            }
        }
    }
}

/// Rules 5 to 10 of [`break_list_rule`]: a field of the 16-byte record of `node`, or of the last node for rule 9.
fn break_node_record(
    tc: &TestCase,
    command: u16,
    nodes: &[Drawn],
    parts: &mut Parts,
    node: usize,
    rule: usize,
) -> ProtocolErrorEnum {
    let n = nodes.len();
    let as64 = |value: usize| value as u64;
    match rule {
        5 => {
            let byte = within(tc, 11, 15);
            parts.put(0, 16 * node + byte, &[nonzero_byte(tc)]);
            ProtocolErrorEnum::PaddingNotZero {
                command,
                offset: NODES_AT + 16 * node + byte,
            }
        }
        6 => {
            let other = u32::try_from((node + within(tc, 1, 1_000)) % (n + 1_000)).unwrap_or(0);
            parts.put(0, 16 * node, &other.to_le_bytes());
            field(command, "node", as64(node))
        }
        7 => {
            let start = parts.u32_at(0, 16 * node + 4);
            parts.put(0, 16 * node + 4, &(start + 1).to_le_bytes());
            field(command, "node", as64(node))
        }
        8 => {
            let tag_count: u16 = if tc.draw(gs::booleans()) { 0 } else { 9 };
            parts.put(0, 16 * node + 8, &tag_count.to_le_bytes());
            field(command, "node", as64(node))
        }
        9 => {
            let last = n - 1;
            let tag_count = u16::try_from(nodes[last].tags.len() + 1).unwrap_or(u16::MAX);
            parts.put(0, 16 * last + 8, &tag_count.to_le_bytes());
            field(command, "node", as64(last))
        }
        _ => {
            let state = if tc.draw(gs::booleans()) {
                0
            } else {
                u8::try_from(within(tc, 3, 255)).unwrap_or(3)
            };
            parts.put(0, 16 * node + 10, &[state]);
            field(command, "node", as64(node))
        }
    }
}

/// Rules 11 to 16 of [`break_list_rule`]: an address's form or order, `node`'s tag references, the references' count,
/// or a tag's form or order.
fn break_addresses_and_tags(
    tc: &TestCase,
    command: u16,
    nodes: &[Drawn],
    parts: &mut Parts,
    node: usize,
    rule: usize,
) -> ProtocolErrorEnum {
    let n = nodes.len();
    let tags = interned(nodes);
    let references: usize = nodes.iter().map(|drawn| drawn.tags.len()).sum();
    let addresses: Vec<String> = nodes.iter().map(|drawn| drawn.address.clone()).collect();
    let as64 = |value: usize| value as u64;
    match rule {
        11 => {
            let mut changed = addresses.clone();
            changed[node].push('/');
            parts.strings(2, &changed);
            field(command, "address", as64(node))
        }
        12 => {
            let mut changed = addresses.clone();
            let at = if n > 1 { within(tc, 1, n - 1) } else { 0 };
            if at == 0 {
                // One node: an address breaking the form stands in for an order a single node cannot break.
                changed[0] = "tcp://".to_string();
            } else {
                changed[at] = changed[at - 1].clone();
            }
            parts.strings(2, &changed);
            field(command, "address", as64(at))
        }
        13 => {
            let first = nodes[..node]
                .iter()
                .map(|earlier| earlier.tags.len())
                .sum::<usize>();
            let a = parts.u32_at(1, 4 * first);
            let b = parts.u32_at(1, 4 * first + 4);
            if tc.draw(gs::booleans()) {
                parts.put(1, 4 * first, &b.to_le_bytes());
                parts.put(1, 4 * first + 4, &a.to_le_bytes());
            } else {
                parts.put(1, 4 * first + 4, &a.to_le_bytes());
            }
            field(command, "node tags", as64(node))
        }
        14 => {
            parts.sections[1].extend(0u32.to_le_bytes());
            count(command, "tags", as64(references + 1), as64(references))
        }
        15 => {
            let at = within(tc, 0, tags.len() - 1);
            let mut changed = tags.clone();
            changed[at].push('-');
            parts.strings(4, &changed);
            field(command, "tag", as64(at))
        }
        _ => {
            let mut more = tags.clone();
            more.push("zzzzzzzzz".to_string());
            parts.strings(4, &more);
            field(command, "tag", as64(tags.len()))
        }
    }
}

/// L1.11: a Nodes with one drawn rule of its Order line broken is refused with that rule's refusal and its index.
#[hegel::test]
fn test_a_nodes_breaking_one_rule_is_refused_with_that_rule(tc: TestCase) {
    let nodes = list(&tc, 1, 12, 2);
    let mut parts = Parts::of(&nodes, within(&tc, 1, 1_000) as u64, NONE);
    let refusal = match within(&tc, 0, 21) {
        0 => {
            let at = within(&tc, 12, 127);
            parts.fields[at] = nonzero_byte(&tc);
            reserved(at)
        }
        1 => {
            parts.fields[..8].copy_from_slice(&0u64.to_le_bytes());
            field(NODES, "version", 0)
        }
        2 => {
            parts.sections = layout(&[]);
            count(NODES, "nodes", 0, 1)
        }
        3 => {
            let many: Vec<Drawn> = (0..1_025)
                .map(|n| Drawn {
                    address: format!("tcp://n{n:05}:1"),
                    tags: vec!["q".to_string()],
                    state: 1,
                })
                .collect();
            parts.sections = layout(&many);
            count(NODES, "nodes", 1_025, 1_024)
        }
        4 => {
            let past = nodes.len() + within(&tc, 0, 5);
            let value = u32::try_from(past).unwrap_or(0);
            parts.fields[8..12].copy_from_slice(&value.to_le_bytes());
            field(NODES, "self", value.into())
        }
        rule => break_list_rule(&tc, NODES, &nodes, &mut parts, rule - 5),
    };
    let laid = parts.frame(Command::Nodes);
    assert!(laid.is_some());
    assert_eq!(
        outcome::<NodesView>(&laid.unwrap_or_default()),
        Err(refusal)
    );
}

/// The ranked rules L1.16 draws two of, each breaking bytes no other touches: its rank is its place in the Order line.
fn break_ranked(
    tc: &TestCase,
    command: u16,
    nodes: &[Drawn],
    parts: &mut Parts,
    rank: usize,
    roster: bool,
) -> ProtocolErrorEnum {
    let n = nodes.len();
    let node = within(tc, 0, n - 1);
    let as64 = |value: usize| value as u64;
    match (rank, roster) {
        (0, _) => {
            let at = within(tc, 12, 127);
            parts.fields[at] = nonzero_byte(tc);
            reserved(at)
        }
        (1, false) | (2, true) => {
            parts.fields[..8].copy_from_slice(&0u64.to_le_bytes());
            field(command, "version", 0)
        }
        (2, false) => {
            let value = u32::try_from(n).unwrap_or(0);
            parts.fields[8..12].copy_from_slice(&value.to_le_bytes());
            field(command, "self", value.into())
        }
        (1, true) => {
            parts.fields[8..12].copy_from_slice(&0u32.to_le_bytes());
            field(command, "self", 0)
        }
        (3, _) => break_list_rule(tc, command, nodes, parts, 10),
        (4, _) => {
            let mut changed: Vec<String> = nodes.iter().map(|d| d.address.clone()).collect();
            changed[node].push('/');
            parts.strings(2, &changed);
            field(command, "address", as64(node))
        }
        (5, _) => {
            let first = nodes[..node]
                .iter()
                .map(|earlier| earlier.tags.len())
                .sum::<usize>();
            let a = parts.u32_at(1, 4 * first);
            let b = parts.u32_at(1, 4 * first + 4);
            parts.put(1, 4 * first, &b.to_le_bytes());
            parts.put(1, 4 * first + 4, &a.to_le_bytes());
            field(command, "node tags", as64(node))
        }
        (6, _) => break_list_rule(tc, command, nodes, parts, 14),
        _ => break_list_rule(tc, command, nodes, parts, 15),
    }
}

/// L1.16 for a Nodes or a Roster reply: with two distinct ranked rules broken, the refusal is the earlier rule's.
pub fn two_rules_refused_with_the_earlier(tc: &TestCase, roster: bool) {
    let (command, code) = if roster {
        (Command::Roster, 537)
    } else {
        (Command::Nodes, NODES)
    };
    let nodes = list(tc, 1, 10, 2);
    let self_index = if roster {
        NONE
    } else {
        drawn_self(tc, nodes.len())
    };
    let mut parts = Parts::of(&nodes, within(tc, 1, 1_000) as u64, self_index);
    let first = within(tc, 0, 6);
    let second = within(tc, first + 1, 7);
    let _later = break_ranked(tc, code, &nodes, &mut parts, second, roster);
    let earlier = break_ranked(tc, code, &nodes, &mut parts, first, roster);
    let laid = parts.frame(command);
    assert!(laid.is_some());
    let bytes = laid.unwrap_or_default();
    let refused = if roster {
        outcome::<ultragraphdb_protocol_wire::RosterView>(&bytes)
    } else {
        outcome::<NodesView>(&bytes)
    };
    assert_eq!(refused, Err(earlier));
}

/// L1.16: a Nodes with two rules of its Order line broken is refused with the earlier one's refusal.
#[hegel::test]
fn test_a_nodes_breaking_two_rules_is_refused_with_the_earlier(tc: TestCase) {
    two_rules_refused_with_the_earlier(&tc, false);
}

/// A drawn list with at most one rule a builder's owned fields can break: an address out of order or malformed, a node's
/// tags out of order, repeated, malformed, none or nine.
pub fn drawn_for_builder(tc: &TestCase) -> Vec<Drawn> {
    let mut nodes = list(tc, 1, 8, 2);
    let node = within(tc, 0, nodes.len() - 1);
    match within(tc, 0, 7) {
        1 if nodes.len() > 1 => nodes.swap(node.max(1) - 1, node.max(1)),
        2 => nodes[node].address.push('/'),
        3 => nodes[node].tags.reverse(),
        4 => {
            let first = nodes[node].tags[0].clone();
            nodes[node].tags[1] = first;
        }
        5 => nodes[node].tags[0].push('-'),
        6 => nodes[node].tags.clear(),
        7 => {
            nodes[node].tags = (1..=9).map(|t| format!("t{t}")).collect();
        }
        _ => (),
    }
    nodes
}

/// L1.17: the builder refuses exactly when the view refuses the same fields laid out by hand, and with the same
/// refusal: a `version` of 0, a `self` past the nodes, an empty list, or one broken rule of the owned nodes.
#[hegel::test]
fn test_a_nodes_builder_refuses_what_its_view_refuses(tc: TestCase) {
    let nodes = if tc.draw(gs::booleans()) {
        drawn_for_builder(&tc)
    } else {
        Vec::new()
    };
    let version = if tc.draw(gs::booleans()) {
        0
    } else {
        within(&tc, 1, 1_000) as u64
    };
    let self_index = if tc.draw(gs::booleans()) {
        u32::try_from(nodes.len()).unwrap_or(0)
    } else {
        drawn_self(&tc, nodes.len())
    };
    let laid = list_frame(
        Command::Nodes,
        list_header(version, self_index),
        &layout(&nodes),
        0,
    );
    let body = Nodes::new(version, self_index, owned(&nodes));
    assert_builds_as_laid_out::<_, NodesView>(&body, &laid);
    let flagged = body.frame(Header::new(CLUSTER, Command::Nodes).with_flags(1));
    assert_eq!(
        flagged.map_err(|refusal| refusal.0).err(),
        Some(field(NODES, "flags", 1))
    );
}

/// L1.18: a Nodes whose tag strings are interned in a drawn order, every reference rewritten to follow its tag, reads
/// the same nodes, each with the same tags and state.
#[hegel::test]
fn test_the_tags_interning_order_changes_nothing(tc: TestCase) {
    let nodes = list(&tc, 1, 12, 1);
    let mut tags = interned(&nodes);
    let keys: Vec<u64> = tags
        .iter()
        .map(|_| tc.draw(gs::integers::<u64>()))
        .collect();
    let mut order: Vec<usize> = (0..tags.len()).collect();
    order.sort_by_key(|at| keys[*at]);
    tags = order.iter().map(|at| tags[*at].clone()).collect();
    let laid = list_frame(
        Command::Nodes,
        list_header(1, NONE),
        &layout_with(&nodes, &tags),
        0,
    );
    assert!(laid.is_some());
    assert_eq!(
        viewed::<NodesView, _>(&laid.unwrap_or_default(), |view| read_list(&view.nodes())),
        Ok(Some(as_read(&nodes)))
    );
}
