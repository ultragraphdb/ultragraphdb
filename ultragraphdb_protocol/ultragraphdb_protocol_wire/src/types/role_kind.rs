/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

/// A role's kind (`PROTOCOL.md` §13): compute or storage. Kind 1 is retired and names no role.
///
/// | Number | Kind |
/// |---|---|
/// | 2 | Compute |
/// | 3 | Storage |
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum RoleKind {
    /// A compute node: the client endpoint and the execution of its clients' reads.
    Compute,
    /// A storage process, which hosts partitions.
    Storage,
}

impl RoleKind {
    /// The kind's number, 2 or 3.
    #[must_use]
    pub fn number(self) -> u8 {
        match self {
            RoleKind::Compute => 2,
            RoleKind::Storage => 3,
        }
    }

    /// The kind numbered `number`; `None` for a number no kind has, the retired 1 among them.
    #[must_use]
    pub fn from_number(number: u8) -> Option<RoleKind> {
        match number {
            2 => Some(RoleKind::Compute),
            3 => Some(RoleKind::Storage),
            _ => None,
        }
    }
}
