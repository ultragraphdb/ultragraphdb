/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

use ultragraphdb_core_body::{StringWriter, u32_bytes, write_sections};
use ultragraphdb_error_protocol::ProtocolError;

use crate::traits::body_builder::BodyBuilder;
use crate::types::command::Command;
use crate::types::header::Header;
use crate::types::join::Join;
use crate::types::join_view::JoinView;
use crate::utils::checked_frame::checked_frame;
use crate::utils::command_header::command_header;
use crate::utils::constants::COMMAND_HEADER_SIZE;

impl BodyBuilder for Join {
    const COMMAND: Command = Command::Join;

    fn command_header(&self) -> [u8; COMMAND_HEADER_SIZE] {
        let state = self.state().map_or(0, |state| state.number());
        command_header(&[(0, &[self.kind().number(), state])])
    }

    fn body(&self) -> Vec<u8> {
        // Every tag as given, a repeated one too, so the view refuses what the builder was handed.
        let mut tags = StringWriter::default();
        self.tags().iter().for_each(|tag| {
            let _index = tags.push(tag);
        });
        let (ends, text) = tags.sections();
        write_sections(
            &[],
            &[
                self.address().as_bytes(),
                &u32_bytes(self.partitions()),
                self.advertised().as_bytes(),
                &ends,
                &text,
            ],
        )
    }

    /// The frame of the Join under `header`; a body [`crate::JoinView`] refuses is refused the same way: a storage
    /// process's address or partitions, a compute node's state, advertised address or tags (`PROTOCOL.md` §13.1).
    fn frame(&self, header: Header) -> Result<Vec<u8>, ProtocolError> {
        checked_frame(
            Self::COMMAND,
            &header,
            &self.command_header(),
            &self.body(),
            JoinView::read,
        )
    }
}
