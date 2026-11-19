/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! Join (512), `PROTOCOL.md` §13.1, in its Order line's order: cases C1.67 to C1.75 and C1.13 of
//! `openspec/changes/stage-5-9-compute-role/notes/corner-cases.md`, and a storage process's address and partitions.
//! The body is five sections; a header byte is at its command-header offset.

use ultragraphdb_error_protocol::ProtocolError;
use ultragraphdb_protocol_wire::{BodyView, JoinView, NodeState, RoleKind};
use ultragraphdb_tool_bdd::{Context, TestResult};

use crate::types::join::join_tests::{golden_join_compute, golden_join_storage};
use crate::utils::golden_bodies::{frame_of, put, view_any, with_command_header, with_section};
use crate::utils::golden_roles::{golden_role, role_bytes};
use crate::utils::node_frames::string_list;

/// Command 512.
const JOIN: u16 = 512;

/// The golden role frame `name`'s bytes.
fn bytes(name: &str) -> TestResult<Vec<u8>> {
    role_bytes(&golden_role(name)?)
}

/// The refusal of `frame` by the JoinView.
fn refusal(frame: &[u8]) -> TestResult<ProtocolError> {
    JoinView::from_frame(&frame_of(frame)?)
        .err()
        .context("a refusal")
}

/// The golden frame `name` with its command header changed by `change`, refused.
fn header_refusal(name: &str, change: impl FnOnce(&mut [u8])) -> TestResult<ProtocolError> {
    refusal(&with_command_header(&bytes(name)?, change))
}

/// The golden compute Join with its tags' string list holding `tags`.
fn compute_tagged(tags: &[&str]) -> TestResult<Vec<u8>> {
    let [ends, text] = string_list(tags);
    let frame = with_section(&bytes("join_compute")?, 5, 3, |s| *s = ends);
    Ok(with_section(&frame, 5, 4, |s| *s = text))
}

/// C1.75: the golden Joins read their fields and build again to the same bytes.
#[test]
fn test_the_golden_joins_read_their_values() -> TestResult {
    let storage = bytes("join_storage")?;
    let view = JoinView::from_frame(&frame_of(&storage)?)?;
    assert_eq!((view.kind(), view.state()), (RoleKind::Storage, None));
    assert_eq!(view.address(), "tcp://storage-1:7300");
    assert_eq!(view.partition_count(), 3);
    assert_eq!(
        (0..4).map(|i| view.partition(i)).collect::<Vec<_>>(),
        vec![Some(2), Some(5), Some(9), None]
    );
    assert_eq!((view.advertised(), view.tags().len()), ("", 0));
    assert_eq!(view.to_body()?, golden_join_storage());
    let compute = bytes("join_compute")?;
    let second = JoinView::from_frame(&frame_of(&compute)?)?;
    assert_eq!(
        (second.kind(), second.state()),
        (RoleKind::Compute, Some(NodeState::Serving))
    );
    assert_eq!(second.advertised(), "tcp://c1.db.example:7080");
    assert_eq!(second.tags().iter().collect::<Vec<_>>(), ["gpu", "query"]);
    assert_eq!(second.address(), "");
    assert_eq!((second.partition_count(), second.partition(0)), (0, None));
    assert_eq!(second.to_body()?, golden_join_compute());
    assert_eq!(view_any(&storage)?, Ok(()));
    assert_eq!(view_any(&compute)?, Ok(()));
    Ok(())
}

/// C1.67, C1.68: an unused byte, 2 or 127, before the kind; kind 0, the retired 1, 4 and 255 refused.
#[test]
fn test_unused_bytes_then_the_kind_are_checked() -> TestResult {
    assert_eq!(
        header_refusal("join_storage", |h| put(h, 2, 1, 1))?,
        ProtocolError::reserved_not_zero(130)
    );
    assert_eq!(
        header_refusal("join_storage", |h| {
            put(h, 0, 9, 1);
            put(h, 127, 1, 1);
        })?,
        ProtocolError::reserved_not_zero(255)
    );
    for kind in [0, 1, 4, 255] {
        assert_eq!(
            header_refusal("join_storage", |h| put(h, 0, kind, 1))?,
            ProtocolError::field_value(JOIN, "kind", kind)
        );
    }
    Ok(())
}

