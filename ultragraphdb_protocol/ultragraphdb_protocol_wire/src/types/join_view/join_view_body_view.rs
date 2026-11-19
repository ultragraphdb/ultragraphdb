/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

use ultragraphdb_core_body::StringList;
use ultragraphdb_error_protocol::ProtocolError;

use crate::traits::body_view::BodyView;
use crate::types::command::Command;
use crate::types::frame_view::FrameView;
use crate::types::join::Join;
use crate::types::join_view::{JoinParts, JoinView};
use crate::types::node_state::NodeState;
use crate::types::role_kind::RoleKind;
use crate::utils::body::{read_sections, read_string_list, text};
use crate::utils::command_header::{CommandHeader, expect_command};
use crate::utils::constants::NODE_TAGS_MAX;
use crate::utils::node_text::{is_advertised_address, is_tag};
use crate::utils::whole_records::whole_records;

/// Command 512.
const JOIN: u16 = 512;

/// `len` as the u64 a refusal names; a `usize` is at most 64 bits.
fn as_u64(len: usize) -> u64 {
    len as u64
}

impl<'a> JoinView<'a> {
    /// The body of `header` and `body`, checked in `PROTOCOL.md` §13.1's order: unused bytes 2–127 zero; `kind`, 2 or 3;
    /// `state`, 1 or 2 for kind 2 and 0 for kind 3; the five sections; section 0; section 1; section 2; the string list
    /// (3, 4) and each tag.
    pub(crate) fn read(header: CommandHeader<'a>, body: &'a [u8]) -> Result<Self, ProtocolError> {
        header.unused_zero(&[(0, 2)])?;
        let number = header.u8_at(0);
        let Some(kind) = RoleKind::from_number(number) else {
            return Err(ProtocolError::field_value(JOIN, "kind", number.into()));
        };
        let state_number = header.u8_at(1);
        let state = match kind {
            RoleKind::Compute => NodeState::from_number(state_number),
            RoleKind::Storage => None,
        };
        if state.is_some() != (kind == RoleKind::Compute) || (state.is_none() && state_number != 0)
        {
            return Err(ProtocolError::field_value(
                JOIN,
                "state",
                state_number.into(),
            ));
        }
        let sections = read_sections::<5>(JOIN, body, 0)?;
        let address = role_address(kind, sections.get(0))?;
        let partitions = partitions(kind, sections.get(1))?;
        let advertised = advertised(kind, sections.get(2))?;
        let tags = read_string_list(JOIN, (3, 4), sections.get(3), sections.get(4))?;
        check_tags(kind, &tags)?;
        Ok(Self {
            parts: match state {
                Some(state) => JoinParts::Compute {
                    state,
                    advertised,
                    tags,
                },
                None => JoinParts::Storage {
                    address,
                    partitions,
                },
            },
        })
    }
}

/// Section 0: a storage process's role address, UTF-8, beginning `tcp://` or `unix://`; empty for compute.
fn role_address(kind: RoleKind, bytes: &[u8]) -> Result<&str, ProtocolError> {
    if kind == RoleKind::Compute {
        if !bytes.is_empty() {
            return Err(ProtocolError::count_mismatch(
                JOIN,
                "address",
                as_u64(bytes.len()),
                0,
            ));
        }
        return Ok("");
    }
    let address = text(JOIN, 0, bytes)?;
    if !address.starts_with("tcp://") && !address.starts_with("unix://") {
        return Err(ProtocolError::field_value(
            JOIN,
            "address",
            as_u64(address.len()),
        ));
    }
    Ok(address)
}

/// Section 1: whole u32s, each partition at least 1 and above the one before; none for compute, at least one for storage.
fn partitions(kind: RoleKind, bytes: &[u8]) -> Result<&[u8], ProtocolError> {
    let records = whole_records::<4>(JOIN, 1, bytes)?;
    let mut previous = 0u32;
    for partition in records {
        let partition = u32::from_le_bytes(*partition);
        if partition <= previous {
            return Err(ProtocolError::field_value(
                JOIN,
                "partition",
                partition.into(),
            ));
        }
        previous = partition;
    }
    let count = as_u64(records.len());
    let expected = u64::from(kind == RoleKind::Storage);
    if (count == 0) != (expected == 0) {
        return Err(ProtocolError::count_mismatch(
            JOIN,
            "partitions",
            count,
            expected,
        ));
    }
    Ok(bytes)
}

/// Section 2: a compute node's advertised address in its one encoding (`PROTOCOL.md` §5.4); empty for storage.
fn advertised(kind: RoleKind, bytes: &[u8]) -> Result<&str, ProtocolError> {
    if kind == RoleKind::Storage {
        if !bytes.is_empty() {
            return Err(ProtocolError::count_mismatch(
                JOIN,
                "advertised",
                as_u64(bytes.len()),
                0,
            ));
        }
        return Ok("");
    }
    let address = text(JOIN, 2, bytes)?;
    if !is_advertised_address(address) {
        return Err(ProtocolError::field_value(
            JOIN,
            "advertised",
            as_u64(address.len()),
        ));
    }
    Ok(address)
}

/// The tags: one to eight for compute, each a tag and above the one before by its bytes; none for storage.
fn check_tags(kind: RoleKind, tags: &StringList<'_>) -> Result<(), ProtocolError> {
    let count = tags.len();
    let expected = match kind {
        RoleKind::Storage if count != 0 => Some(0),
        RoleKind::Compute if count == 0 => Some(1),
        RoleKind::Compute if count > NODE_TAGS_MAX => Some(NODE_TAGS_MAX),
        RoleKind::Storage | RoleKind::Compute => None,
    };
    if let Some(expected) = expected {
        return Err(ProtocolError::count_mismatch(
            JOIN,
            "tags",
            as_u64(count),
            as_u64(expected),
        ));
    }
    let mut before: Option<&str> = None;
    for (index, tag) in tags.iter().enumerate() {
        if !is_tag(tag) || before.is_some_and(|before| tag <= before) {
            return Err(ProtocolError::field_value(JOIN, "tag", as_u64(index)));
        }
        before = Some(tag);
    }
    Ok(())
}

impl<'a> BodyView<'a> for JoinView<'a> {
    const COMMAND: Command = Command::Join;

    type Body = Join;

    fn from_frame(frame: &FrameView<'a>) -> Result<Self, ProtocolError> {
        Self::read(expect_command(frame, Self::COMMAND)?, frame.body())
    }

    fn to_body(&self) -> Result<Join, ProtocolError> {
        Ok(match self.state() {
            Some(state) => Join::compute(
                state,
                self.advertised(),
                self.tags().iter().map(str::to_string).collect(),
            ),
            None => Join::storage(
                self.address(),
                (0..self.partition_count())
                    .filter_map(|i| self.partition(i))
                    .collect(),
            ),
        })
    }
}
