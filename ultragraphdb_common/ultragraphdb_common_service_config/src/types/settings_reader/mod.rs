/*
 * SPDX-License-Identifier: Apache-2.0
 * Copyright (c) 2026. Marvin Hansen. All Rights Reserved.
 */

use ultragraphdb_tool_toml::{TomlDocument, TomlError, TomlErrorEnum};

use crate::errors::service_config_error::{ServiceConfigError, ServiceConfigErrorEnum};

/// The tables a settings file may hold, each mirrored by one type. A `[frontend]` table, of the role compute took over (stage
/// 5.9), is refused as an unknown table by its name.
const TABLES: [&str; 11] = [
    "admin",
    "cluster",
    "compute",
    "config",
    "endpoint",
    "metadata",
    "observability",
    "runtime",
    "sequencer",
    "storage",
    "system",
];

/// One reading of settings: each taken from the document, so that [`SettingsReader::finish`] can refuse whatever no read
/// took.
pub(crate) struct SettingsReader {
    document: TomlDocument,
    /// When collecting, every refusal met, the read refused being absent.
    collected: Option<Vec<ServiceConfigError>>,
}

impl SettingsReader {
    /// The reading of `bytes`.
    pub(crate) fn new(bytes: &[u8]) -> Result<Self, ServiceConfigError> {
        let document = TomlDocument::parse(bytes)?;
        if let Some(unknown) = document
            .tables()
            .iter()
            .find(|table| !table.name().is_empty() && !TABLES.contains(&table.name()))
        {
            return Err(ServiceConfigError::unknown_table(unknown.name()));
        }
        Ok(Self {
            document,
            collected: None,
        })
    }

    /// The reading of the file holding `bytes` that goes on past a refusal, so [`SettingsReader::problems`] names them all.
    /// Only a document that does not parse stops it.
    pub(crate) fn collecting(bytes: &[u8]) -> Result<Self, ServiceConfigError> {
        let document = TomlDocument::parse(bytes)?;
        let collected = document
            .tables()
            .iter()
            .filter(|table| !table.name().is_empty() && !TABLES.contains(&table.name()))
            .map(|table| ServiceConfigError::unknown_table(table.name()))
            .collect();
        Ok(Self {
            document,
            collected: Some(collected),
        })
    }

    /// Whether the settings hold the table `table`, a header with no key in it included.
    pub(crate) fn holds(&self, table: &str) -> bool {
        self.document
            .tables()
            .iter()
            .any(|held| held.name() == table)
    }

    /// `error`, or, when collecting, its record and an absent value.
    fn refuse<T>(&mut self, error: ServiceConfigError) -> Result<Option<T>, ServiceConfigError> {
        match self.collected.as_mut() {
            Some(collected) => {
                collected.push(error);
                Ok(None)
            }
            None => Err(error),
        }
    }

    /// Every refusal met, every setting no read took among them.
    pub(crate) fn problems(self) -> Vec<ServiceConfigError> {
        let mut collected = self.collected.unwrap_or_default();
        let known = |table: &str| table.is_empty() || TABLES.contains(&table);
        collected.extend(
            self.document
                .unread()
                .into_iter()
                .filter(|(table, _)| known(table))
                .map(|(table, key)| {
                    ServiceConfigError(ServiceConfigErrorEnum::Toml(TomlError::unread_key(
                        &table, &key,
                    )))
                }),
        );
        collected
    }

    /// The string setting `key` of `table`; `None` when the settings do not name it.
    pub(crate) fn string(
        &mut self,
        table: &str,
        key: &str,
    ) -> Result<Option<String>, ServiceConfigError> {
        self.read(|document| document.string(table, key))
    }

    /// The string setting `key` of `table`, which its table requires: its absence is refused as
    /// [`ServiceConfigError::missing`].
    pub(crate) fn required_string(
        &mut self,
        table: &str,
        key: &str,
    ) -> Result<Option<String>, ServiceConfigError> {
        match self.document.string(table, key) {
            Ok(value) => Ok(Some(value)),
            Err(TomlError(TomlErrorEnum::Missing { .. })) => {
                self.refuse(ServiceConfigError::missing(table, key))
            }
            Err(error) => self.refuse(error.into()),
        }
    }

    /// The array of strings `key` of `table`, its strings in the order written; `None` when the settings do not name it.
    pub(crate) fn strings(
        &mut self,
        table: &str,
        key: &str,
    ) -> Result<Option<Vec<String>>, ServiceConfigError> {
        self.read(|document| document.strings(table, key))
    }

    /// The boolean setting `key` of `table`.
    pub(crate) fn boolean(
        &mut self,
        table: &str,
        key: &str,
    ) -> Result<Option<bool>, ServiceConfigError> {
        self.read(|document| document.boolean(table, key))
    }

    /// The integer setting `key` of `table`, as a `u32`.
    pub(crate) fn u32(
        &mut self,
        table: &str,
        key: &str,
    ) -> Result<Option<u32>, ServiceConfigError> {
        let Some(value) = self.integer(table, key)? else {
            return Ok(None);
        };
        match u32::try_from(value) {
            Ok(fits) => Ok(Some(fits)),
            Err(_) => self.refuse(ServiceConfigError::out_of_range(
                table,
                key,
                value,
                u64::from(u32::MAX),
            )),
        }
    }

    /// The integer setting `key` of `table`, as a `u64`.
    pub(crate) fn u64(
        &mut self,
        table: &str,
        key: &str,
    ) -> Result<Option<u64>, ServiceConfigError> {
        let Some(value) = self.integer(table, key)? else {
            return Ok(None);
        };
        match u64::try_from(value) {
            Ok(fits) => Ok(Some(fits)),
            Err(_) => self.refuse(ServiceConfigError::out_of_range(
                table,
                key,
                value,
                i64::MAX.unsigned_abs(),
            )),
        }
    }

    /// Ends the reading: a setting no read took is refused.
    pub(crate) fn finish(self) -> Result<(), ServiceConfigError> {
        Ok(self.document.finish()?)
    }

    fn integer(&mut self, table: &str, key: &str) -> Result<Option<i64>, ServiceConfigError> {
        self.read(|document| document.integer(table, key))
    }

    /// What `read` takes from the document, a setting it does not hold being absent.
    fn read<T>(
        &mut self,
        read: impl FnOnce(&mut TomlDocument) -> Result<T, TomlError>,
    ) -> Result<Option<T>, ServiceConfigError> {
        match read(&mut self.document) {
            Ok(value) => Ok(Some(value)),
            Err(TomlError(TomlErrorEnum::Missing { .. })) => Ok(None),
            Err(error) => self.refuse(error.into()),
        }
    }
}
