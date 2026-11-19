/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! The wire-protocol scenarios of the header, checksums and validation, and, in `bodies_steps`, of the bodies.

use cucumber::{World, then, when};
use ultragraphdb_error_protocol::{ProtocolError, ProtocolErrorEnum};
use ultragraphdb_protocol_wire::{
    Command, FrameView, Header, HeaderView, MAX_FRAME_SIZE, RETIRED_COMMANDS, xxh3_64,
    xxh3_64_with_seed,
};
use ultragraphdb_tool_bdd::{Context, TestResult};

/// The golden frames of the unit tests, shared by path.
pub mod utils {
    #[path = "golden.rs"]
    pub mod golden;
    #[path = "golden_bodies.rs"]
    pub mod golden_bodies;
    #[path = "golden_roles.rs"]
    pub mod golden_roles;
    #[path = "node_frames.rs"]
    pub mod node_frames;
    #[path = "system_frames.rs"]
    pub mod system_frames;
    #[path = "term_records.rs"]
    pub mod term_records;
    #[path = "ugs_frames.rs"]
    pub mod ugs_frames;
}

mod bodies_steps;
mod frames_steps;
mod nodes_steps;
mod system_steps;
mod ugs_steps;

use crate::utils::golden::{CLUSTER, CREDIT, GOLDEN, HELLO, READ, put, reseal};

/// The cluster a receiver in these scenarios belongs to: the golden frames'.
const SERVER: u64 = CLUSTER;

/// The state the frame scenarios carry from one step to the next.
#[derive(Debug, Default, World)]
pub struct Steps {
    bytes: Vec<u8>,
    frames: Vec<Vec<u8>>,
    refusals: Vec<ProtocolError>,
    checksums: Vec<(u64, u64)>,
    statement: Option<Result<(), ultragraphdb_protocol_wire::StatementError>>,
    statement_again: Option<Result<(), ultragraphdb_protocol_wire::StatementError>>,
    schemas: Vec<u64>,
    statements: Vec<u64>,
    truncations: usize,
    terms: Vec<(Vec<u8>, Option<String>)>,
    ugs: ugs_steps::UgsSteps,
    system: system_steps::SystemSteps,
    nodes: nodes_steps::NodesSteps,
}

// One header for every frame.

#[when("the golden Hello frame's header is read")]
fn read_hello(w: &mut Steps) -> TestResult {
    w.bytes = HELLO.bytes()?;
    Ok(())
}

#[then("each field holds its golden value, and writing the fields back yields the same 256 bytes")]
fn hello_round_trips(w: &mut Steps) -> TestResult {
    let view = HeaderView::new(&w.bytes).context("a header")?;
    // generate_frames.c's Hello: sequence 1, cluster, release 0x00050000, protocol 1, command 1, the rest zero,
    // command header byte i = i * 7 + 3, a 100-byte body.
    assert_eq!(view.checksum(), 0x51C7_F42A_F2F6_FA27);
    assert_eq!(view.checksum_body(), 0x93CD_9543_2B7D_483F);
    assert_eq!(view.sequence(), 1);
    assert_eq!(view.cluster(), 0x0123_4567_89AB_CDEF);
    assert_eq!(view.size(), 356);
    assert_eq!(view.view(), 0);
    assert_eq!(view.release(), 0x0005_0000);
    assert_eq!(view.protocol(), 1);
    assert_eq!(view.command(), 1);
    assert_eq!(view.stream(), 0);
    assert_eq!(view.replica(), 0);
    assert_eq!(view.flags(), 0);
    assert_eq!(view.reserved(), &[0u8; 62][..]);
    assert_eq!(view.command_header(), &HELLO.command_header());
    let header = view
        .verify(SERVER, MAX_FRAME_SIZE)
        .context("the golden header verifies")?;
    assert_eq!(header.command(), Command::Hello);
    assert_eq!(
        header.encode(view.size(), view.checksum_body()).as_slice(),
        &w.bytes[..256]
    );
    Ok(())
}

// XXH3-64 checksums.

#[when(
    "a header's checksum is computed by this crate and by the xxHash reference implementation over the same bytes"
)]
fn checksum_both_ways(w: &mut Steps) -> TestResult {
    // The reference's value is the one generate_frames.c stored at offset 0, computed by xxhash.h v0.8.3.
    w.checksums = GOLDEN
        .iter()
        .map(|golden| -> TestResult<(u64, u64)> {
            let bytes = golden.bytes()?;
            Ok((xxh3_64(&bytes[8..256]), golden.checksum))
        })
        .collect::<TestResult<_>>()?;
    Ok(())
}

