/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! Writes the seeds of the fuzz target `wal_blocks` into the folder given,
//! `ultragraphdb_transactions/ultragraphdb_transactions_wal/testdata/fuzz_seeds/wal_blocks`,
//! where `scripts/fuzz.sh` finds them:
//!
//! ```text
//! cargo +nightly run --manifest-path fuzz/Cargo.toml -p ultragraphdb_transactions_wal_fuzz \
//!     --example wal_blocks_seeds -- ultragraphdb_transactions/ultragraphdb_transactions_wal/testdata/fuzz_seeds/wal_blocks
//! ```
//!
//! The blocks the target parses end in checksums, which mutation alone
//! seldom gets right, so without seeds the fuzzer spends its time on the
//! parsers' first refusal. Each seed is the target's eight bytes of picks,
//! then a block of 4,096 bytes written by the crate's own writers: the
//! pool's header of the target's plan, a record, a table block holding a
//! log's entry, and entries of a log with a chain, of an empty log and of
//! a held log, each at the place and within the bounds its picks give.
//! Every seed is read back by the parser it is for before any is written;
//! one that does not read back stops the run, and nothing is written.

use std::path::Path;
use std::{env, fs, io};
use ultragraphdb_transactions_wal::{
    EntryBounds, EntryFields, TABLE_EDGES, entry_get, entry_put, pool_check, pool_put, record_get,
    record_put, table_get, table_seal, table_start,
};

#[path = "../fuzz_targets/wal_blocks_plan.rs"]
mod plan;

const BLOCK: usize = 4096;

/// The picks of an entry: a quota of 4 chunks, 8 chunks in the pool, 8
/// blocks a chunk; the entry at `from`.
fn entry_picks(from: u8) -> [u8; 8] {
    [0, 0, 0, 0, 4, 7, 7, from]
}

/// The bounds the target reads from [`entry_picks`].
const BOUNDS: EntryBounds = [4, 8, 8];

struct Seed {
    name: &'static str,
    pick: [u8; 8],
    block: Vec<u8>,
}

fn refused(what: &str) -> io::Error {
    io::Error::other(format!("{what} does not read back as written"))
}

fn header() -> io::Result<Seed> {
    let mut block = vec![0u8; BLOCK];
    pool_put(&mut block, &plan::config(), plan::TAG);
    if pool_check(&block, &plan::config(), plan::TAG) != Some(true) {
        return Err(refused("the header"));
    }
    Ok(Seed {
        name: "header",
        pick: [0; 8],
        block,
    })
}

fn record() -> io::Result<Seed> {
    let area = b"the user's area of a record";
    let mut block = vec![0u8; BLOCK];
    let place = (2, 1);
    if !record_put(&mut block, 3, place, 11, area)
        || record_get(&block, place) != Some((3, 11, &area[..]))
    {
        return Err(refused("the record"));
    }
    Ok(Seed {
        name: "record",
        pick: [2, 1, 0, 0, 0, 0, 0, 0],
        block,
    })
}

/// A log of ops 1 to 4 in two chunks, flushed through 2.
fn chained() -> (EntryFields, [(u32, u32); 2]) {
    let fields = [7, 1, 1, 0x55, 0, 2, 0x22, 0, 2, 4, 0x44, 1, 1, 0, 0];
    (fields, [(2, 3), (5, 0)])
}

/// An entry written into `block` at `at` and read back within [`BOUNDS`].
fn put_entry(
    block: &mut [u8],
    at: usize,
    fields: &EntryFields,
    chain: &[(u32, u32)],
) -> io::Result<()> {
    let links = u32::try_from(chain.len()).map_err(|_| refused("an entry's chain"))?;
    let bytes = block
        .get_mut(at..)
        .ok_or_else(|| refused("an entry's place"))?;
    if !entry_put(bytes, fields, chain) || entry_get(bytes, BOUNDS) != Some(Some((*fields, links)))
    {
        return Err(refused("an entry"));
    }
    Ok(())
}

fn entry(name: &'static str, fields: &EntryFields, chain: &[(u32, u32)]) -> io::Result<Seed> {
    let mut block = vec![0u8; BLOCK];
    put_entry(&mut block, 0, fields, chain)?;
    Ok(Seed {
        name,
        pick: entry_picks(0),
        block,
    })
}

/// Table block 1, copy 0, of class 1, with two entries: the first a log's,
/// at the place the picks give the target's entry.
fn table() -> io::Result<Seed> {
    let place = [1, 0, 1, 2];
    let at = TABLE_EDGES.0;
    let from = u8::try_from(at).map_err(|_| refused("the table's head"))?;
    let mut block = vec![0u8; BLOCK];
    if !table_start(&mut block, 5, place) {
        return Err(refused("the table block"));
    }
    let (fields, chain) = chained();
    put_entry(&mut block, at, &fields, &chain)?;
    table_seal(&mut block);
    if table_get(&block, place) != Some(5)
        || entry_get(&block[at..], BOUNDS) != Some(Some((fields, 2)))
    {
        return Err(refused("the table block"));
    }
    Ok(Seed {
        name: "table",
        pick: [1, 0, 1, 2, 4, 7, 7, from],
        block,
    })
}

fn seeds() -> io::Result<Vec<Seed>> {
    let (fields, chain) = chained();
    // Ops 5 on, none appended yet: every sum the parent of the beginning.
    let empty = [7, 1, 5, 0x55, 0, 4, 0x55, 0, 0, 4, 0x55, 0, 0, 0, 0];
    // As `chained`, held short with a prefix of 3.
    let mut held = fields;
    held[13] = 1;
    held[14] = 3;
    Ok(vec![
        header()?,
        record()?,
        table()?,
        entry("entry_chained", &fields, &chain)?,
        entry("entry_empty", &empty, &[])?,
        entry("entry_held", &held, &chain)?,
    ])
}

fn main() -> io::Result<()> {
    let Some(dir) = env::args_os().nth(1) else {
        return Err(io::Error::other("usage: wal_blocks_seeds <folder>"));
    };
    let dir = Path::new(&dir);
    let seeds = seeds()?;
    fs::create_dir_all(dir)?;
    for seed in &seeds {
        let mut bytes = seed.pick.to_vec();
        bytes.extend_from_slice(&seed.block);
        fs::write(dir.join(format!("{}.bin", seed.name)), bytes)?;
    }
    println!("{} seeds in {}", seeds.len(), dir.display());
    Ok(())
}
