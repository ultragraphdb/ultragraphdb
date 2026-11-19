/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

//! Arrays of basic strings opened and closed on one line: `[`, basic strings separated by commas, a comma after the
//! last or none, and `]`, with spaces and tabs around each string and comma.

use crate::errors::toml_error::TomlError;
use crate::types::toml_feature::TomlFeature;
use crate::types::toml_invalid::TomlInvalid;
use crate::utils::chars::skip_whitespace;
use crate::utils::string::basic_string;

/// What the scan of an array expects next.
#[derive(Clone, Copy)]
enum Expect {
    /// After `[`: a string or `]`.
    First,
    /// After a string: `,` or `]`.
    Separator,
    /// After a comma: another string or `]`.
    Next,
}

/// The strings of the array whose opening bracket precedes `rest`, in the order written, and the rest of the line
/// after its closing bracket.
///
/// # Errors
///
/// `Unsupported` naming multi-line arrays for an array the line ends inside, a comment counting as the line's end;
/// nested arrays for an array inside it; arrays of values other than basic strings for any other value in it.
/// `Invalid` as a malformed array for a comma missing, doubled or before the first string, and as any basic string's
/// refusal for a string inside it. Each on line `line`.
pub fn array(rest: &str, line: usize) -> Result<(Vec<String>, &str), TomlError> {
    let unsupported = |feature| Err(TomlError::unsupported(feature, line));
    let malformed = || Err(TomlError::invalid(TomlInvalid::MalformedArray, line));
    let mut strings = Vec::new();
    let mut rest = skip_whitespace(rest);
    let mut expect = Expect::First;
    // Bounded by the line: every turn takes at least one character from it.
    for _ in 0..=rest.len() {
        let mut chars = rest.chars();
        let next = chars.next();
        match (expect, next) {
            (_, None | Some('#')) => return unsupported(TomlFeature::MultiLineArrays),
            (_, Some(']')) => return Ok((strings, chars.as_str())),
            (Expect::Separator, Some(',')) => {
                rest = skip_whitespace(chars.as_str());
                expect = Expect::Next;
            }
            (Expect::Separator, Some(_)) | (Expect::First | Expect::Next, Some(',')) => {
                return malformed();
            }
            (Expect::First | Expect::Next, Some('[')) => {
                return unsupported(TomlFeature::NestedArrays);
            }
            (Expect::First | Expect::Next, Some('"')) if !rest.starts_with("\"\"\"") => {
                let (text, after) = basic_string(chars.as_str(), line)?;
                strings.push(text);
                rest = skip_whitespace(after);
                expect = Expect::Separator;
            }
            (Expect::First | Expect::Next, Some(_)) => {
                return unsupported(TomlFeature::ArraysOfOtherValues);
            }
        }
    }
    // Unreachable: the line ends within as many turns as it has characters, and its end is refused above.
    malformed()
}