#[then("both give the same 64-bit value")]
fn same_checksum(w: &mut Steps) {
    assert_eq!(w.checksums.len(), 6);
    for (ours, reference) in &w.checksums {
        assert_eq!(ours, reference);
    }
}

// Chunked body checksums.

#[when("one byte of chunk 3 of a 20 KiB body is flipped")]
fn flip_chunk_three(w: &mut Steps) -> TestResult {
    // READ's body is 20,480 bytes: 20,432 of chunks and a 48-byte table. Chunk 3 is body bytes 12,032 to 16,128.
    let mut bytes = READ.bytes()?;
    assert_eq!(bytes.len() - 256, 20 * 1_024);
    bytes[256 + 14_000] ^= 0x01;
    w.refusals = FrameView::validate(&bytes, SERVER, MAX_FRAME_SIZE)
        .err()
        .into_iter()
        .collect();
    Ok(())
}

#[then("the frame is refused with an error naming chunk 3 and its byte range")]
fn chunk_three_named(w: &mut Steps) {
    assert_eq!(
        w.refusals,
        vec![ProtocolError(ProtocolErrorEnum::Chunk {
            index: 3,
            start: 12_032,
            end: 16_128
        })]
    );
    assert!(w.refusals[0].to_string().contains("chunk 3"));
    assert!(w.refusals[0].to_string().contains("12032..16128"));
}

#[when("chunks 1 and 2 of a body are swapped")]
fn swap_chunks(w: &mut Steps) -> TestResult {
    let mut bytes = READ.bytes()?;
    let (one, two) = (256 + 3_840..256 + 7_936, 256 + 7_936..256 + 12_032);
    let chunk_one = bytes[one.clone()].to_vec();
    let chunk_two = bytes[two.clone()].to_vec();
    bytes[one].copy_from_slice(&chunk_two);
    bytes[two].copy_from_slice(&chunk_one);
    w.refusals = FrameView::validate(&bytes, SERVER, MAX_FRAME_SIZE)
        .err()
        .into_iter()
        .collect();
    Ok(())
}

#[then("the frame is refused naming chunk 1")]
fn chunk_one_named(w: &mut Steps) {
    assert_eq!(
        w.refusals,
        vec![ProtocolError(ProtocolErrorEnum::Chunk {
            index: 1,
            start: 3_840,
            end: 7_936
        })]
    );
}

#[when("a frame with a 100-byte body is built")]
fn build_small(w: &mut Steps) -> TestResult {
    let header = Header::new(CLUSTER, Command::Hello)
        .with_sequence(1)
        .with_release(0x0005_0000)
        .with_command_header(HELLO.command_header());
    w.bytes = header
        .encode_frame(&HELLO.data()?)
        .context("a small frame")?;
    Ok(())
}

#[then("its body is 100 bytes, and `checksum_body` is the leaf of that one chunk")]
fn small_has_no_table(w: &mut Steps) -> TestResult {
    assert_eq!(w.bytes.len(), 356);
    assert_eq!(w.bytes, HELLO.bytes()?, "the reference generator's frame");
    let view = HeaderView::new(&w.bytes)?;
    // The leaf of chunk 0: XXH3-64 of the body with seed 0, by the reference implementation.
    assert_eq!(view.checksum_body(), 0x93CD_9543_2B7D_483F);
    assert_eq!(view.checksum_body(), xxh3_64_with_seed(&w.bytes[256..], 0));
    Ok(())
}

#[when(
    "a frame arrives whose body is 3,841 bytes, one byte past the first chunk with no room for a table"
)]
fn arrives_3841(w: &mut Steps) -> TestResult {
    let mut bytes = HELLO.bytes()?[..256].to_vec();
    bytes.extend_from_slice(&[0x3C; 3_841]);
    put(&mut bytes, 40, 256 + 3_841, 4);
    reseal(&mut bytes);
    w.refusals = FrameView::validate(&bytes, SERVER, MAX_FRAME_SIZE)
        .err()
        .into_iter()
        .collect();
    Ok(())
}

#[then("it is refused with an error naming the body's length")]
fn body_length_named(w: &mut Steps) {
    assert_eq!(
        w.refusals,
        vec![ProtocolError(ProtocolErrorEnum::BodyLength { len: 3_841 })]
    );
    assert!(w.refusals[0].to_string().contains("3841"));
}

// Frames are validated before use and never panic.

#[when("a frame whose `cluster` is not the server's arrives")]
fn other_cluster(w: &mut Steps) -> TestResult {
    let mut bytes = CREDIT.bytes()?;
    put(&mut bytes, 32, 0xFEDC_BA98_7654_3210, 8);
    reseal(&mut bytes);
    w.refusals = FrameView::validate(&bytes, SERVER, MAX_FRAME_SIZE)
        .err()
        .into_iter()
        .collect();
    Ok(())
}

