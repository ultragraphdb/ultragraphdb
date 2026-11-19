/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! The wire-protocol scenarios of stage 5.9, `features/wire-protocol/node_list.feature`: each frame laid out by hand
//! in `utils/node_frames.rs` or read from the golden frames, and refused or read by its view.

use cucumber::{then, when};
use ultragraphdb_error_protocol::ProtocolError;
use ultragraphdb_protocol_wire::{
    ABSENT, BodyBuilder, BodyView, Command, ComputeNode, Header, JoinView, MembersView, NodeState,
    Nodes, NodesView, RosterView,
};
use ultragraphdb_tool_bdd::{Context, TestResult};

use crate::Steps;
use crate::utils::golden_bodies::{CLUSTER, frame_of, golden, view_any, with_section};
use crate::utils::golden_roles::{golden_role, role_bytes};
use crate::utils::node_frames::{
    GOLDEN_NODES, list_frame, list_header, node_sections, nodes_frame, roster_frame, string_list,
};

/// What the stage 5.9 scenarios carry from one step to the next.
#[derive(Debug, Default)]
pub struct NodesSteps {
    refusals: Vec<ProtocolError>,
    frame: Vec<u8>,
    rebuilt: Vec<(String, bool)>,
}

/// The refusal of `frame` by the view `V`.
fn refusal<'a, V: BodyView<'a>>(frame: &'a [u8]) -> TestResult<ProtocolError> {
    V::from_frame(&frame_of(frame)?).err().context("a refusal")
}

#[when(
    "a Nodes frame holds three nodes and two addresses, or an address that is not `tcp://host:port`"
)]
fn nodes_with_an_address_out_of_place(w: &mut Steps) -> TestResult {
    let mut sections = node_sections(&GOLDEN_NODES);
    let [ends, text] = string_list(&["tcp://192.0.2.7:7080", "tcp://[2001:db8::7]:7080"]);
    sections[2] = ends;
    sections[3] = text;
    let short = list_frame(Command::Nodes, list_header(42, 1), &sections, 0, 0)?;
    let unix = [
        ("tcp://192.0.2.7:7080", &["query"][..], 1),
        ("unix:///run/c.sock", &["query"][..], 1),
    ];
    let malformed = nodes_frame(42, 0, &unix)?;
    w.nodes.refusals = vec![
        refusal::<NodesView>(&short)?,
        refusal::<NodesView>(&malformed)?,
    ];
    Ok(())
}

#[then(
    "the first is refused with `CountMismatch` naming `addresses`, the second with `FieldValue` naming `address` and the node's index"
)]
fn refused_naming_addresses_then_address(w: &mut Steps) -> TestResult {
    assert_eq!(
        w.nodes.refusals,
        [
            ProtocolError::count_mismatch(27, "addresses", 2, 3),
            ProtocolError::field_value(27, "address", 1),
        ]
    );
    Ok(())
}

#[when(
    "a list of 1,024 nodes, each with an address of 265 bytes and eight tags out of 256 of 32 bytes, is built"
)]
fn a_list_at_its_bounds_is_built(w: &mut Steps) -> TestResult {
    let tags: Vec<String> = (0..256)
        .map(|t| format!("{t:03}{}", "t".repeat(29)))
        .collect();
    let nodes = (0..1_024)
        .map(|n| {
            let mut mine: Vec<String> = (0..8)
                .filter_map(|k| tags.get((n * 8 + k) % 256).cloned())
                .collect();
            mine.sort();
            let address = format!("tcp://{n:04}{}:65535", "h".repeat(249));
            assert_eq!(address.len(), 265);
            ComputeNode::new(address, mine, NodeState::Serving)
        })
        .collect();
    w.nodes.frame = Nodes::new(1, ABSENT, nodes).frame(Header::new(CLUSTER, Command::Nodes))?;
    Ok(())
}

#[then("the Nodes frame is at most 524,288 bytes")]
fn the_frame_fits_the_floor(w: &mut Steps) -> TestResult {
    assert!(!w.nodes.frame.is_empty());
    assert!(
        w.nodes.frame.len() <= 524_288,
        "{} bytes",
        w.nodes.frame.len()
    );
    Ok(())
}

#[when("the last compute node has left the list at version 30, and a Roster is read")]
fn the_list_is_empty_at_30(w: &mut Steps) -> TestResult {
    w.nodes.frame = roster_frame(30, &[])?;
    Ok(())
}

