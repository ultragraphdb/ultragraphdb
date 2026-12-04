## ADDED Requirements

### Requirement: Log explored
The model checker SHALL explore `longshore_wal`'s `Logs` on the simulated
disk with two logs in one pool, answering every decision of the log model
through the scripted chooser: the next operation and its log (append,
truncate, trim, record write, read), the order in which writes, the flush
table and syncs complete, and where a failed sync, a torn write, a corrupt
bit, a power loss or a process exit falls, within stated bounds on
entries, chunks, operations, faults and power losses. The invariants W1 to
W9 SHALL be the properties, checked after every step and every reopening.
A deliberate bug for each of these SHALL be found: `flushed` raised past
an entry not durable; the flush table naming more than a completed sync
made durable; a sync submitted before its batch's table write completed;
a hole classed corrupt within two windows of the table's op, or possibly
torn below it; a truncation that does not wait for writes in flight; a
record copy chosen by the lower number; and an append into a chunk
another log owns.

#### Scenario: Every bounded run keeps the log's contract
- **WHEN** the exploration runs within its bounds
- **THEN** every state it reaches keeps invariants W1 to W9, and every operation accepted is reported exactly once

#### Scenario: Power loss at every point
- **WHEN** a power loss is allowed within the bounds
- **THEN** it is tried after every step, and each reopening finds every op reported flushed, or reports it corrupt or unjudged

#### Scenario: Deliberate bugs found
- **WHEN** the exploration runs with `--cfg longshore_mutant` for each of the log's deliberate bugs
- **THEN** each is found, and its failing list of answers replays as an ordinary test
