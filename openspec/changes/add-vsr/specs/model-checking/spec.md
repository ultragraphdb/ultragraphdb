## ADDED Requirements

### Requirement: Replication model-checked
The model checker SHALL check `longshore_vsr`'s replicas with stateright's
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
protocol's rules on the replica's statechart SHALL be proved of the Lean
chart's rows, each with a counter-chart for which its negation is proved
(*Replication proved in Lean*). A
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
- **WHEN** a row of the replica's Lean chart lets a recovering replica send a vote, or enters fast mode other than on its durable marker
- **THEN** the rule's theorem fails to prove, `lake build` fails naming it, and the pull request does not pass

### Requirement: Replication proved in Lean
The theorems T1 to T11 SHALL be proved in Lean over a model of a group:
the replica's chart, written in Lean and the source of its generated
`statechart!` declaration; the paper's definitions of its guards and
actions; and an environment of crashes, a disk and a bus that loses,
duplicates, reorders and delays, written as the driver's contract,
which the explorer checks against the real driver. The proofs SHALL hold
for every run and every group size, and SHALL depend on no axiom beyond
Lean's standard ones. The protocol's rules on the chart (R1 to R7 of
`vsr-verification.md`) SHALL be theorems of its rows. Every step the
actor models and the stress simulator take SHALL be replayed against the
model as `statecharts`' refinement of a proved model requires, with the
abstraction of a replica's state, events and outputs, and steps from
states generated from the model's invariant at the edges of their
domains. The replica's values SHALL be domains generated from Lean, and
its rotation and quorum functions generated from Lean with their proofs.
Until a theorem is proved, the models SHALL check it as a property. What
the replay establishes SHALL be stated as it is: proved by exhaustion for
every step within the models' bounds, given the trusted base, and
evidence beyond them.

#### Scenario: A theorem proved
- **WHEN** T4 is proved over the model and `lake build` checks it
- **THEN** the committed log is a prefix on every replica in every view of every run, for groups of any size, and `#print axioms` lists only Lean's standard axioms

#### Scenario: The replica refines the model
- **WHEN** every step of the actor models and of a stress run is replayed against the Lean model
- **THEN** every step matches on label, configuration, state and outputs, as many steps were replayed as offered, and every row of the replica's chart was taken

#### Scenario: A vote from recovering
- **WHEN** a row of the Lean chart lets `recovering` send a `DoViewChange`
- **THEN** the theorem of R1 fails to prove, and no declaration is generated from that chart in a passing build
