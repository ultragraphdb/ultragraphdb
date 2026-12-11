/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! Nodes (27), `PROTOCOL.md` §5.4, in its Order line's order: cases C1.17 to C1.55 and C1.57 of
//! `openspec/changes/stage-5-9-compute-role/notes/corner-cases.md`, and the settled item 15, a Nodes flagged `LAST`.
//! Every frame is laid out by hand in `utils/node_frames.rs`; a body offset is the section table's 48 bytes plus the
//! byte's place in section 0.

use ultragraphdb_error_protocol::ProtocolError;
use ultragraphdb_protocol_wire::{ABSENT, BodyView, Command, NodeState, NodesView};
use ultragraphdb_tool_bdd::{Context, TestResult};

use crate::utils::golden_bodies::{frame_of, golden, view_any};
use crate::utils::node_frames::{
    GOLDEN_NODES, GOLDEN_SELF, GOLDEN_VERSION, Listed, as_u32, list_frame, list_header,
    node_sections, nodes_frame, string_list, u32s,
};

/// Command 27.
const NODES: u16 = 27;

/// The golden list's six sections.
fn golden_sections() -> Vec<Vec<u8>> {
    node_sections(&GOLDEN_NODES)
}

/// A Nodes frame of `sections` under the golden version and `self`.
fn framed(sections: &[Vec<u8>]) -> TestResult<Vec<u8>> {
    list_frame(
        Command::Nodes,
        list_header(GOLDEN_VERSION, GOLDEN_SELF),
        sections,
        0,
        0,
    )
}

/// The golden sections with section 0's byte `at` of node `node` set to `value`.
fn with_node_byte(node: usize, at: usize, value: u8) -> TestResult<Vec<u8>> {
    let mut sections = golden_sections();
    *sections
        .first_mut()
        .and_then(|records| records.get_mut(16 * node + at))
        .context("the node's byte")? = value;
    framed(&sections)
}

/// The refusal of `frame` by the view.
fn refusal(frame: &[u8]) -> TestResult<ProtocolError> {
    NodesView::from_frame(&frame_of(frame)?)
        .err()
        .context("a refusal")
}

/// A node as a view reads it: its address, its tags and its state.
type ReadNode = (String, Vec<String>, Option<NodeState>);

/// Each node's address, tags and state as `frame`'s view reads them.
fn read(frame: &[u8]) -> TestResult<Vec<ReadNode>> {
    let view = NodesView::from_frame(&frame_of(frame)?)?;
    let nodes = view.nodes();
    (0..nodes.len())
        .map(|index| {
            let address = nodes.address(index).context("an address")?.to_string();
            let tags = (0..nodes.tag_count(index))
                .map(|at| nodes.tag(index, at).map(str::to_string))
                .collect::<Option<Vec<_>>>()
                .context("the tags")?;
            Ok((address, tags, nodes.state(index)))
        })
        .collect()
}

