/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! EpochClose (515) with `nodes`, `PROTOCOL.md` §13.4: laws L1.5 and L1.14. A command header of `epoch` at 0, `time`
//! at 8, `more` at 16, `nodes` at 17 and `placement` at 24; announcements of 16 bytes and evictions of 16. Order: unused
//! bytes 18–23 and 32–127; `epoch`; `more`; `nodes`; sections; and, across the frames of one close, each continuing
//! frame's `epoch`, `time`, `placement` and `nodes` its predecessor's.

use hegel::TestCase;
use hegel::generators as gs;
use ultragraphdb_protocol_wire::{
    BodyView, CatalogAnnouncement, Command, EpochClose, EpochCloseView, FrameView,
};

use crate::utils::layout::{
    CLUSTER, EPOCH_MAX, FRAME_MAX, built, command_header, field, frame, nonzero_byte, outcome,
    read_back, reserved, sections, sessions, viewed, within,
};

/// A close's fields as drawn.
#[derive(Debug, Clone)]
struct Drawn {
    epoch: u64,
    time: u64,
    more: bool,
    nodes: bool,
    placement: u64,
    announcements: Vec<(u64, u64)>,
    evictions: Vec<[u8; 16]>,
}

fn drawn(tc: &TestCase) -> Drawn {
    let mut announcements: Vec<(u64, u64)> = (0..within(tc, 0, 4))
        .map(|_| (within(tc, 0, 9) as u64, within(tc, 1, 99) as u64))
        .collect();
    announcements.sort_unstable();
    announcements.dedup();
    Drawn {
        epoch: tc.draw(gs::integers::<u64>().min_value(1).max_value(EPOCH_MAX)),
        time: tc.draw(gs::integers::<u64>()),
        more: tc.draw(gs::booleans()),
        nodes: tc.draw(gs::booleans()),
        placement: tc.draw(gs::integers::<u64>()),
        announcements,
        evictions: sessions(tc, 0, 4),
    }
}

/// The close's command header, laid out by hand.
fn fields(close: &Drawn) -> [u8; 128] {
    command_header(&[
        (0, &close.epoch.to_le_bytes()),
        (8, &close.time.to_le_bytes()),
        (16, &[u8::from(close.more), u8::from(close.nodes)]),
        (24, &close.placement.to_le_bytes()),
    ])
}

/// The close's frame, laid out by hand.
fn laid_out(close: &Drawn, header: [u8; 128]) -> Option<Vec<u8>> {
    let announcements: Vec<u8> = close
        .announcements
        .iter()
        .flat_map(|(tenant, version)| {
            tenant
                .to_le_bytes()
                .into_iter()
                .chain(version.to_le_bytes())
        })
        .collect();
    frame(
        Command::EpochClose,
        header,
        &sections(&[announcements, close.evictions.concat()]),
        0,
    )
}

/// The crate's close of the drawn fields.
fn body(close: &Drawn) -> EpochClose {
    let mut out = EpochClose::new(close.epoch, close.time).with_placement(close.placement);
    if close.more {
        out = out.with_more();
    }
    if close.nodes {
        out = out.with_nodes();
    }
    close.announcements.iter().for_each(|(tenant, version)| {
        out.push_announcement(CatalogAnnouncement::new(*tenant, *version))
    });
    close
        .evictions
        .iter()
        .for_each(|session| out.push_eviction(*session));
    out
}

/// L1.5: a close of drawn fields and `nodes` 0 or 1 is the bytes laid out by hand, reads back to its fields, and builds
/// again to the same bytes; a close of 1 to 3 frames, `nodes` the same in each, continues frame by frame.
#[hegel::test]
fn test_a_close_with_nodes_round_trips(tc: TestCase) {
    let close = drawn(&tc);
    let expected = laid_out(&close, fields(&close));
    assert!(expected.is_some());
    assert_eq!(built(&body(&close)).ok(), expected);
    let bytes = expected.unwrap_or_default();
    assert_eq!(
        viewed::<EpochCloseView, _>(&bytes, |view| (
            view.epoch(),
            view.more(),
            view.nodes(),
            view.placement()
        )),
        Ok((close.epoch, close.more, close.nodes, close.placement))
    );
    let again = read_back::<EpochCloseView>(&bytes);
    assert_eq!(again, Some(body(&close)));
    assert_eq!(again.and_then(|rebuilt| built(&rebuilt).ok()), Some(bytes));
    let frames: Vec<Vec<u8>> = (0..within(&tc, 1, 3))
        .filter_map(|_| {
            laid_out(
                &Drawn {
                    more: true,
                    ..close.clone()
                },
                fields(&Drawn {
                    more: true,
                    ..close.clone()
                }),
            )
        })
        .collect();
    let views: Vec<Option<EpochCloseView<'_>>> = frames
        .iter()
        .map(|frame_bytes| {
            FrameView::validate(frame_bytes, CLUSTER, FRAME_MAX)
                .ok()
                .and_then(|frame| EpochCloseView::from_frame(&frame).ok())
        })
        .collect();
    for pair in views.windows(2) {
        let continued = match pair {
            [Some(before), Some(next)] => next.continues(before).map_err(|refusal| refusal.0),
            _ => Err(field(515, "read", 0)),
        };
        assert_eq!(continued, Ok(()));
    }
}

/// L1.14: `nodes` of 2 to 255, or an unused byte of 18 to 23, is refused with its rule's refusal; across the frames of
/// one close, a frame whose `nodes` is not its predecessor's is refused naming `nodes`.
#[hegel::test]
fn test_a_close_breaking_a_rule_of_nodes_is_refused(tc: TestCase) {
    let close = drawn(&tc);
    let mut header = fields(&close);
    match within(&tc, 0, 2) {
        0 => {
            let nodes = u8::try_from(within(&tc, 2, 255)).unwrap_or(2);
            header[17] = nodes;
            let laid = laid_out(&close, header);
            assert!(laid.is_some());
            assert_eq!(
                outcome::<EpochCloseView>(&laid.unwrap_or_default()),
                Err(field(515, "nodes", nodes.into()))
            );
        }
        1 => {
            let at = within(&tc, 18, 23);
            header[at] = nonzero_byte(&tc);
            let laid = laid_out(&close, header);
            assert!(laid.is_some());
            assert_eq!(
                outcome::<EpochCloseView>(&laid.unwrap_or_default()),
                Err(reserved(at))
            );
        }
        _ => {
            let first = Drawn {
                more: true,
                ..close.clone()
            };
            let next = Drawn {
                nodes: !close.nodes,
                ..close.clone()
            };
            let a = laid_out(&first, fields(&first)).unwrap_or_default();
            let b = laid_out(&next, fields(&next)).unwrap_or_default();
            let before = FrameView::validate(&a, CLUSTER, FRAME_MAX)
                .ok()
                .and_then(|frame| EpochCloseView::from_frame(&frame).ok());
            let after = FrameView::validate(&b, CLUSTER, FRAME_MAX)
                .ok()
                .and_then(|frame| EpochCloseView::from_frame(&frame).ok());
            let continued = match (before, after) {
                (Some(before), Some(after)) => {
                    after.continues(&before).map_err(|refusal| refusal.0)
                }
                _ => Ok(()),
            };
            assert_eq!(continued, Err(field(515, "nodes", u64::from(next.nodes))));
        }
    }
}
