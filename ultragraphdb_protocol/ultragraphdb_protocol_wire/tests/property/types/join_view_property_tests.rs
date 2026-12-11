/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! Join (512), `PROTOCOL.md` §13.1: laws L1.3, L1.4, L1.13, L1.16 and L1.17. A command header of `kind` at 0 and
//! `state` at 1; five sections: a storage process's role address and partitions, a compute node's advertised address
//! and the string list of its tags. Order: unused bytes 2–127; `kind`; `state`; sections; section 0; section 1;
//! section 2; the string list (3, 4) and each tag.

use hegel::TestCase;
use hegel::generators as gs;
use ultragraphdb_error_protocol::ProtocolErrorEnum;
use ultragraphdb_protocol_wire::{Command, Join, JoinView, NodeState, RoleKind};

use crate::utils::layout::{
    assert_builds_as_laid_out, built, command_header, count, field, frame, nonzero_byte, outcome,
    read_back, reserved, sections, u32s, viewed, within,
};
use crate::utils::node_lists::{address, dns_name, string_list, tag};

/// Command 512.
const JOIN: u16 = 512;

/// A compute Join's fields as drawn: its state's number, its advertised address and its tags.
struct Compute {
    state: u8,
    advertised: String,
    tags: Vec<String>,
}

/// One to eight distinct tags, ascending by their bytes.
fn tags(tc: &TestCase) -> Vec<String> {
    let mut drawn: Vec<String> = (0..within(tc, 1, 8)).map(|_| tag(tc)).collect();
    drawn.sort();
    drawn.dedup();
    drawn
}

fn compute(tc: &TestCase) -> Compute {
    Compute {
        state: if tc.draw(gs::booleans()) { 1 } else { 2 },
        advertised: address(tc),
        tags: tags(tc),
    }
}

/// The bytes of a Join laid out by hand: `kind` and `state`, and the five sections.
fn laid_out(fields: [u8; 128], parts: &[Vec<u8>]) -> Option<Vec<u8>> {
    frame(Command::Join, fields, &sections(parts), 0)
}

/// A compute Join's command header and sections.
fn compute_parts(join: &Compute) -> ([u8; 128], Vec<Vec<u8>>) {
    let [ends, text] = string_list(&join.tags);
    (
        command_header(&[(0, &[2, join.state])]),
        vec![
            Vec::new(),
            Vec::new(),
            join.advertised.clone().into_bytes(),
            ends,
            text,
        ],
    )
}

/// The crate's state of a drawn number, 1 or 2.
fn state_of(number: u8) -> NodeState {
    if number == 2 {
        NodeState::Draining
    } else {
        NodeState::Serving
    }
}

/// L1.3: a compute Join of a drawn state, advertised address and tags is the bytes laid out by hand, reads back to
/// its fields, and builds again to the same bytes.
#[hegel::test]
fn test_a_compute_join_round_trips(tc: TestCase) {
    let drawn = compute(&tc);
    let (fields, parts) = compute_parts(&drawn);
    let expected = laid_out(fields, &parts);
    let body = Join::compute(
        state_of(drawn.state),
        drawn.advertised.clone(),
        drawn.tags.clone(),
    );
    assert!(expected.is_some());
    assert_eq!(built(&body).ok(), expected);
    let bytes = expected.unwrap_or_default();
    assert_eq!(
        viewed::<JoinView, _>(&bytes, |view| (
            view.kind(),
            view.state().map(NodeState::number),
            view.advertised().to_string(),
            view.tags().iter().map(str::to_string).collect::<Vec<_>>(),
            view.address().len() + view.partition_count(),
        )),
        Ok((
            RoleKind::Compute,
            Some(drawn.state),
            drawn.advertised,
            drawn.tags,
            0
        ))
    );
    let again = read_back::<JoinView>(&bytes);
    assert_eq!(again, Some(body));
    assert_eq!(again.and_then(|rebuilt| built(&rebuilt).ok()), Some(bytes));
}