#[then("the reply holds `version` 30, no node and `self` `ABSENT`, and decodes")]
fn the_empty_reply_decodes(w: &mut Steps) -> TestResult {
    let view = RosterView::from_frame(&frame_of(&w.nodes.frame)?)?;
    assert_eq!((view.version(), view.nodes().len()), (30, 0));
    // `self` at command-header offset 8, frame offset 136.
    let held = w
        .nodes
        .frame
        .get(136..140)
        .context("the command header's `self`")?;
    assert_eq!(held, ABSENT.to_le_bytes());
    let golden = role_bytes(&golden_role("roster_reply_empty")?)?;
    assert_eq!(RosterView::from_frame(&frame_of(&golden)?)?.version(), 30);
    Ok(())
}

#[when("a Join of kind 2 holds a role address in section 0, or no advertised address")]
fn a_compute_join_with_a_role_address(w: &mut Steps) -> TestResult {
    let compute = role_bytes(&golden_role("join_compute")?)?;
    let addressed = with_section(&compute, 5, 0, |s| *s = b"tcp://c1:7082".to_vec());
    let silent = with_section(&compute, 5, 2, Vec::clear);
    w.nodes.refusals = vec![
        refusal::<JoinView>(&addressed)?,
        refusal::<JoinView>(&silent)?,
    ];
    Ok(())
}

#[then(
    "the first is refused with `CountMismatch` naming `address`, the second with `FieldValue` naming `advertised`"
)]
fn refused_naming_address_then_advertised(w: &mut Steps) -> TestResult {
    assert_eq!(
        w.nodes.refusals,
        [
            ProtocolError::count_mismatch(512, "address", 13, 0),
            ProtocolError::field_value(512, "advertised", 0),
        ]
    );
    Ok(())
}

#[when("a Members reply holds a member of kind 2")]
fn members_with_a_compute_member(w: &mut Steps) -> TestResult {
    let reply = role_bytes(&golden_role("members_reply")?)?;
    // Member 1's `kind` byte, the section's byte 12.
    let compute = with_section(&reply, 3, 0, |s| {
        if let Some(kind) = s.get_mut(12) {
            *kind = 2;
        }
    });
    w.nodes.refusals = vec![refusal::<MembersView>(&compute)?];
    Ok(())
}

#[then("it is refused with `FieldValue` naming `kind`")]
fn refused_naming_kind(w: &mut Steps) -> TestResult {
    assert_eq!(
        w.nodes.refusals,
        [ProtocolError::field_value(513, "kind", 2)]
    );
    Ok(())
}

#[when(
    "the golden frames of Nodes, Roster, a compute node's Join, a storage process's Join and an EpochClose naming a change are decoded and built again"
)]
fn the_changed_goldens_are_rebuilt(w: &mut Steps) -> TestResult {
    let nodes = golden("nodes")?.bytes()?;
    w.nodes.rebuilt = vec![("nodes".to_string(), view_any(&nodes)? == Ok(()))];
    for name in [
        "roster",
        "roster_reply",
        "roster_reply_empty",
        "join_compute",
        "join_storage",
        "members_reply",
        "epoch_close_nodes",
    ] {
        let bytes = role_bytes(&golden_role(name)?)?;
        w.nodes
            .rebuilt
            .push((name.to_string(), view_any(&bytes)? == Ok(())));
    }
    Ok(())
}

impl NodesSteps {
    /// Whether this scenario's `When` rebuilt the golden frames of stage 5.9, whose `Then` shares its text with stage
    /// 5.8's.
    pub fn rebuilt_any(&self) -> bool {
        !self.rebuilt.is_empty()
    }
}

/// The `Then` of "Each changed body has a golden frame", reached through stage 5.8's step of the same text.
///
/// # Errors
///
/// When a golden frame does not read.
pub fn changed_goldens_hold(w: &Steps) -> TestResult {
    assert_eq!(w.nodes.rebuilt.len(), 8);
    for (name, rebuilt) in &w.nodes.rebuilt {
        assert!(rebuilt, "{name}");
    }
    // The fields generate_bodies.py and generate_roles.py name.
    let nodes = golden("nodes")?.bytes()?;
    let view = NodesView::from_frame(&frame_of(&nodes)?)?;
    assert_eq!(
        (view.version(), view.self_index(), view.nodes().len()),
        (42, 1, 3)
    );
    let compute = role_bytes(&golden_role("join_compute")?)?;
    let join = JoinView::from_frame(&frame_of(&compute)?)?;
    assert_eq!(
        (join.state(), join.advertised()),
        (Some(NodeState::Serving), "tcp://c1.db.example:7080")
    );
    Ok(())
}
