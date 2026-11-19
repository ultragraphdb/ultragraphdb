/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! The Roster builder (`PROTOCOL.md` §13.26): the golden request and replies laid out, and its refusals the view's.

use ultragraphdb_error_protocol::ProtocolError;
use ultragraphdb_protocol_wire::{BodyBuilder, Command, ComputeNode, Header, NodeState, Roster};
use ultragraphdb_tool_bdd::TestResult;

use crate::utils::golden_bodies::CLUSTER;
use crate::utils::golden_roles::{golden_role, role_bytes};
use crate::utils::node_frames::{GOLDEN_NODES, owned};

/// Command 537.
const ROSTER: u16 = 537;

#[test]
fn test_the_builder_lays_out_the_golden_rosters() -> TestResult {
    for (name, roster) in [
        ("roster", Roster::request()),
        ("roster_reply", Roster::reply(42, owned(&GOLDEN_NODES))),
        ("roster_reply_empty", Roster::reply(30, Vec::new())),
    ] {
        let golden = golden_role(name)?;
        assert_eq!(
            roster.frame(golden.header())?,
            role_bytes(&golden)?,
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn test_the_getters_give_back_what_the_constructors_took() {
    let request = Roster::request();
    assert_eq!((request.version(), request.nodes().len()), (0, 0));
    let reply = Roster::reply(42, owned(&GOLDEN_NODES));
    assert_eq!((reply.version(), reply.nodes().len()), (42, 3));
}

/// The builder refuses what the view refuses: a list at `version` 0, a malformed address, a repeated tag.
#[test]
fn test_the_builder_refuses_what_the_view_refuses() {
    let header = Header::new(CLUSTER, Command::Roster).with_stream(63);
    assert_eq!(
        Roster::reply(0, owned(&GOLDEN_NODES))
            .frame(header.clone())
            .err(),
        Some(ProtocolError::field_value(ROSTER, "version", 0))
    );
    let malformed = ComputeNode::new("tcp://h", vec!["query".to_string()], NodeState::Serving);
    assert_eq!(
        Roster::reply(30, vec![malformed])
            .frame(header.clone())
            .err(),
        Some(ProtocolError::field_value(ROSTER, "address", 0))
    );
    let repeated = ComputeNode::new(
        "tcp://h:1",
        vec!["query".to_string(), "query".to_string()],
        NodeState::Draining,
    );
    assert_eq!(
        Roster::reply(30, vec![repeated]).frame(header).err(),
        Some(ProtocolError::field_value(ROSTER, "node tags", 0))
    );
}
