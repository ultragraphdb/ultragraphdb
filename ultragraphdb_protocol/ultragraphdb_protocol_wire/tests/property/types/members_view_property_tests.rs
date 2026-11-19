/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! Members (513), `PROTOCOL.md` §13.2: laws L1.6 and L1.15. Storage alone: members of 12 bytes (`kind` 3, three zero
//! bytes, `partition`, `address`) by partition, the addresses interned in member order.

use hegel::TestCase;
use ultragraphdb_protocol_wire::{Command, Members, MembersView, RoleKind};

use crate::utils::layout::{
    built, command_header, field, frame, outcome, read_back, sections, u32s, viewed, within,
};
use crate::utils::node_lists::string_list;

/// Command 513.
const MEMBERS: u16 = 513;

/// 0 to 8 storage members, partitions ascending from 1, each hosted by one of three processes.
fn drawn(tc: &TestCase) -> Vec<(u32, String)> {
    let mut partitions: Vec<u32> = (0..within(tc, 0, 8))
        .map(|_| u32::try_from(within(tc, 1, 64)).unwrap_or(1))
        .collect();
    partitions.sort_unstable();
    partitions.dedup();
    partitions
        .into_iter()
        .map(|partition| {
            (
                partition,
                format!("tcp://storage-{}:7300", within(tc, 1, 3)),
            )
        })
        .collect()
}

/// The reply of `members`, laid out by hand; `kind` the kind of member `at`, every other member's 3.
fn laid_out(members: &[(u32, String)], kind: Option<(usize, u8)>) -> Option<Vec<u8>> {
    let mut addresses: Vec<String> = Vec::new();
    let mut records = Vec::new();
    for (index, (partition, address)) in members.iter().enumerate() {
        let at = addresses
            .iter()
            .position(|a| a == address)
            .unwrap_or_else(|| {
                addresses.push(address.clone());
                addresses.len() - 1
            });
        let number = kind.filter(|(i, _)| *i == index).map_or(3, |(_, k)| k);
        records.extend([number, 0, 0, 0]);
        records.extend(u32s(&[*partition, u32::try_from(at).unwrap_or(0)]));
    }
    let [ends, text] = string_list(&addresses);
    frame(
        Command::Members,
        command_header(&[]),
        &sections(&[records, ends, text]),
        0,
    )
}

/// L1.6: a reply of 0 to 8 storage members is the bytes laid out by hand, reads back to its members, and builds again
/// to the same bytes.
#[hegel::test]
fn test_a_members_reply_of_storage_round_trips(tc: TestCase) {
    let members = drawn(&tc);
    let expected = laid_out(&members, None);
    let mut body = Members::new();
    members
        .iter()
        .for_each(|(partition, address)| body.push_storage(*partition, address.clone()));
    assert!(expected.is_some());
    assert_eq!(built(&body).ok(), expected);
    let bytes = expected.unwrap_or_default();
    assert_eq!(
        viewed::<MembersView, _>(&bytes, |view| (0..view.len())
            .filter_map(|at| Some((
                view.member(at)?.kind(),
                view.member(at)?.partition(),
                view.address(at)?.to_string()
            )))
            .collect::<Vec<_>>()),
        Ok(members
            .iter()
            .map(|(partition, address)| (RoleKind::Storage, *partition, address.clone()))
            .collect())
    );
    let again = read_back::<MembersView>(&bytes);
    assert_eq!(again, Some(body));
    assert_eq!(again.and_then(|rebuilt| built(&rebuilt).ok()), Some(bytes));
}

/// L1.15: a reply holding a member of kind 2 at a drawn index is refused naming `kind`.
#[hegel::test]
fn test_a_compute_member_is_refused(tc: TestCase) {
    let mut members = drawn(&tc);
    if members.is_empty() {
        members.push((1, "tcp://storage-1:7300".to_string()));
    }
    let index = within(&tc, 0, members.len() - 1);
    let laid = laid_out(&members, Some((index, 2)));
    assert!(laid.is_some());
    assert_eq!(
        outcome::<MembersView>(&laid.unwrap_or_default()),
        Err(field(MEMBERS, "kind", 2))
    );
}
