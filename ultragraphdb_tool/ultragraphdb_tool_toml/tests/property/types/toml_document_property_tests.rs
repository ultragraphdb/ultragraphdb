/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! A document's arrays of strings (settings-toml, as stage 5.9 modifies it): law L2.6 of that stage's `notes/laws.md`.

use hegel::TestCase;
use hegel::generators as gs;
use ultragraphdb_tool_toml::{TomlDocument, TomlValue};

/// What a drawn string is made of: what a setting's text holds, and every character an array's syntax or a string's
/// escapes could mistake for its own: a comma, the brackets, a hash, a quote, a backslash, a tab, a control character
/// and a character of more than one byte.
const CHARACTERS: &str = "abz09_- ,[]#\"\\\t\u{1}é";

/// A number from `min` to `max`.
fn within(tc: &TestCase, min: usize, max: usize) -> usize {
    tc.draw(gs::integers::<usize>().min_value(min).max_value(max))
}

/// Spaces and tabs, possibly none.
fn space(tc: &TestCase) -> String {
    tc.draw(gs::text().alphabet(" \t").max_size(2))
}

/// `text` as a basic string, by TOML 1.0's escapes: a quote, a backslash and a control character other than tab escaped,
/// everything else as it stands.
fn quoted(text: &str) -> String {
    let mut written = String::from("\"");
    for character in text.chars() {
        match character {
            '"' => written.push_str("\\\""),
            '\\' => written.push_str("\\\\"),
            '\t' => written.push('\t'),
            control if control.is_control() => {
                written.push_str(&format!("\\u{:04X}", u32::from(control)));
            }
            plain => written.push(plain),
        }
    }
    written.push('"');
    written
}

/// L2.6: 0 to 8 drawn strings written as one array, with drawn spaces around each string and comma and a trailing comma
/// or none, parse to the strings in the order drawn, and `strings` reads them back so.
#[hegel::test]
fn test_a_drawn_array_of_strings_reads_back_as_drawn(tc: TestCase) {
    let count = within(&tc, 0, 8);
    let drawn: Vec<String> = (0..count)
        .map(|_| tc.draw(gs::text().alphabet(CHARACTERS).max_size(12)))
        .collect();
    let mut array = format!("[{}", space(&tc));
    for (index, text) in drawn.iter().enumerate() {
        let last = index + 1 == drawn.len();
        array.push_str(&quoted(text));
        array.push_str(&space(&tc));
        if !last || tc.draw(gs::booleans()) {
            array.push(',');
            array.push_str(&space(&tc));
        }
    }
    array.push(']');
    let text = format!("[compute]\ntags = {array}{}\n", space(&tc));
    let parsed = TomlDocument::parse(text.as_bytes()).ok();
    let value = parsed
        .as_ref()
        .and_then(|document| document.tables().get(1))
        .and_then(|table| table.entries().first())
        .map(|entry| entry.value().clone());
    assert_eq!(value, Some(TomlValue::Strings(drawn.clone())), "{text:?}");
    let read = parsed.and_then(|mut document| document.strings("compute", "tags").ok());
    assert_eq!(read, Some(drawn), "{text:?}");
}