/// `nodes` as the view should read them back.
fn expected(nodes: &[Listed<'_>]) -> Vec<ReadNode> {
    nodes
        .iter()
        .map(|(address, tags, state)| {
            (
                (*address).to_string(),
                tags.iter().map(|tag| (*tag).to_string()).collect(),
                match state {
                    1 => Some(NodeState::Serving),
                    2 => Some(NodeState::Draining),
                    _ => None,
                },
            )
        })
        .collect()
}

/// C1.57: the golden frame reads to `generate_bodies.py`'s list, version 42 and `self` 1, and builds again to the
/// same bytes.
#[test]
fn test_the_golden_nodes_reads_its_list() -> TestResult {
    let bytes = golden("nodes")?.bytes()?;
    let view = NodesView::from_frame(&frame_of(&bytes)?)?;
    assert_eq!(
        (view.version(), view.self_index()),
        (GOLDEN_VERSION, GOLDEN_SELF)
    );
    assert_eq!(read(&bytes)?, expected(&GOLDEN_NODES));
    let nodes = view.nodes();
    assert_eq!(
        (nodes.address(3), nodes.state(3), nodes.tag_count(3)),
        (None, None, 0)
    );
    assert_eq!(nodes.tag(2, 2), None);
    assert_eq!(view_any(&bytes)?, Ok(()));
    Ok(())
}

/// Settled item 15: a Nodes flagged `LAST` is refused with `FieldValue` `"flags"`, before every other rule.
#[test]
fn test_a_flagged_nodes_is_refused() -> TestResult {
    let flagged = list_frame(
        Command::Nodes,
        list_header(0, GOLDEN_SELF),
        &golden_sections(),
        0,
        1,
    )?;
    assert_eq!(
        refusal(&flagged)?,
        ProtocolError::field_value(NODES, "flags", 1)
    );
    Ok(())
}

/// C1.17, C1.51: an unused byte, 12 or 127, is refused at its frame offset, before `version`.
#[test]
fn test_an_unused_byte_is_refused_first() -> TestResult {
    for (at, offset) in [(12, 140), (127, 255)] {
        let mut fields = list_header(0, GOLDEN_SELF);
        fields[at] = 1;
        let frame = list_frame(Command::Nodes, fields, &golden_sections(), 0, 0)?;
        assert_eq!(refusal(&frame)?, ProtocolError::reserved_not_zero(offset));
    }
    Ok(())
}

/// C1.18, C1.19: `version` 0 and past 2⁴² − 1 are refused; 1 and 2⁴² − 1 are read.
#[test]
fn test_the_version_is_an_epoch_of_at_least_one() -> TestResult {
    for version in [0, 1 << 42] {
        let frame = nodes_frame(version, GOLDEN_SELF, &GOLDEN_NODES)?;
        assert_eq!(
            refusal(&frame)?,
            ProtocolError::field_value(NODES, "version", version)
        );
    }
    for version in [1, (1 << 42) - 1] {
        let frame = nodes_frame(version, GOLDEN_SELF, &GOLDEN_NODES)?;
        assert_eq!(
            NodesView::from_frame(&frame_of(&frame)?)?.version(),
            version
        );
    }
    Ok(())
}

/// C1.20: a body of five or seven sections, all empty: five leave 40 bytes where the table needs 48; seven put
/// section 0 at 56, where six put it at 48.
#[test]
fn test_a_body_of_another_section_count_is_refused() -> TestResult {
    let five = list_frame(
        Command::Nodes,
        list_header(1, ABSENT),
        &vec![Vec::new(); 5],
        0,
        0,
    )?;
    assert_eq!(
        refusal(&five)?,
        ProtocolError::body_too_short(NODES, 40, 48)
    );
    let seven = list_frame(
        Command::Nodes,
        list_header(1, ABSENT),
        &vec![Vec::new(); 7],
        0,
        0,
    )?;
    assert_eq!(
        refusal(&seven)?,
        ProtocolError::section_offset(NODES, 0, 56, 48)
    );
    Ok(())
}

/// C1.21, C1.13: the addresses' `ends` of 5 bytes, an end past the text, and the tags' text not UTF-8, refused as
/// §4.3 states, the addresses' list before the tags'.
#[test]
fn test_the_string_lists_are_read_as_section_4_3_states() -> TestResult {
    let mut sections = golden_sections();
    sections[2].push(0);
    assert_eq!(
        refusal(&framed(&sections)?)?,
        ProtocolError::section_length(NODES, 2, 13, 4)
    );
    let mut end_past_text = golden_sections();
    let text = as_u32(end_past_text[3].len());
    end_past_text[2][8..12].copy_from_slice(&(text + 1).to_le_bytes());
    assert_eq!(
        refusal(&framed(&end_past_text)?)?,
        ProtocolError::index_out_of_range(NODES, 2, 2, text + 1, text)
    );
    let mut tags_not_utf8 = golden_sections();
    // "high_memory" is the first tag: its byte 0 made 0xFF.
    tags_not_utf8[5][0] = 0xFF;
    assert_eq!(
        refusal(&framed(&tags_not_utf8)?)?,
        ProtocolError::not_utf8(NODES, 5, 0)
    );
    Ok(())
}

/// C1.22: section 0 not a whole number of 16-byte nodes.
#[test]
fn test_section_0_holds_whole_nodes() -> TestResult {
    for len in [15, 17, 24] {
        let mut sections = golden_sections();
        sections[0].resize(len, 0);
        assert_eq!(
            refusal(&framed(&sections)?)?,
            ProtocolError::section_length(NODES, 0, len, 16)
        );
    }
    Ok(())
}

/// C1.23, C1.24, C1.52: no node, against 1, and 1,025 nodes, against 1,024; an empty list before a bad `self`.
#[test]
fn test_a_list_holds_one_to_1024_nodes() -> TestResult {
    let empty = nodes_frame(1, 0, &[])?;
    assert_eq!(
        refusal(&empty)?,
        ProtocolError::count_mismatch(NODES, "nodes", 0, 1)
    );
    let names: Vec<String> = (0..1_025).map(|n| format!("tcp://n{n:05}:1")).collect();
    let past: Vec<Listed<'_>> = names
        .iter()
        .map(|name| (name.as_str(), &["query"][..], 1))
        .collect();
    assert_eq!(
        refusal(&nodes_frame(1, ABSENT, &past)?)?,
        ProtocolError::count_mismatch(NODES, "nodes", 1_025, 1_024)
    );
    Ok(())
}

/// C1.25: one node and 1,024 nodes are read.
#[test]
fn test_one_and_1024_nodes_are_read() -> TestResult {
    let names: Vec<String> = (0..1_024).map(|n| format!("tcp://n{n:05}:1")).collect();
    let most: Vec<Listed<'_>> = names
        .iter()
        .map(|name| (name.as_str(), &["query"][..], 1))
        .collect();
    assert_eq!(read(&nodes_frame(1, ABSENT, &most)?)?.len(), 1_024);
    let one = [("tcp://h:1", &["query"][..], 2)];
    assert_eq!(read(&nodes_frame(1, 0, &one)?)?, expected(&one));
    Ok(())
}

/// C1.26: as many addresses as nodes: three nodes with two addresses, and with four.
#[test]
fn test_each_node_has_one_address() -> TestResult {
    for addresses in [
        vec!["tcp://192.0.2.7:7080", "tcp://[2001:db8::7]:7080"],
        vec![
            "tcp://192.0.2.7:7080",
            "tcp://[2001:db8::7]:7080",
            "tcp://c1.db.example:7080",
            "tcp://d:1",
        ],
    ] {
        let mut sections = golden_sections();
        let [ends, text] = string_list(&addresses);
        sections[2] = ends;
        sections[3] = text;
        assert_eq!(
            refusal(&framed(&sections)?)?,
            ProtocolError::count_mismatch(NODES, "addresses", addresses.len() as u64, 3)
        );
    }
    Ok(())
}

/// `count` nodes of eight tags each out of `count * 8` distinct tags `t000` up, each node's ascending.
fn tagged(count: usize) -> (Vec<String>, Vec<Vec<String>>) {
    let names = (0..count).map(|n| format!("tcp://n{n:03}:1")).collect();
    let tags = (0..count)
        .map(|n| (0..8).map(|t| format!("t{:03}", n * 8 + t)).collect())
        .collect();
    (names, tags)
}

/// The listed nodes of `names` and `tags`, serving.
fn listed<'a>(names: &'a [String], tags: &'a [Vec<&'a str>]) -> Vec<Listed<'a>> {
    names
        .iter()
        .zip(tags)
        .map(|(name, tags)| (name.as_str(), tags.as_slice(), 1))
        .collect()
}

