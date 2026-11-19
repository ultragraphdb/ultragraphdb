/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! Roster (537), `PROTOCOL.md` §13.26 as corrected in group 1: laws L1.2, L1.12, L1.16 and L1.17. Order: unused bytes
//! 12–127; `self` `ABSENT`; sections; in a request, every section empty; a reply as a Nodes from `version` on, with no
//! node allowed.

use hegel::TestCase;
use hegel::generators as gs;
use ultragraphdb_protocol_wire::{Command, Roster, RosterView};

use crate::types::nodes_view_property_tests::{
    Parts, break_list_rule, drawn_for_builder, two_rules_refused_with_the_earlier,
};
use crate::utils::layout::{
    EPOCH_MAX, assert_builds_as_laid_out, built, count, field, nonzero_byte, outcome, read_back,
    reserved, viewed, within,
};
use crate::utils::node_lists::{
    NONE, as_read, layout, list, list_frame, list_header, owned, read_list,
};

/// Command 537.
const ROSTER: u16 = 537;

/// L1.2: the request, `version` 0 and six empty sections, and a reply of 0 or more drawn nodes at a `version` of at
/// least 1, are the bytes laid out by hand, read back to their fields, and build again to the same bytes.
#[hegel::test]
fn test_a_roster_round_trips(tc: TestCase) {
    let (version, nodes) = if tc.draw(gs::booleans()) {
        (0, Vec::new())
    } else {
        (
            tc.draw(gs::integers::<u64>().min_value(1).max_value(EPOCH_MAX)),
            list(&tc, 0, 16, 1),
        )
    };
    let expected = list_frame(
        Command::Roster,
        list_header(version, NONE),
        &layout(&nodes),
        0,
    );
    let body = if version == 0 {
        Roster::request()
    } else {
        Roster::reply(version, owned(&nodes))
    };
    assert!(expected.is_some());
    assert_eq!(built(&body).ok(), expected);
    let bytes = expected.unwrap_or_default();
    assert_eq!(
        viewed::<RosterView, _>(&bytes, |view| (view.version(), read_list(&view.nodes()))),
        Ok((version, Some(as_read(&nodes))))
    );
    let again = read_back::<RosterView>(&bytes);
    assert_eq!(again, Some(body));
    assert_eq!(again.and_then(|rebuilt| built(&rebuilt).ok()), Some(bytes));
}

/// L1.12: a Roster with one drawn rule broken is refused with that rule's refusal: an unused byte, a `self` other than
/// `ABSENT`, a request holding bytes in a section past section 0, or a reply broken by a rule of a Nodes' list.
#[hegel::test]
fn test_a_roster_breaking_one_rule_is_refused_with_that_rule(tc: TestCase) {
    let nodes = list(&tc, 1, 12, 2);
    let mut parts = Parts::of(&nodes, within(&tc, 1, 1_000) as u64, NONE);
    let refusal = match within(&tc, 0, 19) {
        0 => {
            let at = within(&tc, 12, 127);
            parts.fields[at] = nonzero_byte(&tc);
            reserved(at)
        }
        1 => {
            let value = u32::try_from(within(&tc, 0, 1_000)).unwrap_or(0);
            parts.fields[8..12].copy_from_slice(&value.to_le_bytes());
            field(ROSTER, "self", value.into())
        }
        2 => {
            parts.fields[..8].copy_from_slice(&0u64.to_le_bytes());
            parts.sections = layout(&[]);
            let section = within(&tc, 1, 5);
            let bytes = within(&tc, 1, 9);
            parts.sections[section] = vec![0; bytes];
            count(ROSTER, "roster", bytes as u64, 0)
        }
        rule => break_list_rule(&tc, ROSTER, &nodes, &mut parts, rule - 3),
    };
    let laid = parts.frame(Command::Roster);
    assert!(laid.is_some());
    assert_eq!(
        outcome::<RosterView>(&laid.unwrap_or_default()),
        Err(refusal)
    );
}

/// L1.16: a Roster reply with two rules of its Order line broken is refused with the earlier one's refusal.
#[hegel::test]
fn test_a_roster_breaking_two_rules_is_refused_with_the_earlier(tc: TestCase) {
    two_rules_refused_with_the_earlier(&tc, true);
}

/// L1.17: the builder refuses exactly when the view refuses the same fields laid out by hand, with the same refusal: a
/// list at `version` 0, or one broken rule of the owned nodes.
#[hegel::test]
fn test_a_roster_builder_refuses_what_its_view_refuses(tc: TestCase) {
    let nodes = drawn_for_builder(&tc);
    let version = if tc.draw(gs::booleans()) {
        0
    } else {
        within(&tc, 1, 1_000) as u64
    };
    let laid = list_frame(
        Command::Roster,
        list_header(version, NONE),
        &layout(&nodes),
        0,
    );
    let body = Roster::reply(version, owned(&nodes));
    assert_builds_as_laid_out::<_, RosterView>(&body, &laid);
}
