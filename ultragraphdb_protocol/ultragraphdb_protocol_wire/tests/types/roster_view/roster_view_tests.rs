/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! Roster (537), `PROTOCOL.md` §13.26, in its Order line's order: cases C1.58 to C1.66 of
//! `openspec/changes/stage-5-9-compute-role/notes/corner-cases.md`, with §13.26 as corrected in group 1: the command
//! header of Nodes, `self` `ABSENT` in every Roster, so the unused bytes are 12 to 127.

use ultragraphdb_error_protocol::ProtocolError;
use ultragraphdb_protocol_wire::{ABSENT, BodyView, Command, RosterView};
use ultragraphdb_tool_bdd::{Context, TestResult};

use crate::utils::golden_bodies::{frame_of, view_any};
use crate::utils::golden_roles::{golden_role, role_bytes};
use crate::utils::node_frames::{
    GOLDEN_NODES, Listed, list_frame, list_header, node_sections, roster_frame, string_list,
};

/// Command 537.
const ROSTER: u16 = 537;

/// The golden role frame `name`'s bytes.
fn bytes(name: &str) -> TestResult<Vec<u8>> {
    role_bytes(&golden_role(name)?)
}

/// The refusal of `frame` by the view.
fn refusal(frame: &[u8]) -> TestResult<ProtocolError> {
    RosterView::from_frame(&frame_of(frame)?)
        .err()
        .context("a refusal")
}

/// The version and each node's address `frame`'s view reads.
fn read(frame: &[u8]) -> TestResult<(u64, Vec<String>)> {
    let view = RosterView::from_frame(&frame_of(frame)?)?;
    let nodes = view.nodes();
    let addresses = (0..nodes.len())
        .map(|index| nodes.address(index).map(str::to_string))
        .collect::<Option<Vec<_>>>()
        .context("the addresses")?;
    Ok((view.version(), addresses))
}

/// C1.66: the request, the reply of three nodes and the reply of none are read, and each builds again to its bytes.
#[test]
fn test_the_golden_rosters_read_their_lists() -> TestResult {
    let request = bytes("roster")?;
    assert_eq!(read(&request)?, (0, Vec::new()));
    let reply = bytes("roster_reply")?;
    let addresses = GOLDEN_NODES
        .iter()
        .map(|(address, _, _)| (*address).to_string())
        .collect();
    assert_eq!(read(&reply)?, (42, addresses));
    let empty = bytes("roster_reply_empty")?;
    assert_eq!(read(&empty)?, (30, Vec::new()));
    for frame in [request, reply, empty] {
        assert_eq!(view_any(&frame)?, Ok(()));
    }
    Ok(())
}

/// C1.58 as corrected: an unused byte, 12 or 127, is refused at its frame offset; and `self` other than `ABSENT`, in a
/// request and in a reply (C1.63).
#[test]
fn test_unused_bytes_then_self_are_checked() -> TestResult {
    for (at, offset) in [(12, 140), (127, 255)] {
        let mut fields = list_header(0, ABSENT);
        fields[at] = 1;
        let frame = list_frame(Command::Roster, fields, &vec![Vec::new(); 6], 63, 0)?;
        assert_eq!(refusal(&frame)?, ProtocolError::reserved_not_zero(offset));
    }
    let request = list_frame(
        Command::Roster,
        list_header(0, 0),
        &vec![Vec::new(); 6],
        63,
        0,
    )?;
    assert_eq!(
        refusal(&request)?,
        ProtocolError::field_value(ROSTER, "self", 0)
    );
    let reply = list_frame(
        Command::Roster,
        list_header(30, 0),
        &node_sections(&GOLDEN_NODES),
        63,
        0,
    )?;
    assert_eq!(
        refusal(&reply)?,
        ProtocolError::field_value(ROSTER, "self", 0)
    );
    Ok(())
}

/// C1.60: a request holding one byte in section 5, or in section 1, is refused naming the sections' bytes against 0.
#[test]
fn test_a_request_holds_nothing() -> TestResult {
    for section in [5, 1] {
        let mut sections = vec![Vec::new(); 6];
        sections[section].push(7);
        let frame = list_frame(Command::Roster, list_header(0, ABSENT), &sections, 63, 0)?;
        assert_eq!(
            refusal(&frame)?,
            ProtocolError::count_mismatch(ROSTER, "roster", 1, 0)
        );
    }
    Ok(())
}

/// C1.61: `version` 0 with a node is no request, and a reply's version is at least 1.
#[test]
fn test_a_list_has_a_version() -> TestResult {
    let frame = roster_frame(0, &GOLDEN_NODES[..1])?;
    assert_eq!(
        refusal(&frame)?,
        ProtocolError::field_value(ROSTER, "version", 0)
    );
    Ok(())
}

/// C1.62, C1.64: a reply of version 30 and no node is read; with one tag string no node references it is refused.
#[test]
fn test_a_reply_may_hold_no_node_and_no_tag() -> TestResult {
    assert_eq!(read(&roster_frame(30, &[])?)?, (30, Vec::new()));
    let mut sections = node_sections(&[]);
    let [ends, text] = string_list(&["query"]);
    sections[4] = ends;
    sections[5] = text;
    let frame = list_frame(Command::Roster, list_header(30, ABSENT), &sections, 63, 0)?;
    assert_eq!(
        refusal(&frame)?,
        ProtocolError::field_value(ROSTER, "tag", 0)
    );
    Ok(())
}

/// C1.65: a reply of 1,024 nodes is read; one of a malformed address is refused as a Nodes is.
#[test]
fn test_a_reply_is_read_as_nodes_are() -> TestResult {
    let names: Vec<String> = (0..1_024).map(|n| format!("tcp://n{n:05}:1")).collect();
    let most: Vec<Listed<'_>> = names
        .iter()
        .map(|name| (name.as_str(), &["query"][..], 1))
        .collect();
    assert_eq!(read(&roster_frame(30, &most)?)?.1.len(), 1_024);
    let malformed = [("tcp://h", &["query"][..], 1)];
    assert_eq!(
        refusal(&roster_frame(30, &malformed)?)?,
        ProtocolError::field_value(ROSTER, "address", 0)
    );
    Ok(())
}