/// C1.69: kind 2 with `state` 0 or 3, kind 3 with `state` 1 or 2.
#[test]
fn test_the_state_fits_the_kind() -> TestResult {
    for state in [0, 3] {
        assert_eq!(
            header_refusal("join_compute", |h| put(h, 1, state, 1))?,
            ProtocolError::field_value(JOIN, "state", state)
        );
    }
    for state in [1, 2] {
        assert_eq!(
            header_refusal("join_storage", |h| put(h, 1, state, 1))?,
            ProtocolError::field_value(JOIN, "state", state)
        );
    }
    let draining = with_command_header(&bytes("join_compute")?, |h| put(h, 1, 2, 1));
    assert_eq!(
        JoinView::from_frame(&frame_of(&draining)?)?.state(),
        Some(NodeState::Draining)
    );
    Ok(())
}

/// C1.70: a compute Join holding a role address or a partition, and a storage Join with no address.
#[test]
fn test_a_compute_join_names_no_role_address_and_no_partition() -> TestResult {
    let compute = bytes("join_compute")?;
    let addressed = with_section(&compute, 5, 0, |s| *s = b"tcp://c:1".to_vec());
    assert_eq!(
        refusal(&addressed)?,
        ProtocolError::count_mismatch(JOIN, "address", 9, 0)
    );
    let hosting = with_section(&compute, 5, 1, |s| *s = 7u32.to_le_bytes().to_vec());
    assert_eq!(
        refusal(&hosting)?,
        ProtocolError::count_mismatch(JOIN, "partitions", 1, 0)
    );
    let nameless = with_section(&bytes("join_storage")?, 5, 0, Vec::clear);
    assert_eq!(
        refusal(&nameless)?,
        ProtocolError::field_value(JOIN, "address", 0)
    );
    Ok(())
}

/// C1.71, C1.13: a compute Join's advertised address absent, of another scheme, past 265 bytes or not UTF-8; and a
/// storage Join holding one.
#[test]
fn test_a_compute_join_advertises_one_address() -> TestResult {
    let compute = bytes("join_compute")?;
    let long = format!("tcp://{}:1", "a".repeat(258));
    assert_eq!(long.len(), 266);
    for advertised in [&b""[..], b"unix:///c.sock", long.as_bytes()] {
        let frame = with_section(&compute, 5, 2, |s| *s = advertised.to_vec());
        assert_eq!(
            refusal(&frame)?,
            ProtocolError::field_value(JOIN, "advertised", advertised.len() as u64)
        );
    }
    let not_utf8 = with_section(&compute, 5, 2, |s| *s = b"tcp://\xFFh:1".to_vec());
    assert_eq!(refusal(&not_utf8)?, ProtocolError::not_utf8(JOIN, 2, 6));
    let storage = with_section(&bytes("join_storage")?, 5, 2, |s| {
        *s = b"tcp://c1.db.example:7080".to_vec();
    });
    assert_eq!(
        refusal(&storage)?,
        ProtocolError::count_mismatch(JOIN, "advertised", 24, 0)
    );
    Ok(())
}

