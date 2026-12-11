## ADDED Requirements

### Requirement: Log explored
The model checker SHALL explore `longshore_wal`'s `Logs` on the simulated
disk with logs in one pool, two in one table block and one in another, answering every decision of the log model
through the scripted chooser: the next operation and its log (append,
truncate, trim, reset, record write, read, remove and add, repair, close
and reopen), the order in which entry writes, table writes and syncs
complete, and where a failed sync, a torn write, a corrupt bit, a power
loss or a process exit falls, within stated bounds on entries, chunks,
operations, faults and power losses. The invariants W1 to W12 SHALL be
the properties, checked after every step and every reopening. A
deliberate bug for each of these SHALL be found: `flushed` raised past an
entry not durable; a table entry written with a `flushed` no completed
barrier made durable; a sync submitted before its barrier's table writes
completed; a barrier raising `flushed` of a log truncated under it; a
restart reading beyond the target; the entries between `flushed` and the
target taken without arriving at the target's checksum; a log with ops
missing opened without being held; a held log's table entry changed by a
barrier in anything but its mark; a repair of an open log written before
its mark is durable; an opening that reports before it has written again and synced;
a truncation that takes effect with a write of the log in flight;
appends taken again before a truncation's barrier completed; a dropped
chunk taken before its barrier completed; a table block or a record copy
chosen by the lower number; a record of another log's taken for a log's
own; a hold lost when a barrier writes its block; a held log repairing
into, or freeing, a chunk another log owns; a removal that does not wait
for a record write; the header written before the table is durable; an append into a chunk another log owns; and a log's target raised
past a write of it still in flight.

#### Scenario: Every bounded run keeps the log's contract
- **WHEN** the exploration runs within its bounds
- **THEN** every state it reaches keeps invariants W1 to W12, and every operation accepted is reported exactly once

#### Scenario: Power loss at every point
- **WHEN** a power loss is allowed within the bounds
- **THEN** it is tried after every step, and each reopening finds every op reported flushed in the prefix, or holds its log and reports the op missing or unjudged, or holds it for its table block, or reports its slot unreadable

#### Scenario: Deliberate bugs found
- **WHEN** the exploration runs with `--cfg longshore_mutant` for each of the log's deliberate bugs
- **THEN** each is found, and its failing list of answers replays as an ordinary test
