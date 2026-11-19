/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! The `[compute]` table (design D6): laws L2.3 and L2.4 of `openspec/changes/stage-5-9-compute-role/notes/laws.md`.

use hegel::TestCase;
use ultragraphdb_common_service_config::ServiceConfig;

use crate::utils::drawn::{KEY_CHARACTERS, address, coin, within, word};

/// A compute instance's file: its `[compute]` table holding `lines`, beside a table of another setting.
fn compute(lines: &str) -> String {
    format!("[cluster]\nsystem_address = \"tcp://system:7100\"\n[compute]\n{lines}")
}

/// Stage 5.9's L2.3: a drawn advertised address and 1 to 8 drawn tags read back as drawn, the tags in the order written.
#[hegel::test]
fn test_a_drawn_address_and_tags_read_back_as_drawn(tc: TestCase) {
    let advertised = address(&tc);
    let count = within(&tc, 1, 8);
    let tags: Vec<String> = (0..count).map(|_| word(&tc, KEY_CHARACTERS, 32)).collect();
    let written: Vec<String> = tags.iter().map(|tag| format!("\"{tag}\"")).collect();
    let text = compute(&format!(
        "advertised_address = \"{advertised}\"\ntags = [{}]\n",
        written.join(", ")
    ));
    let read = ServiceConfig::parse(text.as_bytes()).ok();
    assert_eq!(
        read.as_ref()
            .and_then(|config| config.compute().advertised_address()),
        Some(advertised.as_str()),
        "{text}"
    );
    let expected: Vec<&str> = tags.iter().map(String::as_str).collect();
    assert_eq!(
        read.as_ref().map(|config| config.compute().tags()),
        Some(expected),
        "{text}"
    );
}

/// Stage 5.9's L2.4: a compute instance's file naming no `compute.tags`, its address drawn present or absent, reads as
/// the one tag `query`, the tag node-discovery names.
#[hegel::test]
fn test_a_file_naming_no_tags_reads_query(tc: TestCase) {
    let lines = if coin(&tc) {
        format!("advertised_address = \"{}\"\n", address(&tc))
    } else {
        String::new()
    };
    let text = compute(&lines);
    let read = ServiceConfig::parse(text.as_bytes()).ok();
    assert_eq!(
        read.as_ref().map(|config| config.compute().tags()),
        Some(vec!["query"]),
        "{text}"
    );
}