/// C1.27, C1.28: 256 tag strings, each referenced, are read; 257 are refused, against 256.
#[test]
fn test_a_list_holds_at_most_256_tags() -> TestResult {
    let (names, tags) = tagged(32);
    let borrowed: Vec<Vec<&str>> = tags
        .iter()
        .map(|node| node.iter().map(String::as_str).collect())
        .collect();
    let frame = nodes_frame(1, ABSENT, &listed(&names, &borrowed))?;
    assert_eq!(read(&frame)?.len(), 32);
    let mut sections = node_sections(&listed(&names, &borrowed));
    let [mut ends, mut text] = [sections[4].clone(), sections[5].clone()];
    text.extend_from_slice(b"spare");
    ends.extend_from_slice(&as_u32(text.len()).to_le_bytes());
    sections[4] = ends;
    sections[5] = text;
    let past = list_frame(Command::Nodes, list_header(1, ABSENT), &sections, 0, 0)?;
    assert_eq!(
        refusal(&past)?,
        ProtocolError::count_mismatch(NODES, "tag strings", 257, 256)
    );
    Ok(())
}

/// C1.29, C1.30: `self` at the nodes' count or 2³² − 2 is refused; 0, the last node and `ABSENT` are read.
#[test]
fn test_self_names_a_node_or_none() -> TestResult {
    for self_index in [3, u32::MAX - 1] {
        let frame = nodes_frame(GOLDEN_VERSION, self_index, &GOLDEN_NODES)?;
        assert_eq!(
            refusal(&frame)?,
            ProtocolError::field_value(NODES, "self", self_index.into())
        );
    }
    // Phase 3: one node of two tags, so `self` is held to the nodes' count and not the tags'.
    let one = [("tcp://a:1", &["gpu", "query"][..], 1)];
    assert_eq!(
        refusal(&nodes_frame(1, 1, &one)?)?,
        ProtocolError::field_value(NODES, "self", 1)
    );
    assert_eq!(
        NodesView::from_frame(&frame_of(&nodes_frame(1, 0, &one)?)?)?.self_index(),
        0
    );
    for self_index in [0, 2, ABSENT] {
        let frame = nodes_frame(GOLDEN_VERSION, self_index, &GOLDEN_NODES)?;
        assert_eq!(
            NodesView::from_frame(&frame_of(&frame)?)?.self_index(),
            self_index
        );
    }
    Ok(())
}

