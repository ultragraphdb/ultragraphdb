/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

use ultragraphdb_error_protocol::ProtocolError;

use crate::traits::body_view::BodyView;
use crate::types::command::Command;
use crate::types::frame_view::FrameView;
use crate::types::node_list::NodeList;
use crate::types::nodes::Nodes;
use crate::types::nodes_view::NodesView;
use crate::utils::body::read_sections;
use crate::utils::command_header::{CommandHeader, expect_command};
use crate::utils::fields::epoch;

impl<'a> NodesView<'a> {
    /// The body of `header` and `body`, checked as [`BodyView::from_frame`] states from the unused bytes on.
    pub(crate) fn read(header: CommandHeader<'a>, body: &'a [u8]) -> Result<Self, ProtocolError> {
        let command = Command::Nodes.number();
        header.unused_zero(&[(0, 12)])?;
        let version = epoch(command, "version", header.u64_at(0), false)?;
        let self_index = header.u32_at(8);
        let sections = read_sections::<6>(command, body, 0)?;
        let nodes = NodeList::read(command, &sections, Some(self_index), false)?;
        Ok(Self {
            version,
            self_index,
            nodes,
        })
    }
}

impl<'a> BodyView<'a> for NodesView<'a> {
    const COMMAND: Command = Command::Nodes;

    type Body = Nodes;

    /// Checks, in `PROTOCOL.md` §5.4's order: the frame's `flags` 0 ([`ProtocolError::field_value`] `"flags"`); command
    /// header bytes 12–127 zero; `version` at least 1; the sections; the string lists (2, 3) and (4, 5); section 0 a
    /// whole number of 16-byte nodes, at least one and at most 1,024 (`"nodes"`); as many addresses as nodes
    /// (`"addresses"`); at most 256 tags (`"tag strings"`); `self` below the nodes' count or [`crate::ABSENT`];
    /// section 1 a whole number of u32s, each below the tags' count; each node in order (`"node"`); each address
    /// (`"address"`); each node's tags (`"node tags"`); the references ending with section 1 (`"tags"`); each tag
    /// (`"tag"`).
    fn from_frame(frame: &FrameView<'a>) -> Result<Self, ProtocolError> {
        let header = expect_command(frame, Self::COMMAND)?;
        let flags = frame.header().flags();
        if flags != 0 {
            return Err(ProtocolError::field_value(
                Self::COMMAND.number(),
                "flags",
                flags.into(),
            ));
        }
        Self::read(header, frame.body())
    }

    fn to_body(&self) -> Result<Nodes, ProtocolError> {
        Ok(Nodes::new(
            self.version,
            self.self_index,
            self.nodes.to_nodes(),
        ))
    }
}
