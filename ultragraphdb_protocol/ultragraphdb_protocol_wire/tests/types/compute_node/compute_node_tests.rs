/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

use ultragraphdb_protocol_wire::{ComputeNode, NodeState};

#[test]
fn test_the_getters_give_back_what_the_constructor_took() {
    let node = ComputeNode::new(
        "tcp://c1.db.example:7080",
        vec!["gpu".to_string(), "query".to_string()],
        NodeState::Draining,
    );
    assert_eq!(node.address(), "tcp://c1.db.example:7080");
    assert_eq!(node.tags(), ["gpu".to_string(), "query".to_string()]);
    assert_eq!(node.state(), NodeState::Draining);
}