/// C1.72, C1.73, C1.74: a compute node's tags one to eight, each well formed, ascending without repeat; a storage
/// process's none.
#[test]
fn test_a_compute_join_carries_one_to_eight_ascending_tags() -> TestResult {
    let long = "q".repeat(33);
    for (tags, index) in [
        (vec!["query", "gpu"], 1),
        (vec!["gpu", "gpu"], 1),
        (vec!["gpu", long.as_str()], 1),
    ] {
        assert_eq!(
            refusal(&compute_tagged(&tags)?)?,
            ProtocolError::field_value(JOIN, "tag", index),
            "{tags:?}"
        );
    }
    assert_eq!(
        refusal(&compute_tagged(&[])?)?,
        ProtocolError::count_mismatch(JOIN, "tags", 0, 1)
    );
    let nine = ["a", "b", "c", "d", "e", "f", "g", "h", "i"];
    assert_eq!(
        refusal(&compute_tagged(&nine)?)?,
        ProtocolError::count_mismatch(JOIN, "tags", 9, 8)
    );
    for tags in [&nine[..1], &nine[..8]] {
        let view_tags: Vec<String> = JoinView::from_frame(&frame_of(&compute_tagged(tags)?)?)?
            .tags()
            .iter()
            .map(str::to_string)
            .collect();
        assert_eq!(view_tags, tags);
    }
    let [ends, text] = string_list(&["query"]);
    let tagged = with_section(&bytes("join_storage")?, 5, 3, |s| *s = ends);
    let tagged = with_section(&tagged, 5, 4, |s| *s = text);
    assert_eq!(
        refusal(&tagged)?,
        ProtocolError::count_mismatch(JOIN, "tags", 1, 0)
    );
    Ok(())
}

/// A storage Join's address is UTF-8 and names a carrier: `tcp://` or `unix://`.
#[test]
fn test_a_storage_address_is_utf8_and_names_a_carrier() -> TestResult {
    let storage = bytes("join_storage")?;
    let not_utf8 = with_section(&storage, 5, 0, |s| *s = b"tcp://\xFFhost".to_vec());
    assert_eq!(refusal(&not_utf8)?, ProtocolError::not_utf8(JOIN, 0, 6));
    for address in [
        &b"http://host:1"[..],
        b"tcp:/host",
        b"TCP://host",
        b"unix:/x",
    ] {
        let frame = with_section(&storage, 5, 0, |s| *s = address.to_vec());
        assert_eq!(
            refusal(&frame)?,
            ProtocolError::field_value(JOIN, "address", address.len() as u64)
        );
    }
    for address in [&b"tcp://"[..], b"unix://", b"unix:///run/x.sock"] {
        let frame = with_section(&storage, 5, 0, |s| *s = address.to_vec());
        assert_eq!(
            JoinView::from_frame(&frame_of(&frame)?)?
                .address()
                .as_bytes(),
            address
        );
    }
    Ok(())
}

/// A storage Join's partitions are whole u32s, at least 1, ascending without repeat, and at least one.
#[test]
fn test_partitions_are_whole_ascending_and_fit_the_kind() -> TestResult {
    let storage = bytes("join_storage")?;
    let ragged = with_section(&storage, 5, 1, |s| s.push(1));
    assert_eq!(
        refusal(&ragged)?,
        ProtocolError::section_length(JOIN, 1, 13, 4)
    );
    // A bad address is found before a ragged partitions section.
    let both = with_section(&ragged, 5, 0, |s| *s = b"udp://x".to_vec());
    assert_eq!(
        refusal(&both)?,
        ProtocolError::field_value(JOIN, "address", 7)
    );
    for (partitions, bad) in [
        (vec![0u32, 5], 0u64),
        (vec![2, 2], 2),
        (vec![5, 2], 2),
        (vec![2, 5, 9, 9], 9),
    ] {
        let frame = with_section(&storage, 5, 1, |s| {
            *s = partitions.iter().flat_map(|p| p.to_le_bytes()).collect();
        });
        assert_eq!(
            refusal(&frame)?,
            ProtocolError::field_value(JOIN, "partition", bad)
        );
    }
    let empty = with_section(&storage, 5, 1, Vec::clear);
    assert_eq!(
        refusal(&empty)?,
        ProtocolError::count_mismatch(JOIN, "partitions", 0, 1)
    );
    // A partition of u32::MAX is a partition, and one alone is ascending.
    let most = with_section(&storage, 5, 1, |s| *s = u32::MAX.to_le_bytes().to_vec());
    assert_eq!(
        JoinView::from_frame(&frame_of(&most)?)?.partition(0),
        Some(u32::MAX)
    );
    Ok(())
}
