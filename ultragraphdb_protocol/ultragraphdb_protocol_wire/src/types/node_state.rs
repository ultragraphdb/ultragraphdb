/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

/// A compute node's state in the node list (`PROTOCOL.md` §5.4, §13.1): serving, or draining and taking no new work.
///
/// | Number | State |
/// |---|---|
/// | 1 | Serving |
/// | 2 | Draining |
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum NodeState {
    /// The node takes new work.
    Serving,
    /// The node takes no new work and stops within `transaction_ms` (`PROTOCOL.md` §11.14, *Draining*).
    Draining,
}

impl NodeState {
    /// The state's number, 1 or 2.
    #[must_use]
    pub fn number(self) -> u8 {
        match self {
            NodeState::Serving => 1,
            NodeState::Draining => 2,
        }
    }

    /// The state numbered `number`; `None` for a number no state has.
    #[must_use]
    pub fn from_number(number: u8) -> Option<NodeState> {
        match number {
            1 => Some(NodeState::Serving),
            2 => Some(NodeState::Draining),
            _ => None,
        }
    }
}
