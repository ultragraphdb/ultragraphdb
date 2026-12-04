## ADDED Requirements

### Requirement: Replication model-checked
The model checker SHALL check `longshore_vsr`'s replicas with stateright's
actor model, the real replicas as its actors, in the small bounded models
of `vsr-checking.md`, with the theorems T1 to T7 as properties and each
model's scenarios as reachability properties. The union of the models
SHALL reach every state, transition and branch of the replica's
statechart. The protocol state SHALL be a plain value that stateright
clones and hashes, with entries of one-byte bodies and tiny planned sizes,
and syncs completing as timer events, so a crash loses what no sync
covered. A deliberate bug for each theorem SHALL be found, and for each of
these: a message of an older view acted on, a duplicate `PrepareOk`
counted twice, and a replica with a corrupt entry voting.

#### Scenario: Theorems hold within the bounds
- **WHEN** the models run within their bounds
- **THEN** every state reached keeps T1 to T7

#### Scenario: The graph covered
- **WHEN** every model has run
- **THEN** every transition and branch of the replica's statechart was taken by at least one model

#### Scenario: Deliberate bugs found
- **WHEN** the models run with `--cfg longshore_mutant` for each deliberate bug
- **THEN** each is found, and its failing path replays as an ordinary test
