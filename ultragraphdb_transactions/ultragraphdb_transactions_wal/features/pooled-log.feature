Feature: The pooled write-ahead log taken in from longshore
  The log keeps the contract of its design (`docs/add-wal/design.md`): what it is given it keeps, what it cannot take it
  refuses at once, and sets of logs share a backend. Each scenario runs on the simulator.

  Scenario: A log keeps what it is given
    Given a pool created on the simulator, holding one log
    When entries are appended, flushed, read back, cut by a truncation and continued, a record is set, the log is trimmed, and the pool is closed and opened again
    Then the log opens whole with what it held, and its entries and its record read back as they were written

  Scenario: A set refuses at once what it cannot take
    Given a pool created on the simulator, holding one log
    When a call names a stale handle, an entry larger than its class, a truncation or a trim past the log, an identity a log of the set already has or a class there is not, an append beyond the window, or an append to a closed set
    Then each call is refused with its refusal at once, and nothing is submitted for it

  Scenario: Two sets share one backend
    Given two sets planned on one simulated backend, each with its own pool and one log
    When each appends entries to its log
    Then every completion reaches the set that submitted it, and each set reads back its own entries alone
