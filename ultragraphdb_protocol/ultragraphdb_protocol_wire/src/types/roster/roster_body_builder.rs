/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

use ultragraphdb_error_protocol::ProtocolError;

use crate::traits::body_builder::BodyBuilder;
use crate::types::command::Command;
use crate::types::header::Header;
use crate::types::node_list::write_list;
use crate::types::roster::Roster;
use crate::types::roster_view::RosterView;
use crate::utils::checked_frame::checked_frame;
use crate::utils::command_header::command_header;
use crate::utils::constants::{ABSENT, COMMAND_HEADER_SIZE};

impl BodyBuilder for Roster {
    const COMMAND: Command = Command::Roster;

    fn command_header(&self) -> [u8; COMMAND_HEADER_SIZE] {
        command_header(&[
            (0, &self.version().to_le_bytes()),
            (8, &ABSENT.to_le_bytes()),
        ])
    }

    fn body(&self) -> Vec<u8> {
        write_list(self.nodes())
    }

    /// The frame of the request or the reply under `header`; a body [`crate::RosterView`] refuses is refused the same
    /// way.
    fn frame(&self, header: Header) -> Result<Vec<u8>, ProtocolError> {
        checked_frame(
            Self::COMMAND,
            &header,
            &self.command_header(),
            &self.body(),
            RosterView::read,
        )
    }
}
