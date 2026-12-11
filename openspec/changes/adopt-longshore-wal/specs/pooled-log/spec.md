## ADDED Requirements

### Requirement: The pooled write-ahead log taken in from longshore
The repository SHALL hold the write-ahead log `ultragraphdb_transactions_wal`, taken from longshore with its history,
which SHALL keep the contract of its `docs/add-wal/design.md` and the requirements of its `docs/requirements.md`, built
on longshore's generic crates taken as git dependencies, and SHALL pass, as it did in longshore, its unit, property,
model, allocation and contract tests, its explorations with each of its deliberate bugs found, and its fuzz targets.

#### Scenario: Its suites pass here
- **WHEN** `cargo test -p ultragraphdb_transactions_wal` runs
- **THEN** every test passes, as in longshore at the move

#### Scenario: Each deliberate bug is found
- **WHEN** `make explore` builds each of the log's 21 deliberate bugs
- **THEN** its exploration reports a broken property, and the run fails if one is not found
