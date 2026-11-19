/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! Any bytes as a Roster's command header and body (`PROTOCOL.md` §13.26), sealed into a frame: the view never panics; a
//! body it accepts is a request, `version` 0 and every section empty, or a reply of 0 to 1,024 nodes at a `version` of at
//! least 1, and reads back to an owned body that builds a frame its view reads to the same list.
#![no_main]

use libfuzzer_sys::fuzz_target;
use ultragraphdb_protocol_wire::{
    BodyBuilder, BodyView, COMMAND_HEADER_SIZE, Command, FrameView, Header, MAX_FRAME_SIZE,
    NODES_MAX, RosterView,
};

/// The golden frames' cluster.
const CLUSTER: u64 = 0x0123_4567_89AB_CDEF;

/// `data` as a command header, its first 128 bytes, zero where it is shorter, and a body, the rest, sealed into a frame
/// of `command` whose checksums hold; `None` for a body past the largest frame.
fn sealed(command: Command, data: &[u8]) -> Option<Vec<u8>> {
    let (fields, body) = data.split_at(data.len().min(COMMAND_HEADER_SIZE));
    let mut command_header = [0u8; COMMAND_HEADER_SIZE];
    command_header[..fields.len()].copy_from_slice(fields);
    Header::new(CLUSTER, command)
        .with_stream(63)
        .with_command_header(command_header)
        .encode_frame(body)
        .ok()
}

fuzz_target!(|data: &[u8]| {
    let Some(bytes) = sealed(Command::Roster, data) else {
        return;
    };
    let frame = FrameView::validate(&bytes, CLUSTER, MAX_FRAME_SIZE).expect("a sealed frame");
    let Ok(view) = RosterView::from_frame(&frame) else {
        return;
    };
    let nodes = view.nodes();
    assert!(nodes.len() <= NODES_MAX);
    if view.version() == 0 {
        assert!(nodes.is_empty(), "a request holds no node");
        assert_eq!(bytes.len(), 256 + 48, "a request is six empty sections");
    }
    let body = view.to_body().expect("an accepted body reads back");
    let rebuilt = body
        .frame(Header::new(CLUSTER, Command::Roster).with_stream(63))
        .expect("a body its view accepts is built");
    let again = FrameView::validate(&rebuilt, CLUSTER, MAX_FRAME_SIZE).expect("a built frame");
    let reread = RosterView::from_frame(&again).expect("a built frame reads");
    assert_eq!(
        reread.to_body().expect("it reads back"),
        body,
        "the list is kept"
    );
});
