/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

use ultragraphdb_protocol_wire::NodeState;
use ultragraphdb_tool_bdd::TestResult;

/// PROTOCOL.md §5.4: `state` 1 serving, 2 draining; every other number names no state.
#[test]
fn test_each_state_has_its_number() -> TestResult {
    for (state, number) in [(NodeState::Serving, 1), (NodeState::Draining, 2)] {
        assert_eq!(state.number(), number);
        assert_eq!(NodeState::from_number(number), Some(state));
    }
    for number in [0, 3, 255] {
        assert_eq!(NodeState::from_number(number), None);
    }
    Ok(())
}
