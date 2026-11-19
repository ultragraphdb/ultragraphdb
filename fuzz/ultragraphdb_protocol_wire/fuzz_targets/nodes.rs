/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! Any bytes as a Nodes' command header and body (`PROTOCOL.md` §5.4), sealed into an unflagged frame: the view never
//! panics; a list it accepts holds 1 to 1,024 nodes in its addresses' order, each in its one encoding with 1 to 8 tags
//! ascending, and reads back to an owned list that builds a frame its view reads to the same list. The tags' interning
//! order is the sender's convention (§4.7), so a rebuilt frame equals the input only when the input interned them so.
#![no_main]

use libfuzzer_sys::fuzz_target;
use ultragraphdb_protocol_wire::{
    BodyBuilder, BodyView, COMMAND_HEADER_SIZE, Command, FrameView, Header, MAX_FRAME_SIZE,
    NODE_TAGS_MAX, NODES_MAX, NodesView, is_advertised_address, is_tag,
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
        .with_command_header(command_header)
        .encode_frame(body)
        .ok()
}

fuzz_target!(|data: &[u8]| {
    let Some(bytes) = sealed(Command::Nodes, data) else {
        return;
    };
    let frame = FrameView::validate(&bytes, CLUSTER, MAX_FRAME_SIZE).expect("a sealed frame");
    let Ok(view) = NodesView::from_frame(&frame) else {
        return;
    };
    let nodes = view.nodes();
    assert!((1..=NODES_MAX).contains(&nodes.len()));
    let addresses: Vec<&str> = (0..nodes.len()).filter_map(|i| nodes.address(i)).collect();
    assert_eq!(addresses.len(), nodes.len());
    assert!(
        addresses
            .iter()
            .all(|address| is_advertised_address(address))
    );
    assert!(
        addresses.windows(2).all(|pair| pair[0] < pair[1]),
        "addresses ascend"
    );
    for index in 0..nodes.len() {
        let tags: Vec<&str> = (0..nodes.tag_count(index))
            .filter_map(|at| nodes.tag(index, at))
            .collect();
        assert!((1..=NODE_TAGS_MAX).contains(&tags.len()));
        assert!(tags.iter().all(|tag| is_tag(tag)));
        assert!(
            tags.windows(2).all(|pair| pair[0] < pair[1]),
            "a node's tags ascend"
        );
        assert!(nodes.state(index).is_some());
    }
    let body = view.to_body().expect("an accepted body reads back");
    let rebuilt = body
        .frame(Header::new(CLUSTER, Command::Nodes))
        .expect("a body its view accepts is built");
    let again = FrameView::validate(&rebuilt, CLUSTER, MAX_FRAME_SIZE).expect("a built frame");
    let reread = NodesView::from_frame(&again).expect("a built frame reads");
    assert_eq!(
        reread.to_body().expect("it reads back"),
        body,
        "the list is kept"
    );
});