/// C1.31, C1.32: section 1 not whole u32s, and a reference at the tags' count, at reference 0 and at reference 2.
#[test]
fn test_each_reference_names_a_tag() -> TestResult {
    for len in [3, 5, 6] {
        let mut sections = golden_sections();
        sections[1].resize(len, 0);
        assert_eq!(
            refusal(&framed(&sections)?)?,
            ProtocolError::section_length(NODES, 1, len, 4)
        );
    }
    for at in [0, 2] {
        let mut sections = golden_sections();
        sections[1][4 * at..4 * at + 4].copy_from_slice(&3u32.to_le_bytes());
        assert_eq!(
            refusal(&framed(&sections)?)?,
            ProtocolError::index_out_of_range(NODES, 1, at, 3, 3)
        );
    }
    // Phase 3: the golden list holds as many tags as nodes, three; one node of two tags tells the two counts apart.
    let one = [("tcp://a:1", &["gpu", "query"][..], 1)];
    let mut sections = node_sections(&one);
    sections[1][4..8].copy_from_slice(&2u32.to_le_bytes());
    let frame = list_frame(Command::Nodes, list_header(1, ABSENT), &sections, 0, 0)?;
    assert_eq!(
        refusal(&frame)?,
        ProtocolError::index_out_of_range(NODES, 1, 1, 2, 2)
    );
    Ok(())
}

/// C1.33: a node's byte 11 or 15 nonzero, at its body offset: node 0's bytes at 59 and 63.
#[test]
fn test_a_nodes_padding_is_zero() -> TestResult {
    for (at, offset) in [(11, 59), (15, 63)] {
        assert_eq!(
            refusal(&with_node_byte(0, at, 1)?)?,
            ProtocolError::padding_not_zero(NODES, offset)
        );
    }
    Ok(())
}

/// C1.34, C1.35: a node's `address` not its index, and its `tags` not where the node before's references end.
#[test]
fn test_a_nodes_address_and_tags_follow_the_node_before() -> TestResult {
    for (node, at, value) in [(1, 0, 0), (0, 0, 1), (0, 4, 1), (1, 4, 1)] {
        assert_eq!(
            refusal(&with_node_byte(node, at, value)?)?,
            ProtocolError::field_value(NODES, "node", node as u64)
        );
    }
    Ok(())
}

/// C1.36, C1.37, C1.38: `tag_count` 0 or 9 is refused, and a last node's references past section 1.
#[test]
fn test_a_node_holds_one_to_eight_tags_within_section_1() -> TestResult {
    for count in [0, 9] {
        assert_eq!(
            refusal(&with_node_byte(0, 8, count)?)?,
            ProtocolError::field_value(NODES, "node", 0)
        );
    }
    assert_eq!(
        refusal(&with_node_byte(2, 8, 3)?)?,
        ProtocolError::field_value(NODES, "node", 2)
    );
    Ok(())
}

