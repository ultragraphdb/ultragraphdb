## MODIFIED Requirements

### Requirement: Settings files are a subset of TOML, parsed in-house
`ultragraphdb_tool_toml` SHALL parse the subset of TOML 1.0 the roles' settings use, and nothing more: blank lines;
comments from `#` to the end of a line, alone or after a value; `[table]` headers with a bare name; keys before any
header, in the root table; `key = value` lines with a bare key (`A–Z`, `a–z`, `0–9`, `_`, `-`); and four value kinds:
basic strings in double quotes with TOML's escapes (`\b`, `\t`, `\n`, `\f`, `\r`, `\"`, `\\`, `\uXXXX`, `\UXXXXXXXX`),
decimal integers with an optional sign and `_` between digits, fitting in an `i64`, the booleans `true` and `false`,
and arrays of basic strings opened and closed on one line, such as a compute node's `tags = ["query", "gpu"]`: `[`,
zero or more basic strings separated by commas, an optional comma after the last, and `]`, with spaces and tabs
around each string and comma. A document the subset accepts SHALL parse to the same tables, keys and values a
conforming TOML 1.0 parser gives it, an array's strings in the order written. The crate SHALL have no external
dependency.

#### Scenario: A settings file parses
- **WHEN** the document `name = "dev"`, `[storage]`, `partition_count = 4  # one per core`, `sync = true` is parsed
- **THEN** the root table holds `name` = `"dev"`, and the table `storage` holds `partition_count` = 4 and `sync` = true

#### Scenario: Escapes and integers follow TOML
- **WHEN** the values `"a\tbé"`, `-1_000` and `+7` are parsed
- **THEN** they are the string `a`, tab, `b`, `é`, and the integers −1000 and 7

#### Scenario: An array of strings parses in the order written
- **WHEN** the document `[compute]`, `tags = [ "query", "high_memory", ]`, `none = []` is parsed
- **THEN** the table `compute` holds `tags`, the strings `query` and `high_memory` in that order, and `none`, no string

#### Scenario: The subset agrees with TOML's own test suite
- **WHEN** every document of the toml-test suite's valid cases that uses only the subset is parsed
- **THEN** each parses to the values the suite's expected JSON states, the documents vendored under `testdata/` with
  their source and version

### Requirement: Anything outside the subset is refused by name
A document using any TOML feature outside the subset SHALL be refused with an error naming the feature and its line,
never parsed in part and never read as something else: dotted keys, quoted keys, literal strings, multi-line strings,
floats, infinities and NaN, offset and local dates and times, arrays holding a value other than a basic string, nested
arrays, arrays spanning lines, inline tables, arrays of tables, hexadecimal, octal and binary integers. Every document
TOML 1.0 itself refuses SHALL be refused too: a duplicate key, a duplicate table, an integer with a leading zero or out
of range, an invalid escape, a key without a value, an array whose commas are missing, doubled or before its first
value, and a line with anything after its value but a comment.

#### Scenario: An array of integers is refused as unsupported
- **WHEN** a document holds `peers = [1, 2]` on line 3
- **THEN** parsing fails with an unsupported-feature error naming arrays of values other than basic strings and line 3

#### Scenario: A nested array is refused as unsupported
- **WHEN** a document holds `peers = [["a"], ["b"]]` on line 2
- **THEN** parsing fails with an unsupported-feature error naming nested arrays and line 2

#### Scenario: An array spanning lines is refused as unsupported
- **WHEN** a document holds `tags = [` on line 2, `"query",` on line 3 and `]` on line 4
- **THEN** parsing fails with an unsupported-feature error naming multi-line arrays and line 2

#### Scenario: A float is refused as unsupported
- **WHEN** a document holds `ratio = 0.5`
- **THEN** parsing fails with an unsupported-feature error naming floats and the line

#### Scenario: A duplicate key is refused as invalid
- **WHEN** a table holds `sync = true` twice
- **THEN** parsing fails with an invalid-document error naming `sync` and the second line

#### Scenario: TOML's invalid documents are refused
- **WHEN** every document of the toml-test suite's invalid cases is parsed
- **THEN** each is refused, as unsupported or as invalid, and none parses
