/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! The `[compute]` table (design D6; node-discovery, "A compute node joins with what clients need of it"): what of cases
//! C2.4 to C2.10 of `openspec/changes/stage-5-9-compute-role/notes/corner-cases.md` the settings read, the forms being the
//! config service's to check. Every expected value is the text the test writes, or the tag the specification names.

use ultragraphdb_common_service_config::{
    ComputeTable, ServiceConfig, ServiceConfigError, ServiceConfigErrorEnum,
};
use ultragraphdb_tool_bdd::{TestError, TestResult};
use ultragraphdb_tool_toml::{TomlErrorEnum, TomlKind};

/// The settings of a compute instance whose `[compute]` table holds `lines`.
fn compute(lines: &str) -> String {
    format!("[cluster]\nsystem_address = \"tcp://system:7100\"\n[compute]\n{lines}")
}

/// The refusal `parse` gives `text`.
fn refused(text: &str) -> TestResult<ServiceConfigErrorEnum> {
    match ServiceConfig::parse(text.as_bytes()) {
        Ok(config) => Err(TestError::new(format!("accepted as {config:?}"))),
        Err(error) => Ok(error.0),
    }
}

/// A refusal of `compute.<key>` as holding `found` where `expected` is read.
fn wrong_kind(key: &str, expected: TomlKind, found: TomlKind) -> ServiceConfigErrorEnum {
    ServiceConfigErrorEnum::Toml(ultragraphdb_tool_toml::TomlError(
        TomlErrorEnum::WrongKind {
            table: "compute".to_string(),
            key: key.to_string(),
            expected,
            found,
        },
    ))
}

/// The tag of a node whose settings name none is `query` (node-discovery, "A node without tags carries query").
#[test]
fn test_the_default_tag_is_query() -> TestResult {
    assert_eq!(ComputeTable::TAGS_DEFAULT, "query");
    Ok(())
}

/// The advertised address and the tags read back as written, the tags in the order written, not of their bytes (C2.10).
#[test]
fn test_the_address_and_the_tags_read_as_written() -> TestResult {
    let config = ServiceConfig::parse(
        compute("advertised_address = \"tcp://c1.db.example:7080\"\ntags = [\"query\", \"high_memory\"]\n")
            .as_bytes(),
    )?;
    assert_eq!(
        config.compute().advertised_address(),
        Some("tcp://c1.db.example:7080")
    );
    assert_eq!(config.compute().tags(), ["query", "high_memory"]);
    Ok(())
}

/// C2.5: a file naming no tags reads as the one tag `query`, and one naming no address reads none.
#[test]
fn test_a_file_naming_no_tags_reads_query_alone() -> TestResult {
    let config = ServiceConfig::parse(compute("").as_bytes())?;
    assert_eq!(config.compute().tags(), ["query"]);
    assert_eq!(config.compute().advertised_address(), None);
    let empty = ServiceConfig::parse(b"# nothing\n")?;
    assert_eq!(empty.compute().tags(), ["query"]);
    Ok(())
}

/// C2.4: a list written empty reads empty, not as `query`: an administrator who wrote it is told by the config service.
#[test]
fn test_a_list_written_empty_reads_empty() -> TestResult {
    let config = ServiceConfig::parse(compute("tags = []\n").as_bytes())?;
    assert_eq!(config.compute().tags(), Vec::<&str>::new());
    Ok(())
}

/// C2.6 to C2.9: one tag, eight, nine, a repeat or a malformed tag all read as written; the bounds are the check's.
#[test]
fn test_any_list_of_strings_reads_as_written() -> TestResult {
    let lists: [&[&str]; 5] = [
        &["gpu"],
        &["a", "b", "c", "d", "e", "f", "g", "h"],
        &["a", "b", "c", "d", "e", "f", "g", "h", "i"],
        &["gpu", "gpu"],
        &["Query", "high-memory", ""],
    ];
    for list in lists {
        let written: Vec<String> = list.iter().map(|tag| format!("\"{tag}\"")).collect();
        let text = compute(&format!("tags = [{}]\n", written.join(", ")));
        let config = ServiceConfig::parse(text.as_bytes())?;
        assert_eq!(config.compute().tags(), list, "{text}");
    }
    Ok(())
}

/// A tag list written as a string, and an address written as a list, are refused by kind.
#[test]
fn test_a_setting_of_the_wrong_kind_is_refused() -> TestResult {
    assert_eq!(
        refused(&compute("tags = \"query\"\n"))?,
        wrong_kind("tags", TomlKind::Strings, TomlKind::String)
    );
    assert_eq!(
        refused(&compute("advertised_address = [\"tcp://c:1\"]\n"))?,
        wrong_kind("advertised_address", TomlKind::String, TomlKind::Strings)
    );
    Ok(())
}

/// A file listing every problem names both settings of the wrong kind, each first by its kind; a setting of the wrong kind
/// is left untaken and listed again as unread, as every setting of every table is.
#[test]
fn test_every_problem_of_the_table_is_listed() -> TestResult {
    let problems: Vec<ServiceConfigErrorEnum> =
        ServiceConfig::problems(compute("tags = \"query\"\nadvertised_address = 1\n").as_bytes())
            .into_iter()
            .map(|problem: ServiceConfigError| problem.0)
            .collect();
    let first_two = problems
        .get(..2)
        .ok_or_else(|| TestError::new(format!("{problems:?}")))?;
    assert_eq!(
        first_two,
        [
            wrong_kind("advertised_address", TomlKind::String, TomlKind::Integer),
            wrong_kind("tags", TomlKind::Strings, TomlKind::String),
        ]
    );
    Ok(())
}
