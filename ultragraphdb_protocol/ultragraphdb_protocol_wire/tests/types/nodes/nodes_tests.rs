/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! The Nodes builder (`PROTOCOL.md` §5.4): the golden frame laid out, its refusals the view's, and case C1.56, a list at
//! its bounds within the floor of `max_frame`.

use ultragraphdb_error_protocol::ProtocolError;
use ultragraphdb_protocol_wire::{
    ABSENT, BodyBuilder, Command, ComputeNode, Header, NodeState, Nodes,
};
use ultragraphdb_tool_bdd::TestResult;

use crate::utils::golden_bodies::{CLUSTER, golden};
use crate::utils::node_frames::{GOLDEN_NODES, GOLDEN_SELF, GOLDEN_VERSION, owned};

/// Command 27.
const NODES: u16 = 27;

/// The golden list as the builder takes it.
pub fn golden_nodes() -> Nodes {
    Nodes::new(GOLDEN_VERSION, GOLDEN_SELF, owned(&GOLDEN_NODES))
}

/// A header on stream 0, unflagged.
fn header() -> Header {
    Header::new(CLUSTER, Command::Nodes)
}

#[test]
fn test_the_builder_lays_out_the_golden_nodes() -> TestResult {
    let golden = golden("nodes")?;
    assert_eq!(golden_nodes().frame(golden.header())?, golden.bytes()?);
    Ok(())
}

#[test]
fn test_the_getters_give_back_what_the_constructor_took() {
    let nodes = golden_nodes();
    assert_eq!(
        (nodes.version(), nodes.self_index(), nodes.nodes().len()),
        (42, 1, 3)
    );
    let draining = nodes.nodes().get(2).cloned();
    assert_eq!(
        draining,
        Some(ComputeNode::new(
            "tcp://c1.db.example:7080",
            vec!["gpu".to_string(), "query".to_string()],
            NodeState::Draining
        ))
    );
}

/// The builder refuses what the view refuses, with the view's refusal: a flagged header, `version` 0, no node, `self`
/// past the nodes, an address below the one before, a node's tags descending, a tag holding `-`.
#[test]
fn test_the_builder_refuses_what_the_view_refuses() -> TestResult {
    let mut nodes = owned(&GOLDEN_NODES);
    assert_eq!(
        golden_nodes().frame(header().with_flags(1)).err(),
        Some(ProtocolError::field_value(NODES, "flags", 1))
    );
    assert_eq!(
        Nodes::new(0, GOLDEN_SELF, nodes.clone())
            .frame(header())
            .err(),
        Some(ProtocolError::field_value(NODES, "version", 0))
    );
    assert_eq!(
        Nodes::new(1, ABSENT, Vec::new()).frame(header()).err(),
        Some(ProtocolError::count_mismatch(NODES, "nodes", 0, 1))
    );
    assert_eq!(
        Nodes::new(1, 3, nodes.clone()).frame(header()).err(),
        Some(ProtocolError::field_value(NODES, "self", 3))
    );
    nodes.swap(0, 1);
    assert_eq!(
        Nodes::new(1, ABSENT, nodes).frame(header()).err(),
        Some(ProtocolError::field_value(NODES, "address", 1))
    );
    let descending = ComputeNode::new(
        "tcp://a:1",
        vec!["query".to_string(), "gpu".to_string()],
        NodeState::Serving,
    );
    assert_eq!(
        Nodes::new(1, ABSENT, vec![descending])
            .frame(header())
            .err(),
        Some(ProtocolError::field_value(NODES, "node tags", 0))
    );
    let dashed = ComputeNode::new("tcp://a:1", vec!["g-pu".to_string()], NodeState::Serving);
    assert_eq!(
        Nodes::new(1, ABSENT, vec![dashed]).frame(header()).err(),
        Some(ProtocolError::field_value(NODES, "tag", 0))
    );
    Ok(())
}

/// C1.56 and the scenario "A list within its bounds fits one frame": 1,024 nodes, each an address of 265 bytes and
/// eight tags out of 256 of 32 bytes, build a frame of at most 524,288 bytes. Laid out by hand: 256 bytes of header,
/// a table of 48, 16,384 of nodes, 32,768 of references, 4,096 of address ends, 271,360 of addresses, 1,024 of tag ends
/// and 8,192 of tags, a body of 333,872 bytes, and a chunk table of 82 leaves, 656 bytes.
#[test]
fn test_a_list_at_its_bounds_fits_one_frame() -> TestResult {
    let tags: Vec<String> = (0..256)
        .map(|t| format!("{t:03}{}", "t".repeat(29)))
        .collect();
    let nodes: Vec<ComputeNode> = (0..1_024)
        .map(|n| {
            let host = format!("{n:04}{}", "h".repeat(249));
            let mine = (0..8)
                .map(|k| tags[(n * 8 + k) % 256].clone())
                .collect::<Vec<_>>();
            let mut sorted = mine;
            sorted.sort();
            ComputeNode::new(format!("tcp://{host}:65535"), sorted, NodeState::Serving)
        })
        .collect();
    assert!(nodes.iter().all(|node| node.address().len() == 265));
    let frame = Nodes::new(1, ABSENT, nodes).frame(header())?;
    assert!(frame.len() <= 524_288, "{} bytes", frame.len());
    assert_eq!(frame.len(), 334_784);
    Ok(())
}
