/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

mod epoch_close_view_body_view;

use ultragraphdb_error_protocol::ProtocolError;

use crate::types::catalog_announcement::CatalogAnnouncement;
use crate::types::command::Command;
use crate::utils::whole_records::{record_at, record_count};

/// The body of a received EpochClose frame, read in place; see [`crate::EpochClose`] for its layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EpochCloseView<'a> {
    epoch: u64,
    time: u64,
    more: bool,
    nodes: bool,
    placement: u64,
    announcements: &'a [u8],
    evictions: &'a [u8],
}

// A copy moves at most one cache line (Ultra rule 9).
const _: () = assert!(size_of::<EpochCloseView<'static>>() <= 64);

impl<'a> EpochCloseView<'a> {
    /// The epoch closed.
    #[must_use]
    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    /// The close's time, in microseconds of Unix time.
    #[must_use]
    pub fn time(&self) -> u64 {
        self.time
    }

    /// Whether another frame of this close follows.
    #[must_use]
    pub fn more(&self) -> bool {
        self.more
    }

    /// Whether the list of compute nodes changed since the previous close.
    #[must_use]
    pub fn nodes(&self) -> bool {
        self.nodes
    }

    /// The placement version the close announces, 0 for none.
    #[must_use]
    pub fn placement(&self) -> u64 {
        self.placement
    }

    /// This frame taken as the continuation of `before`, a frame of the same close with `more` set (`PROTOCOL.md`
    /// §13.4): its `epoch` and `time` its predecessor's ([`ProtocolError::field_value`] `"epoch"`), its `placement`
    /// ([`ProtocolError::field_value`] `"placement"`) and its `nodes` ([`ProtocolError::field_value`] `"nodes"`). The
    /// subscriber refuses a frame breaking one as a connection error. Each refusal names this frame's value of the field:
    /// for `time`, its `epoch`.
    ///
    /// # Errors
    ///
    /// The refusal of the first field that differs, in that order.
    pub fn continues(&self, before: &EpochCloseView<'_>) -> Result<(), ProtocolError> {
        let command = Command::EpochClose.number();
        if self.epoch != before.epoch || self.time != before.time {
            return Err(ProtocolError::field_value(command, "epoch", self.epoch));
        }
        if self.placement != before.placement {
            return Err(ProtocolError::field_value(
                command,
                "placement",
                self.placement,
            ));
        }
        if self.nodes != before.nodes {
            return Err(ProtocolError::field_value(
                command,
                "nodes",
                u64::from(self.nodes),
            ));
        }
        Ok(())
    }

    /// The number of catalog announcements.
    #[must_use]
    pub fn announcement_count(&self) -> usize {
        record_count::<{ CatalogAnnouncement::SIZE }>(self.announcements)
    }

    /// Announcement `index`; `None` past the last.
    pub fn announcement(&self, index: usize) -> Option<CatalogAnnouncement> {
        record_at::<{ CatalogAnnouncement::SIZE }>(self.announcements, index)
            .map(CatalogAnnouncement::decode)
    }

    /// The number of evicted sessions.
    #[must_use]
    pub fn eviction_count(&self) -> usize {
        record_count::<16>(self.evictions)
    }

    /// Evicted session `index`; `None` past the last.
    #[must_use]
    pub fn eviction(&self, index: usize) -> Option<[u8; 16]> {
        record_at::<16>(self.evictions, index).copied()
    }
}
