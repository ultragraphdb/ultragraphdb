/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! The list a Nodes or a Roster reply holds, read in place (`PROTOCOL.md` §5.4): the golden list given back whole.

use ultragraphdb_protocol_wire::{BodyView, NodesView, RosterView};
use ultragraphdb_tool_bdd::TestResult;

use crate::utils::golden_bodies::{frame_of, golden};
use crate::utils::golden_roles::{golden_role, role_bytes};
use crate::utils::node_frames::{GOLDEN_NODES, owned};

#[test]
fn test_the_golden_list_is_given_back_as_owned_nodes() -> TestResult {
    let bytes = golden("nodes")?.bytes()?;
    let nodes = NodesView::from_frame(&frame_of(&bytes)?)?.nodes();
    assert_eq!((nodes.len(), nodes.is_empty()), (3, false));
    assert_eq!(nodes.to_nodes(), owned(&GOLDEN_NODES));
    let reply = role_bytes(&golden_role("roster_reply")?)?;
    assert_eq!(
        RosterView::from_frame(&frame_of(&reply)?)?
            .nodes()
            .to_nodes(),
        owned(&GOLDEN_NODES)
    );
    Ok(())
}

#[test]
fn test_an_empty_list_holds_no_node() -> TestResult {
    let empty = role_bytes(&golden_role("roster_reply_empty")?)?;
    let nodes = RosterView::from_frame(&frame_of(&empty)?)?.nodes();
    assert_eq!((nodes.len(), nodes.is_empty()), (0, true));
    assert_eq!(nodes.to_nodes(), Vec::new());
    assert_eq!(
        (nodes.address(0), nodes.state(0), nodes.tag(0, 0)),
        (None, None, None)
    );
    Ok(())
}
