/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

use ultragraphdb_error_protocol::ProtocolError;

use crate::traits::body_view::BodyView;
use crate::types::command::Command;
use crate::types::frame_view::FrameView;
use crate::types::node_list::NodeList;
use crate::types::roster::Roster;
use crate::types::roster_view::RosterView;
use crate::utils::body::read_sections;
use crate::utils::command_header::{CommandHeader, expect_command};
use crate::utils::constants::ABSENT;
use crate::utils::fields::epoch;

impl<'a> RosterView<'a> {
    /// The body of `header` and `body`, checked as [`BodyView::from_frame`] states.
    pub(crate) fn read(header: CommandHeader<'a>, body: &'a [u8]) -> Result<Self, ProtocolError> {
        let command = Command::Roster.number();
        header.unused_zero(&[(0, 12)])?;
        let self_index = header.u32_at(8);
        if self_index != ABSENT {
            return Err(ProtocolError::field_value(
                command,
                "self",
                self_index.into(),
            ));
        }
        let sections = read_sections::<6>(command, body, 0)?;
        let version = header.u64_at(0);
        if version == 0 && sections.get(0).is_empty() {
            let held: usize = (1..6).map(|section| sections.get(section).len()).sum();
            if held != 0 {
                // Lossless: a `usize` is at most 64 bits.
                return Err(ProtocolError::count_mismatch(
                    command,
                    "roster",
                    held as u64,
                    0,
                ));
            }
            return Ok(Self {
                version,
                nodes: NodeList::EMPTY,
            });
        }
        let version = epoch(command, "version", version, false)?;
        let nodes = NodeList::read(command, &sections, None, true)?;
        Ok(Self { version, nodes })
    }
}

impl<'a> BodyView<'a> for RosterView<'a> {
    const COMMAND: Command = Command::Roster;

    type Body = Roster;

    /// Checks, in `PROTOCOL.md` §13.26's order: command header bytes 12–127 zero; `self` [`crate::ABSENT`]
    /// ([`ProtocolError::field_value`] `"self"`); the sections; in a request, `version` 0 and no node, every section
    /// empty ([`ProtocolError::count_mismatch`] `"roster"`, the sections' bytes, 0); a reply as
    /// [`crate::NodesView`] checks a Nodes from `version` on, with no node allowed.
    fn from_frame(frame: &FrameView<'a>) -> Result<Self, ProtocolError> {
        Self::read(expect_command(frame, Self::COMMAND)?, frame.body())
    }

    fn to_body(&self) -> Result<Roster, ProtocolError> {
        Ok(if self.version == 0 {
            Roster::request()
        } else {
            Roster::reply(self.version, self.nodes.to_nodes())
        })
    }
}