/// C1.37: a node of one tag and a node of eight are read.
#[test]
fn test_one_and_eight_tags_are_read() -> TestResult {
    let eight = ["a", "b", "c", "d", "e", "f", "g", "h"];
    let nodes = [
        ("tcp://a:1", &["query"][..], 1),
        ("tcp://b:1", &eight[..], 1),
    ];
    assert_eq!(read(&nodes_frame(1, ABSENT, &nodes)?)?, expected(&nodes));
    Ok(())
}

/// C1.39, C1.40: `state` 0, 3 and 255 are refused; 1 and 2 are read.
#[test]
fn test_a_node_is_serving_or_draining() -> TestResult {
    for state in [0, 3, 255] {
        assert_eq!(
            refusal(&with_node_byte(1, 10, state)?)?,
            ProtocolError::field_value(NODES, "node", 1)
        );
    }
    let states = read(&golden("nodes")?.bytes()?)?
        .into_iter()
        .map(|(_, _, state)| state)
        .collect::<Vec<_>>();
    assert_eq!(
        states,
        [
            Some(NodeState::Serving),
            Some(NodeState::Serving),
            Some(NodeState::Draining)
        ]
    );
    Ok(())
}

/// C1.41, C1.42, C1.43: an address not `tcp://host:port`, at node 0 and at node 2; two nodes of one address; an
/// address below the one before.
#[test]
fn test_each_address_is_well_formed_and_above_the_one_before() -> TestResult {
    let cases: [(&[&str], u64); 4] = [
        (&["unix:///c.sock", "unix:///d.sock", "unix:///e.sock"], 0),
        (
            &[
                "tcp://192.0.2.7:7080",
                "tcp://[2001:db8::7]:7080",
                "unix:///e.sock",
            ],
            2,
        ),
        (
            &[
                "tcp://192.0.2.7:7080",
                "tcp://192.0.2.7:7080",
                "tcp://c1.db.example:7080",
            ],
            1,
        ),
        (
            &[
                "tcp://[2001:db8::7]:7080",
                "tcp://192.0.2.7:7080",
                "tcp://c1.db.example:7080",
            ],
            1,
        ),
    ];
    for (addresses, index) in cases {
        let mut sections = golden_sections();
        let [ends, text] = string_list(addresses);
        sections[2] = ends;
        sections[3] = text;
        assert_eq!(
            refusal(&framed(&sections)?)?,
            ProtocolError::field_value(NODES, "address", index),
            "{addresses:?}"
        );
    }
    Ok(())
}

/// C1.44: the order is of the addresses' UTF-8 bytes: `tcp://a:10` before `tcp://a:9`, and `[` before a letter.
/// (The case's `tcp://B:1` is refused since the ruling on a host's one encoding, settled item 3.)
#[test]
fn test_addresses_are_ordered_by_their_bytes() -> TestResult {
    let nodes = [
        ("tcp://[::1]:1", &["query"][..], 1),
        ("tcp://a:10", &["query"][..], 1),
        ("tcp://a:9", &["query"][..], 1),
    ];
    assert_eq!(read(&nodes_frame(1, ABSENT, &nodes)?)?, expected(&nodes));
    Ok(())
}

/// C1.45, C1.46, C1.47: a node whose references name one tag twice, whose tags descend, and whose references ascend
/// by index while their tags descend by bytes.
#[test]
fn test_a_nodes_tags_ascend_by_their_bytes() -> TestResult {
    // Node 1 holds one reference: give node 0 the references [1, 1], one tag twice.
    let mut sections = golden_sections();
    sections[1] = u32s(&[1, 1, 1, 2, 1]);
    assert_eq!(
        refusal(&framed(&sections)?)?,
        ProtocolError::field_value(NODES, "node tags", 0)
    );
    // Node 2's references [1, 2], "query" before "gpu".
    let mut tags_descending = golden_sections();
    tags_descending[1] = u32s(&[0, 1, 1, 1, 2]);
    assert_eq!(
        refusal(&framed(&tags_descending)?)?,
        ProtocolError::field_value(NODES, "node tags", 2)
    );
    // Tags interned "query", "gpu": node 0's references [0, 1] ascend by index and name them descending.
    let mut references_ascending = node_sections(&[("tcp://a:1", &["gpu", "query"][..], 1)]);
    let [ends, text] = string_list(&["query", "gpu"]);
    references_ascending[4] = ends;
    references_ascending[5] = text;
    references_ascending[1] = u32s(&[0, 1]);
    let frame = list_frame(
        Command::Nodes,
        list_header(1, ABSENT),
        &references_ascending,
        0,
        0,
    )?;
    assert_eq!(
        refusal(&frame)?,
        ProtocolError::field_value(NODES, "node tags", 0)
    );
    Ok(())
}