/// L1.4: a storage Join from a role address on either carrier, hosting 1 to 8 partitions ascending, `state` 0 and
/// sections 2 to 4 empty, round-trips.
#[hegel::test]
fn test_a_storage_join_round_trips(tc: TestCase) {
    let role_address = if tc.draw(gs::booleans()) {
        format!("tcp://{}:{}", dns_name(&tc, 24), within(&tc, 1, 65_535))
    } else {
        format!("unix:///run/{}.sock", dns_name(&tc, 12))
    };
    let mut partitions: Vec<u32> = (0..within(&tc, 1, 8))
        .map(|_| tc.draw(gs::integers::<u32>().min_value(1)))
        .collect();
    partitions.sort_unstable();
    partitions.dedup();
    let parts = vec![
        role_address.clone().into_bytes(),
        u32s(&partitions),
        Vec::new(),
        Vec::new(),
        Vec::new(),
    ];
    let expected = laid_out(command_header(&[(0, &[3, 0])]), &parts);
    let body = Join::storage(role_address.clone(), partitions.clone());
    assert!(expected.is_some());
    assert_eq!(built(&body).ok(), expected);
    let bytes = expected.unwrap_or_default();
    assert_eq!(
        viewed::<JoinView, _>(&bytes, |view| (
            view.kind(),
            view.state(),
            view.address().to_string(),
            (0..view.partition_count())
                .filter_map(|at| view.partition(at))
                .collect::<Vec<_>>(),
            view.advertised().len() + view.tags().len(),
        )),
        Ok((RoleKind::Storage, None, role_address, partitions, 0))
    );
    let again = read_back::<JoinView>(&bytes);
    assert_eq!(again, Some(body));
    assert_eq!(again.and_then(|rebuilt| built(&rebuilt).ok()), Some(bytes));
}

/// `tags` laid out as a string list in a compute Join's `parts`.
fn retag(parts: &mut [Vec<u8>], tags: &[String]) {
    let [ends, text] = string_list(tags);
    parts[3] = ends;
    parts[4] = text;
}

/// One rule of a compute Join broken in its `fields` and `parts`, and its refusal.
fn break_compute(
    tc: &TestCase,
    drawn: &Compute,
    fields: &mut [u8; 128],
    parts: &mut [Vec<u8>],
    rule: usize,
) -> ProtocolErrorEnum {
    let as64 = |value: usize| value as u64;
    let index = within(tc, 0, drawn.tags.len() - 1);
    match rule {
        0 => {
            let at = within(tc, 2, 127);
            fields[at] = nonzero_byte(tc);
            reserved(at)
        }
        1 => {
            let kind = tc.draw(gs::sampled_from(vec![0u8, 1, 4, 5, 255]));
            fields[0] = kind;
            field(JOIN, "kind", kind.into())
        }
        2 => {
            let state = tc.draw(gs::sampled_from(vec![0u8, 3, 255]));
            fields[1] = state;
            field(JOIN, "state", state.into())
        }
        3 => {
            parts[0] = format!("tcp://{}:1", dns_name(tc, 12)).into_bytes();
            count(JOIN, "address", as64(parts[0].len()), 0)
        }
        4 => {
            let hosted = within(tc, 1, 4);
            parts[1] = u32s(&(1..=u32::try_from(hosted).unwrap_or(1)).collect::<Vec<_>>());
            count(JOIN, "partitions", as64(hosted), 0)
        }
        5 => {
            let mut advertised = drawn.advertised.clone();
            if tc.draw(gs::booleans()) {
                advertised.clear();
            } else {
                advertised.push('/');
            }
            parts[2] = advertised.clone().into_bytes();
            field(JOIN, "advertised", as64(advertised.len()))
        }
        6 => {
            retag(parts, &[]);
            count(JOIN, "tags", 0, 1)
        }
        7 => {
            let nine: Vec<String> = (1..=9).map(|t| format!("t{t}")).collect();
            retag(parts, &nine);
            count(JOIN, "tags", 9, 8)
        }
        8 => {
            let mut changed = drawn.tags.clone();
            changed[index].push('-');
            retag(parts, &changed);
            field(JOIN, "tag", as64(index))
        }
        _ => {
            // A tag repeated, or below the one before: two tags at least, the second made the first or swapped.
            let mut changed = drawn.tags.clone();
            if changed.len() < 2 {
                changed.push(format!("{}0", changed[0]));
            }
            if tc.draw(gs::booleans()) {
                changed[1] = changed[0].clone();
            } else {
                changed.swap(0, 1);
            }
            retag(parts, &changed);
            field(JOIN, "tag", 1)
        }
    }
}

