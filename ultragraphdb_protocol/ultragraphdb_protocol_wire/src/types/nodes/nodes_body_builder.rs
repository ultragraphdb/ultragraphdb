/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

use ultragraphdb_error_protocol::ProtocolError;

use crate::traits::body_builder::BodyBuilder;
use crate::types::command::Command;
use crate::types::header::Header;
use crate::types::node_list::write_list;
use crate::types::nodes::Nodes;
use crate::types::nodes_view::NodesView;
use crate::utils::checked_frame::checked_frame;
use crate::utils::command_header::command_header;
use crate::utils::constants::COMMAND_HEADER_SIZE;

impl BodyBuilder for Nodes {
    const COMMAND: Command = Command::Nodes;

    fn command_header(&self) -> [u8; COMMAND_HEADER_SIZE] {
        command_header(&[
            (0, &self.version().to_le_bytes()),
            (8, &self.self_index().to_le_bytes()),
        ])
    }

    fn body(&self) -> Vec<u8> {
        write_list(self.nodes())
    }

    /// The frame of the list under `header`; a frame [`crate::NodesView`] refuses is refused the same way, `header`'s
    /// flags among it.
    fn frame(&self, header: Header) -> Result<Vec<u8>, ProtocolError> {
        if header.flags() != 0 {
            return Err(ProtocolError::field_value(
                Self::COMMAND.number(),
                "flags",
                header.flags().into(),
            ));
        }
        checked_frame(
            Self::COMMAND,
            &header,
            &self.command_header(),
            &self.body(),
            NodesView::read,
        )
    }
}
