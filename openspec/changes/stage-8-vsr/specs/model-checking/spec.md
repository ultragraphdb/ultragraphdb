## ADDED Requirements

### Requirement: Replication model-checked
The model checker SHALL check `ultragraphdb_cluster_vsr`'s replicas with stateright's
actor model, the real replicas as its actors, in the small bounded models
of `vsr-checking.md`, with the theorems T1 to T11 as properties, the
liveness properties L1 to L6 as eventual properties within each model's
bounds, and each model's scenarios as reachability properties. The union of the models
SHALL reach every state, transition and branch of the replica's
statechart. The protocol state SHALL be a plain value that stateright
clones and hashes, with entries of one-byte bodies and tiny planned sizes,
and syncs completing as timer events, so a crash loses what no sync
covered. A deliberate bug for each theorem SHALL be found, and for each of
these: a message of an older view acted on, a duplicate `PrepareOk`
counted twice, a replica with a corrupt entry voting, a new epoch started
in the old epoch's view, a submission accepted after a `Reconfigure`
entry, a replica retired before the new group had started, and a
learner's answer counted in a quorum, a backup's rising `flushed` never
reported, a guarded primary counting a replica that has not flushed, a
message of a view sent before the view is durable, `EpochStarted` sent
before the epoch's log is flushed, a replacement reusing its
predecessor's nonce, and a fetched entry taken that does not chain. The
protocol's rules on the replica's statechart SHALL be checked when the
crate compiles, each with a source file that breaks it and is refused. A
stress simulator SHALL also run
the real replicas from a seed, far beyond the models' bounds, with the
same properties, and replay a failing run from its seed.

#### Scenario: Theorems hold within the bounds
- **WHEN** the models run within their bounds
- **THEN** every state reached keeps T1 to T11

#### Scenario: The graph covered
- **WHEN** every model has run
- **THEN** every transition and branch of the replica's statechart was taken by at least one model

#### Scenario: Deliberate bugs found
- **WHEN** the models run with `--cfg longshore_mutant` for each deliberate bug
- **THEN** each is found, and its failing path replays as an ordinary test

#### Scenario: Liveness within the bounds
- **WHEN** a model's faults leave `f + 1` replicas up and in touch
- **THEN** every path within its bounds that ends without further faults ends with each submitted entry acknowledged, at `W = 0` too

#### Scenario: A protocol rule broken in the chart
- **WHEN** a row of the replica's statechart lets a recovering replica send a vote, or enters fast mode other than on its durable marker
- **THEN** the crate does not compile, and the error names the state and the rule
