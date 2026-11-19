/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

use crate::types::toml_kind::TomlKind;

/// A value of the subset: a basic string with its escapes resolved, a decimal integer, a boolean, or an array of basic
/// strings on one line.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TomlValue {
    /// A basic string, its escapes resolved.
    String(String),
    /// A decimal integer.
    Integer(i64),
    /// `true` or `false`.
    Boolean(bool),
    /// An array of basic strings opened and closed on one line, its strings in the order written, their escapes
    /// resolved.
    Strings(Vec<String>),
}

impl TomlValue {
    /// The value's kind.
    #[must_use]
    pub fn kind(&self) -> TomlKind {
        match self {
            Self::String(_) => TomlKind::String,
            Self::Integer(_) => TomlKind::Integer,
            Self::Boolean(_) => TomlKind::Boolean,
            Self::Strings(_) => TomlKind::Strings,
        }
    }
}