/// C1.48: one reference more than the nodes' counts sum to, against their sum.
#[test]
fn test_the_references_end_with_the_last_nodes() -> TestResult {
    let mut sections = golden_sections();
    sections[1].extend_from_slice(&0u32.to_le_bytes());
    assert_eq!(
        refusal(&framed(&sections)?)?,
        ProtocolError::count_mismatch(NODES, "tags", 6, 5)
    );
    Ok(())
}

/// C1.49, C1.50: a tag of 33 bytes, an empty tag, a tag holding `-`, and a tag no node references, by the tag's index.
#[test]
fn test_each_tag_is_well_formed_and_referenced() -> TestResult {
    let long = "q".repeat(33);
    for (tags, index) in [
        (vec!["high_memory", long.as_str(), "gpu"], 1),
        (vec!["", "query", "gpu"], 0),
        (vec!["high_memory", "query", "g-pu"], 2),
    ] {
        let mut sections = golden_sections();
        let [ends, text] = string_list(&tags);
        sections[4] = ends;
        sections[5] = text;
        // The references are to indices, so the nodes' order of tags by bytes holds or breaks with the new texts:
        // node 2's [2, 1] names the tags at 2 and 1, which ascend in each list here.
        assert_eq!(
            refusal(&framed(&sections)?)?,
            ProtocolError::field_value(NODES, "tag", index),
            "{tags:?}"
        );
    }
    let mut sections = golden_sections();
    let [ends, text] = string_list(&["high_memory", "query", "gpu", "spare"]);
    sections[4] = ends;
    sections[5] = text;
    assert_eq!(
        refusal(&framed(&sections)?)?,
        ProtocolError::field_value(NODES, "tag", 3)
    );
    Ok(())
}

/// C1.53, C1.54: nodes are taken in order, and a node's rule before a later node's; an address before its tags.
#[test]
fn test_an_earlier_rule_is_named_first() -> TestResult {
    let mut sections = golden_sections();
    sections[0][10] = 3;
    sections[0][16 + 11] = 1;
    assert_eq!(
        refusal(&framed(&sections)?)?,
        ProtocolError::field_value(NODES, "node", 0)
    );
    let mut address_and_tags = golden_sections();
    address_and_tags[1] = u32s(&[1, 1, 1, 2, 1]);
    let [ends, text] = string_list(&[
        "unix:///c.sock",
        "tcp://[2001:db8::7]:7080",
        "tcp://c1.db.example:7080",
    ]);
    address_and_tags[2] = ends;
    address_and_tags[3] = text;
    assert_eq!(
        refusal(&framed(&address_and_tags)?)?,
        ProtocolError::field_value(NODES, "address", 0)
    );
    Ok(())
}

/// C1.55: tags interned in another order than their first use, every tag referenced, are read with the same tags:
/// the interning order is the sender's convention (§4.7).
#[test]
fn test_the_interning_order_is_the_senders() -> TestResult {
    let mut sections = golden_sections();
    let [ends, text] = string_list(&["query", "gpu", "high_memory"]);
    sections[4] = ends;
    sections[5] = text;
    // high_memory 2, query 0, gpu 1: node 0 [2, 0], node 1 [0], node 2 [1, 0].
    sections[1] = u32s(&[2, 0, 0, 1, 0]);
    assert_eq!(read(&framed(&sections)?)?, expected(&GOLDEN_NODES));
    Ok(())
}