/// L1.13: a Join with one drawn rule broken is refused with that rule's refusal: a compute Join's unused byte, kind,
/// state, role address, partitions, advertised address or tags; a storage Join's state, advertised address or tags.
#[hegel::test]
fn test_a_join_breaking_one_rule_is_refused_with_that_rule(tc: TestCase) {
    if tc.draw(gs::booleans()) {
        let drawn = compute(&tc);
        let (mut fields, mut parts) = compute_parts(&drawn);
        let rule = within(&tc, 0, 9);
        let refusal = break_compute(&tc, &drawn, &mut fields, &mut parts, rule);
        let laid = laid_out(fields, &parts);
        assert!(laid.is_some());
        assert_eq!(outcome::<JoinView>(&laid.unwrap_or_default()), Err(refusal));
        return;
    }
    let mut fields = command_header(&[(0, &[3, 0])]);
    let mut parts = vec![
        b"tcp://storage-1:7300".to_vec(),
        u32s(&[2, 5]),
        Vec::new(),
        Vec::new(),
        Vec::new(),
    ];
    let refusal = match within(&tc, 0, 2) {
        0 => {
            let state = u8::try_from(within(&tc, 1, 255)).unwrap_or(1);
            fields[1] = state;
            field(JOIN, "state", state.into())
        }
        1 => {
            parts[2] = address(&tc).into_bytes();
            count(JOIN, "advertised", parts[2].len() as u64, 0)
        }
        _ => {
            let drawn = tags(&tc);
            let [ends, text] = string_list(&drawn);
            parts[3] = ends;
            parts[4] = text;
            count(JOIN, "tags", drawn.len() as u64, 0)
        }
    };
    let laid = laid_out(fields, &parts);
    assert!(laid.is_some());
    assert_eq!(outcome::<JoinView>(&laid.unwrap_or_default()), Err(refusal));
}

/// L1.16: a compute Join with two rules of its Order line broken is refused with the earlier one's refusal: the unused
/// bytes, the state, a role address, a partition, the advertised address and a tag, in that order.
#[hegel::test]
fn test_a_join_breaking_two_rules_is_refused_with_the_earlier(tc: TestCase) {
    let drawn = compute(&tc);
    let (mut fields, mut parts) = compute_parts(&drawn);
    // The ranks: rules 0, 2, 3, 4, 5 and 8 of `break_compute`, each on bytes no other touches.
    let ranked = [0, 2, 3, 4, 5, 8];
    let first = within(&tc, 0, ranked.len() - 2);
    let second = within(&tc, first + 1, ranked.len() - 1);
    let _later = break_compute(&tc, &drawn, &mut fields, &mut parts, ranked[second]);
    let earlier = break_compute(&tc, &drawn, &mut fields, &mut parts, ranked[first]);
    let laid = laid_out(fields, &parts);
    assert!(laid.is_some());
    assert_eq!(outcome::<JoinView>(&laid.unwrap_or_default()), Err(earlier));
}

/// L1.17: the compute builder refuses exactly when the view refuses the same fields laid out by hand, with the same
/// refusal: an advertised address absent or malformed, no tag, nine, a tag malformed, repeated or out of order.
#[hegel::test]
fn test_a_join_builder_refuses_what_its_view_refuses(tc: TestCase) {
    let mut drawn = compute(&tc);
    match within(&tc, 0, 6) {
        1 => drawn.advertised.push('/'),
        2 => drawn.advertised.clear(),
        3 => drawn.tags.clear(),
        4 => drawn.tags = (1..=9).map(|t| format!("t{t}")).collect(),
        5 => drawn.tags[0].push('-'),
        6 => {
            let first = drawn.tags[0].clone();
            drawn.tags.push(first);
        }
        _ => (),
    }
    let (fields, parts) = compute_parts(&drawn);
    let laid = laid_out(fields, &parts);
    let body = Join::compute(state_of(drawn.state), drawn.advertised, drawn.tags);
    assert_builds_as_laid_out::<_, JoinView>(&body, &laid);
}