#[then("the server answers with an error naming the cluster and closes the connection")]
fn cluster_named(w: &mut Steps) {
    // The decision is this crate's: a ProtocolError, which the server answers and closes on (group 10).
    assert_eq!(
        w.refusals,
        vec![ProtocolError(ProtocolErrorEnum::WrongCluster {
            expected: SERVER,
            found: 0xFEDC_BA98_7654_3210
        })]
    );
    assert!(w.refusals[0].to_string().contains("0xfedcba9876543210"));
}

#[when("a frame with a valid checksum names an unknown command")]
fn unknown_command(w: &mut Steps) -> TestResult {
    let mut bytes = CREDIT.bytes()?;
    put(&mut bytes, 54, 26, 2);
    reseal(&mut bytes);
    assert_eq!(HeaderView::new(&bytes)?.checksum(), xxh3_64(&bytes[8..256]));
    w.refusals = FrameView::validate(&bytes, SERVER, MAX_FRAME_SIZE)
        .err()
        .into_iter()
        .collect();
    // Another connection's frame, validated after the refusal.
    w.frames = vec![READ.bytes()?];
    Ok(())
}

#[then(
    "the connection is closed with an error naming the command, and the server keeps serving other connections"
)]
fn command_named(w: &mut Steps) -> TestResult {
    assert_eq!(
        w.refusals,
        vec![ProtocolError(ProtocolErrorEnum::UnknownCommand {
            command: 26
        })]
    );
    assert_eq!(w.refusals[0].to_string(), "unknown command 26");
    let other = FrameView::validate(&w.frames[0], SERVER, MAX_FRAME_SIZE)
        .context("another frame is served")?;
    assert_eq!(other.command(), Command::Read);
    Ok(())
}

// Commands keep their numbers.

#[when("a frame carries a retired command's number")]
fn retired_number(w: &mut Steps) -> TestResult {
    // Retiring a command removes its variant, so a retired number is a number outside the registry: RETIRED_COMMANDS,
    // 523, and every number never assigned are sent here.
    let numbers: Vec<u16> = RETIRED_COMMANDS
        .iter()
        .copied()
        .chain((0..=u16::MAX).filter(|n| {
            !(1..=25).contains(n)
                && *n != 27
                && !(512..=531).contains(n)
                && !(534..=539).contains(n)
        }))
        // 523 is retired and sent once, as RETIRED_COMMANDS names it.
        .collect();
    assert_eq!(numbers.len(), 65_536 - Command::ALL.len());
    let golden = CREDIT.bytes()?;
    w.refusals = numbers
        .iter()
        .map(|&number| {
            let mut bytes = golden.clone();
            put(&mut bytes, 54, number.into(), 2);
            reseal(&mut bytes);
            FrameView::validate(&bytes, SERVER, MAX_FRAME_SIZE)
                .err()
                .context("an unregistered number is refused")
        })
        .collect::<TestResult<_>>()?;
    w.checksums = numbers.iter().map(|&n| (n.into(), 0)).collect();
    Ok(())
}

#[when("a frame carries command number 300")]
fn replica_number(w: &mut Steps) -> TestResult {
    let number: u16 = 300;
    let mut bytes = CREDIT.bytes()?;
    put(&mut bytes, 54, number.into(), 2);
    reseal(&mut bytes);
    w.refusals = vec![
        FrameView::validate(&bytes, SERVER, MAX_FRAME_SIZE)
            .err()
            .context("a replica command's number is refused")?,
    ];
    w.checksums = vec![(number.into(), 0)];
    Ok(())
}

#[then("that number is refused as an unknown command")]
fn replica_refused(w: &mut Steps) -> TestResult {
    let refusal = w.refusals.first().context("a refusal")?;
    let (number, _) = w.checksums.first().context("the number")?;
    assert_eq!(
        refusal.0,
        ProtocolErrorEnum::UnknownCommand {
            command: u16::try_from(*number)?
        }
    );
    Ok(())
}

#[then("it is refused as an unknown command")]
fn refused_unknown(w: &mut Steps) -> TestResult {
    assert!(!w.refusals.is_empty());
    assert_eq!(w.refusals.len(), w.checksums.len());
    for (refusal, (number, _)) in w.refusals.iter().zip(&w.checksums) {
        assert_eq!(
            refusal.0,
            ProtocolErrorEnum::UnknownCommand {
                command: u16::try_from(*number)?
            }
        );
    }
    Ok(())
}

fn main() -> TestResult {
    futures::executor::block_on(
        Steps::cucumber()
            .fail_on_skipped()
            .run_and_exit(ultragraphdb_tool_bdd::features_dir()?),
    );
    Ok(())
}
