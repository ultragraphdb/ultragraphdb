/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! Arrays of basic strings on one line (settings-toml, as stage 5.9 modifies it): cases C2.18 to C2.26 of that stage's
//! `notes/corner-cases.md`. The features outside the subset an array can use, C2.22 to C2.24, are refused by name with
//! the other features in `toml_document_unsupported_tests.rs`; here, each once more inside a table, so the line counts.

use ultragraphdb_tool_bdd::{Context, TestResult};
use ultragraphdb_tool_toml::{TomlDocument, TomlErrorEnum, TomlFeature, TomlInvalid, TomlValue};

use crate::utils::refusal::refusal;

/// The one value of the document `v = <text>`.
fn value(text: &str) -> TestResult<TomlValue> {
    let document = TomlDocument::parse(format!("v = {text}\n").as_bytes())?;
    let table = document.tables().first().context("the root table")?;
    Ok(table
        .entries()
        .first()
        .context("one entry")?
        .value()
        .clone())
}

/// An array of `strings`, as written in the test.
fn strings(strings: &[&str]) -> TomlValue {
    TomlValue::Strings(strings.iter().map(ToString::to_string).collect())
}

/// C2.18: an empty array, with or without whitespace inside, holds no string.
#[test]
fn test_an_empty_array_holds_no_string() -> TestResult {
    for text in ["[]", "[ ]", "[\t]", "[ \t ]"] {
        assert_eq!(value(text)?, strings(&[]), "{text}");
    }
    Ok(())
}

/// C2.19: one string or several, a trailing comma or none, spaces and tabs around each string and comma.
#[test]
fn test_strings_are_read_in_the_order_written() -> TestResult {
    let cases: [(&str, &[&str]); 6] = [
        (r#"["x"]"#, &["x"]),
        (r#"["x",]"#, &["x"]),
        (r#"[ "x" , "y" , ]"#, &["x", "y"]),
        ("[\t\"y\",\t\"x\"\t]", &["y", "x"]),
        (r#"["b","a","c"]"#, &["b", "a", "c"]),
        (r#"["", ""]"#, &["", ""]),
    ];
    for (text, expected) in cases {
        assert_eq!(value(text)?, strings(expected), "{text}");
    }
    Ok(())
}

/// C2.20: a comma, a bracket, a hash and an escaped quote inside a string are the string's, and its escapes resolve.
#[test]
fn test_what_stands_inside_a_string_is_the_strings() -> TestResult {
    assert_eq!(
        value(r##"["a,b", "]", "#", "\"q\"", "\u00e9", "[x]"]"##)?,
        strings(&["a,b", "]", "#", "\"q\"", "é", "[x]"])
    );
    Ok(())
}

/// C2.21: a comment after the closing bracket is ignored.
#[test]
fn test_a_comment_after_an_array_is_ignored() -> TestResult {
    assert_eq!(value(r#"["x"] # one tag"#)?, strings(&["x"]));
    assert_eq!(value(r#"["x"]# one tag"#)?, strings(&["x"]));
    Ok(())
}

/// The array's strings stand as the value of its key, in its table, beside the keys around it.
#[test]
fn test_an_array_is_a_value_like_any_other() -> TestResult {
    let mut document =
        TomlDocument::parse(b"name = \"dev\"\n[compute]\ntags = [\"query\", \"gpu\"]\nport = 7\n")?;
    assert_eq!(document.string("", "name")?, "dev");
    assert_eq!(
        document.strings("compute", "tags")?,
        vec!["query".to_string(), "gpu".to_string()]
    );
    assert_eq!(document.integer("compute", "port")?, 7);
    document.finish()?;
    Ok(())
}

/// C2.22 to C2.24, in a table on line 3: each refused by its feature's name and the line that opens the array.
#[test]
fn test_an_array_outside_the_subset_is_refused_on_the_line_that_opens_it() -> TestResult {
    let cases = [
        ("tags = [\"a\", 1]", TomlFeature::ArraysOfOtherValues),
        ("tags = [\"a\", [\"b\"]]", TomlFeature::NestedArrays),
        ("tags = [\"a\",", TomlFeature::MultiLineArrays),
    ];
    for (line, feature) in cases {
        let document = format!("[compute]\nname = \"c1\"\n{line}\n\"b\"]\n");
        assert_eq!(
            refusal(document.as_bytes())?,
            TomlErrorEnum::Unsupported { feature, line: 3 },
            "{line}"
        );
    }
    Ok(())
}

/// C2.25: a comma missing between two strings, doubled, alone or before the first string is TOML's to refuse.
#[test]
fn test_a_misplaced_comma_is_a_malformed_array() -> TestResult {
    for text in [
        "[,]",
        r#"[,"x"]"#,
        r#"["x",,"y"]"#,
        r#"["x" "y"]"#,
        r#"["x", , ]"#,
    ] {
        assert_eq!(
            refusal(format!("v = {text}\n").as_bytes())?,
            TomlErrorEnum::Invalid {
                reason: TomlInvalid::MalformedArray,
                line: 1,
            },
            "{text}"
        );
    }
    Ok(())
}

/// C2.26: what follows an array is held to the rule of any value, and a string inside one to the rule of any string.
#[test]
fn test_an_arrays_line_and_strings_follow_the_rules_of_any_value() -> TestResult {
    let cases = [
        (r#"["x"] y"#, TomlInvalid::TrailingCharacters),
        (r#"["x"]]"#, TomlInvalid::TrailingCharacters),
        (r#"["x"#, TomlInvalid::UnterminatedString),
        (r#"["\a"]"#, TomlInvalid::InvalidEscape),
    ];
    for (text, reason) in cases {
        assert_eq!(
            refusal(format!("v = {text}\n").as_bytes())?,
            TomlErrorEnum::Invalid { reason, line: 1 },
            "{text}"
        );
    }
    Ok(())
}
