# pooled-log Specification

## Purpose
The pooled write-ahead log `ultragraphdb_transactions_wal`, taken in from longshore with its history: logs of entries kept
in chunks of one pool file, one sync making every log of a set durable, held to the contract of its `docs/add-wal/design.md`.
It stands beside the `Wal` of `ultragraphdb_transactions_log` until stage 6.4 puts it behind `OrderedLog`.

## Requirements
### Requirement: The pooled write-ahead log taken in from longshore
The repository SHALL hold the write-ahead log `ultragraphdb_transactions_wal`, taken from longshore with its history,
which SHALL keep the contract of its `docs/add-wal/design.md` and the requirements of its `docs/requirements.md`, built
on longshore's generic crates taken as git dependencies, and SHALL pass, as it did in longshore, its unit, property,
model, allocation and contract tests, its explorations with each of its deliberate bugs found, and its fuzz targets.

#### Scenario: A log keeps what it is given
- **GIVEN** a pool created on the simulator, holding one log
- **WHEN** entries are appended, flushed, read back, cut by a truncation and continued, a record is set, the log is
  trimmed, and the pool is closed and opened again
- **THEN** the log opens whole with what it held, and its entries and its record read back as they were written

#### Scenario: A set refuses at once what it cannot take
- **GIVEN** a pool created on the simulator, holding one log
- **WHEN** a call names a stale handle, an entry larger than its class, a truncation or a trim past the log, an identity
  a log of the set already has or a class there is not, an append beyond the window, or an append to a closed set
- **THEN** each call is refused with its refusal at once, and nothing is submitted for it

#### Scenario: Two sets share one backend
- **GIVEN** two sets planned on one simulated backend, each with its own pool and one log
- **WHEN** each appends entries to its log
- **THEN** every completion reaches the set that submitted it, and each set reads back its own entries alone

