/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

use ultragraphdb_error_protocol::ProtocolError;
use ultragraphdb_protocol_wire::{BodyBuilder, Command, Header, Join, NodeState, RoleKind};
use ultragraphdb_tool_bdd::TestResult;

use crate::utils::golden_bodies::CLUSTER;
use crate::utils::golden_roles::{golden_role, role_bytes};

/// The golden storage Join.
pub fn golden_join_storage() -> Join {
    Join::storage("tcp://storage-1:7300", vec![2, 5, 9])
}

#[test]
fn test_the_builder_lays_out_the_golden_join_storage() -> TestResult {
    let golden = golden_role("join_storage")?;
    assert_eq!(
        golden_join_storage().frame(golden.header())?,
        role_bytes(&golden)?
    );
    Ok(())
}

/// The golden compute Join: serving, advertising a DNS name, with the tags "gpu" and "query".
pub fn golden_join_compute() -> Join {
    Join::compute(
        NodeState::Serving,
        "tcp://c1.db.example:7080",
        vec!["gpu".to_string(), "query".to_string()],
    )
}

#[test]
fn test_the_builder_lays_out_the_golden_join_compute() -> TestResult {
    let golden = golden_role("join_compute")?;
    assert_eq!(
        golden_join_compute().frame(golden.header())?,
        role_bytes(&golden)?
    );
    Ok(())
}

#[test]
fn test_the_getters_give_back_what_the_constructors_took() {
    let storage = golden_join_storage();
    assert_eq!(
        (storage.kind(), storage.address(), storage.partitions()),
        (
            RoleKind::Storage,
            "tcp://storage-1:7300",
            [2u32, 5, 9].as_slice()
        )
    );
    assert_eq!(
        (storage.state(), storage.advertised(), storage.tags().len()),
        (None, "", 0)
    );
    let compute = golden_join_compute();
    assert_eq!(
        (compute.kind(), compute.state(), compute.advertised()),
        (
            RoleKind::Compute,
            Some(NodeState::Serving),
            "tcp://c1.db.example:7080"
        )
    );
    assert_eq!(compute.tags(), ["gpu".to_string(), "query".to_string()]);
    assert!(compute.address().is_empty() && compute.partitions().is_empty());
}

/// The builder refuses what the view refuses (`BodyBuilder`'s rule): an advertised address a Join would refuse, no tag,
/// nine tags, tags out of order, a malformed tag.
#[test]
fn test_the_compute_builder_refuses_what_the_view_refuses() {
    let header = Header::new(CLUSTER, Command::Join).with_stream(3);
    let tags = |names: &[&str]| {
        names
            .iter()
            .map(|tag| (*tag).to_string())
            .collect::<Vec<_>>()
    };
    let cases = [
        (
            Join::compute(NodeState::Serving, "tcp://0.0.0.0:7080", tags(&["query"])),
            ProtocolError::field_value(512, "advertised", 18),
        ),
        (
            Join::compute(NodeState::Draining, "tcp://h:1", Vec::new()),
            ProtocolError::count_mismatch(512, "tags", 0, 1),
        ),
        (
            Join::compute(
                NodeState::Serving,
                "tcp://h:1",
                tags(&["a", "b", "c", "d", "e", "f", "g", "h", "i"]),
            ),
            ProtocolError::count_mismatch(512, "tags", 9, 8),
        ),
        (
            Join::compute(NodeState::Serving, "tcp://h:1", tags(&["query", "gpu"])),
            ProtocolError::field_value(512, "tag", 1),
        ),
        (
            Join::compute(NodeState::Serving, "tcp://h:1", tags(&["Gpu"])),
            ProtocolError::field_value(512, "tag", 0),
        ),
    ];
    for (join, refusal) in cases {
        assert_eq!(join.frame(header.clone()).err(), Some(refusal), "{join:?}");
    }
    assert!(
        Join::compute(NodeState::Serving, "tcp://h:1", tags(&["query"]))
            .frame(header)
            .is_ok()
    );
}
