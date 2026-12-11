# Checking ultragraphdb_cluster_vsr and ultragraphdb_transactions_wal

Dec 4, 2026 · @Marvin Hansen · revised Dec 9, 2026: the second review · revised Dec 11, 2026: developed in UltraGraphDB
(longshore#96)

How the replication crate and its log are checked: stateright for the protocol, `longshore_explore` for the log and the
driver, loom only where threads meet, and a graph of each replica's state machine to show what the checks reached and
what they missed. The design they check is `UltraGraphDB Distribution Protocol.md`. Nothing here is built. `vsr-verification.md`
turns this into a plan: the replica's chart in full, the rules checked on it when the crate compiles, the order in which
the tests are written, the evidence for speed, and the gaps a second reading of VR Revisited found (Dec 9, 2026).

The crates are checked without Lean, as the log is today. The database's Lean proofs take the theorems below as given
(`UltraGraphDB Distribution Protocol.md`, *What this asks of the layers below*).

## Three levels, one contract between them

| Level | What is checked | With | Assumes |
|---|---|---|---|
| The protocol | Replicas, views, modes, recovery, the exposure bound, witnesses | stateright's actor model, the real replicas as its actors | The driver keeps the contract below |
| The log and the driver | `ultragraphdb_transactions_wal` on its own; one replica's driver: what it writes, syncs and sends, in what order | `longshore_explore` on `SimIo` with the disk's faults, as the log's `wal_model` is explored | The bus keeps its promise |
| Where threads meet | Nothing in `ultragraphdb_cluster_vsr`, which offers no API across threads; an application's queue to a replica's core is the application's own, in the database a partition's `PartitionMailbox` | loom (`--cfg loom`), the owning crate's `loom` target | `openspec/notes/Loom-List.md`, item 22 |

The actor model treats a step's writes as atomic, so it cannot see whether a sync completed before a message left. The
driver's exploration sees exactly that and nothing of the protocol. So each level states what it assumes of the one
below, and the level below checks it:

1. In guarded mode a `PrepareOk` leaves only after the sync covering its entry has completed.
2. A fast `PrepareOk` leaves only after the marker "fast from `p`" is synced.
3. `flushed`, as reported, never exceeds what a power loss keeps, nor covers an entry truncated away.
4. A replica missing a peer starts its flush before it sends anything else.
5. A bus loses, duplicates, reorders and delays messages, and alters none unnoticed.
6. A message of a view leaves only after the view, and for `StartView` and `PrepareOk` the log view, are durable;
   `Recovery` only after its nonce is.
7. `EpochStarted` leaves only after the log through the epoch's last op and the epoch's record are durable.

The actor model's network is that of 5, and its storage is what 1 to 4, 6 and 7 make true. The driver's exploration and
the bus conformance suite check 1 to 7 against the real code.

## The protocol in stateright's actor model

The fork `longshore_explore` builds on (`marvin-hansen/stateright`), pinned once in `[workspace.dependencies]` as a
development dependency so that one copy is in the tree, has an actor model and two consensus examples, `examples/raft.rs`
and `examples/paxos.rs`, that are the template. Because the protocol does no I/O, its replicas are the actors
themselves, not a model of them: what is checked is the code that ships. A replica is one deterministic function,
`step(input, outputs)`, with no I/O, clock, allocation or randomness in it, so an actor's handler is one call of it and
the outputs it leaves are the actor's sends and saves.

| stateright | ultragraphdb_cluster_vsr |
|---|---|
| `Actor::on_start(id, storage)` | A replica built, or restarted from what it synced |
| `on_msg` | A message the bus delivered |
| `on_timeout` | A tick, which is all the time a replica has, and a sync completing |
| `Storage`, `Out::save` | What the log and the state record hold once synced |
| `Crash`, `Recover`, `max_crashes` | A crash that loses memory and keeps the disk; how many replicas are down at once |
| `Network::UnorderedNonDuplicating`, `UnorderedDuplicating` | The bus's promise: any order, with or without duplicates |
| `property(Always, …)`, `Sometimes`, `Eventually` | The theorems, the scenarios that must be reachable, progress |
| `within_boundary` | The bounds below |
| `record_msg_in`, `record_msg_out` | The history of submissions and acknowledgements, judged linearizable by stateright's tester |

**Syncs as timers.** `Out::save` makes storage durable within the step that calls it, but a replica's writes become
durable only when a sync completes, later. A test adapter keeps the written, unsynced entries in the replica's memory
and arms a timer per sync. When the checker fires that timer, the adapter saves. A crash before it loses those entries,
as on a machine. Since the checker fires timers in every order against every message, every interleaving of syncs and
messages is explored, with no change to the fork.

**A poisoned entry.** The test application can be told to stop on applying one entry. Each replica that reaches it
stops acting, and the crashes may take all three down, which is the deterministic crash of *The exposure*.

**Theorems, as `Always` properties.** An acknowledged entry is lost only if `f + 1` replicas lose their memory before
reacting; such a loss is at most `W`; a group with `f + 1` amnesiac replicas serves nothing until a loss is declared;
a `recovering` replica's vote is never counted; the committed log is a prefix on every replica in every view; a view
has at most one primary; a backup never applies an uncommitted entry. For membership: a new epoch starts with every entry
the old one committed, in its place; no entry is prepared in an epoch after its `Reconfigure`, and an epoch and view
have at most one primary; a replica retires only when `f' + 1` of the new group have started, and a learner is counted
in no quorum. And a replica given the same inputs in the same order reaches the same state. `stage-8-vsr`
numbers them T1 to T11.

**Liveness, as `Eventually` properties.** `stage-8-vsr` numbers them L1 to L6: with `f + 1` replicas up and in touch an
entry is acknowledged, at `W = 0` too with nothing submitted after it; a view change ends; a recovery ends; a lost
`StartView` is repaired; a reconfiguration completes; a declared loss ends with the group normal. Each is checked on the
paths of a model that end with no fault left to inject, since a fault injected for ever stalls any protocol.

**Scenarios, as `Sometimes` properties.** Each model also states what it must reach: a commit, a completed view change,
a recovery, guarded mode, a declared loss. A model that cannot reach its own scenario fails, so a bound set too tight
does not pass in silence. The graph below makes this systematic.

## Reducing the state

Two techniques do most of the work, in the words of stateright's author: remove state that is not relevant to the
properties checked, and bound the state space. A third follows from them: many small models instead of one large one.

### Remove incidental state

A state the checker stores is everything that hashes into it. Whatever does not change what a replica does next is left
out of that hash, or out of the build.

- **Diagnostics are compiled out.** Counters, traces and statistics exist only outside `--cfg longshore_explore`, as
  `longshore_common`'s are compiled out of the log's explorations (`scripts/explore.sh`).
- **Where memory sits is incidental.** A replica holds entries in registered buffers. Two states holding the same
  entries in different buffers are one state, so a replica hashes the entries it holds, not the slots.
- **Arrival order that decides nothing.** `PrepareOk`s counted toward a quorum are a set of replicas, never a list.
- **Bodies are a byte.** The test format carries one byte of body, with the real header, chain and checksum, so the
  chain is checked and bodies cost no states.
- **History only for properties.** The history records submissions and acknowledgements, not every message.
- **Clocks are timers.** No replica reads a clock in a model. A timeout is an event the checker may fire at any moment,
  so time adds no states and every timing is still explored.
- **Nonces are bounded.** A recovery nonce is drawn from a counter per restart, bounded by the crashes allowed.
- **Losses are delays.** As stateright notes, a lost message is indistinguishable from one delayed forever while no
  property inspects the network. Models run without loss, and timers fire early, so retransmission paths are explored
  without the states loss adds.

**A hash that leaves out too much hides bugs.** `longshore_explore` audits each merge of two states, and the same check
belongs here. Until the fork reports merges to a visitor (*Open questions*), each model runs once at its smallest
bounds with every field hashed, and must give the same discoveries and the same coverage as the reduced run.

### Bound the space

Every model states its bounds in `within_boundary` and in its configuration:

| Bound | Typical | Why it is enough |
|---|---|---|
| Replicas | 3 (`f = 1`); 5 (`f = 2`) in one model | Quorum intersection and amnesia of `f + 1` already appear at 3; 5 checks nothing depends on 3 |
| Submissions | 1 to 3 | Two entries in flight expose ordering; a third exposes the pipeline |
| Views | Up to 2 changes | One change, and a change during a change |
| Crashes at once | 1, or `f + 1` for amnesia | One for guarded mode, `f + 1` for loss |
| Pipeline depth | 2 | Two prepares in flight |
| `W` | 0, and 1 entry | Disk acknowledgement, and the smallest exposure |
| Network | Non-duplicating; duplicating in one model | Duplicates enlarge the space and matter only to retransmits and stale replies |

### Many small models

One model with every bound raised explores mostly states nobody needed. Each family of scenarios gets a model whose
bounds make its own scenario deep and everything else shallow:

| Model | Bounds | Must reach |
|---|---|---|
| `normal` | 3 replicas, 3 submissions, no crash, `W` 0 and 1 | Commit, pipelining, an acknowledgement held back by `W`, one at `W = 0` with nothing submitted after it |
| `view_change` | 3, 2, 1 crash, 2 view changes | `DoViewChange` choosing a log, a divergent suffix truncated, a lost `StartView` sent again, a voter restarting from its disk in the new view |
| `guarded` | 3, 2, 1 crash | Fast to guarded with its flush first and announced at once, guarded back to fast |
| `amnesia` | 3, 1, 2 crashes at once | `recovering` stuck, a declared loss ending in a declared view, a loss of at most `W` |
| `recovery` | 3, 2, 1 crash and restart, duplicating | Recovery completed, a stale response ignored, a replacement ignoring its predecessor's responses |
| `poison` | 3, 2, 3 crashes, one entry poisoned | The poisoned entry never acknowledged |
| `shared_link` | 2 groups of 3, 1 submission each, 1 crash | Messages of two groups on one link kept apart; the two groups led by different replicas in view 0, and a crash pausing only the group its replica led |
| `five` | 5 replicas, 1 submission, 3 crashes at once | Amnesia and recovery at `f = 2` |
| `fast_path` | 3 replicas and 2 senders, commuting and conflicting entries, 1 crash | A fast acknowledgement, a fallback, a replay after a view change (after G1) |
| `replace` | 3 replicas and 1 joining, 1 submission before and 1 after, 1 crash | One replica replaced: `Reconfigure` committed, the new epoch in view 0, the old replica retired |
| `grow_shrink` | 3 to 5 and 5 to 3, 1 submission in each epoch | A threshold changed; a message of the old epoch answered with `NewEpoch`; a joining replica told again by a replica that stays |
| `reconfigure_view_change` | 3 and 1 joining, 1 submission, 1 crash of the primary after `Reconfigure` is prepared | A new primary finishing a reconfiguration; one that finds it uncommitted |
| `learner` | 3 and 1 learner, 2 submissions | A learner following with no vote, then named in a configuration |

Their union, not any one of them, must cover the graph. Seeded random walks (`spawn_simulation`)
run the same properties at bounds too large to exhaust, to reach long histories the small models
cannot. Models run side by side as parts of `scripts/explore.sh` (`make explore`), on macOS and in the Linux container.

Where the checks run was decided on 2026-12-11: `make test` runs the fast checks, `make explore` the rest. The checks
within a pull request's time budget run in `make test`: units, properties, the scenarios, the allocation guard, short
seeded runs of the models and of the stress simulator, and the coverage run where it fits the budget. The models' full
runs at their bounds, the driver's exploration, the deliberate bugs and the stress simulator's long campaigns run under
`make explore`, which `make test` never runs.

### The stress simulator

Exhaustive models are small by design. What they cannot reach, long histories with many faults at once, a stress
simulator reaches: whole groups of real replicas, their journals on the simulated disk and their bus on the simulated
network, driven from one seed, as TigerBeetle's VOPR drives its replicas. The seed chooses the group's size, the
workload, and when replicas crash, restart with or without their disks, are cut off, lose or corrupt sectors, and join
or leave. Because `step` is deterministic, a run is its seed: a failure replays as an ordinary test from the seed and the
commit, and each replica is run twice from the same inputs and must end in the same state, byte for byte. The simulator
checks the theorems on every step, the linearizability of what was acknowledged, and that a group whose faults stay
within what the protocol tolerates makes progress once they stop. Its coverage of the graph is reported beside the
models', so a transition only the simulator reaches, or one nothing reaches, is seen.

## Coverage from a graph of the state machine

Bounds cut scenarios out, and a model that never reached a branch cannot have found the bug in it. `Sometimes`
properties name a few scenarios by hand. A graph of each replica's state machine names all of them.

### The notation

The graph is drawn in the Linear Statechart Notation (M. Samek, "State Machine Modeling for the AI Era: The Linear
Statechart Notation", preprint, Nov 25, 2026, `doi.org/10.5281/zenodo.24519411`; the notation free for anyone to use,
its reference implementation `github.com/QuantumLeaps/ai-statechart` under MIT). The paper is about the notation and
its file format, not about checking. Using the graph as a map of what checks reached is this note's idea.

What the paper gives:

- **A drawing computed from the model.** A state machine is an outline of rows in model order, one row per element.
  A state is a row with its name and a rail; nesting is indentation. Under each state come its entry and exit actions,
  its initial transition, its history and its transitions, in that fixed order, then its substates. A transition
  runs to a vertical lane and ends on its target's rail; transitions to one target share a lane. An internal
  transition, which changes no state, ends in a stub. A choice is a subtree of guarded branches in evaluation order,
  `[else]` last, and may nest. The drawing has no stored geometry and changes only where the model changes, so two
  versions of a model differ, in text and in drawing, exactly where their behaviour does.
- **A text format, QModel** (`.qmodel`, XML). One fact per line; every element referred to by its name, never by a
  position or a generated ID; states flat, each naming its superstate in `super`; code verbatim in CDATA; no derived
  data; one canonical form, so two files describing the same model are byte for byte the same. A checker reports what
  a schema cannot: unknown states, cycles in the hierarchy, a signal handled twice in one state, an initial
  transition whose target is not a substate.
- **Briefs.** A guard or action whose code begins with an ordinary comment is drawn by that comment's text.
- **A way of working.** The AI edits the text; the person reviews the drawing and the diff. The paper measures it on
  one model: the QModel edit wrote a tenth of the tokens the laid-out SCXML edit did.
- **Limits it states.** No orthogonal regions: the paper does not cover them and its implementation does not support
  them. A model is tied to one framework, which sets the language of its code; the paper names Rust as one, but the
  published schema allows only QP's `qpc` and `qpcpp`.

### The replica's graph

A replica's status and its mode are orthogonal, and the notation has no regions, so the mode nests under each role
(`primary_fast`, `primary_guarded`, and the same for a backup). States are flat with unique names, so each name says
both. A crash is not a transition: it discards the machine, and a restart is its initial transition. Most protocol
events change no state, so most of the graph is internal transitions and their choices, and that is where its value
lies. The outline below follows the drawing's row order (`->` a transition, `■` an internal one, `◇` a branch):

```
● -> starting
starting
  START
    ◇ [marker guarded or clean]           -> backup            // rejoin from disk, catch up
    ◇ [else]                              -> recovering        // marker fast
normal
  START_VIEW_CHANGE, PRIMARY_MISSED       -> view_change       inherited by every state below
  ● -> backup
  primary
    ● -> primary_fast
    SUBMIT                                ■
    PREPARE_OK
      ◇ [quorum, within W]                ■                    // commit, acknowledge
      ◇ [quorum, above W]                 ■                    // commit, hold the acknowledgement
      ◇ [else]                            ■
    primary_fast
      PEER_MISSED
        ◇ [f + 1 left]                    -> primary_guarded   // flush first
        ◇ [else]                          ■
    primary_guarded
      PEER_BACK
        ◇ [more than f + 1]               -> primary_fast      // sync the marker first
        ◇ [else]                          ■
  backup
    ● -> backup_fast
    PREPARE
      ◇ [older view]                      ■
      ◇ [newer view]                      ■                    // catch up
      ◇ [next op, chain holds]            ■                    // hold, write, PrepareOk
      ◇ [gap]                             ■                    // ask for what is missing
      ◇ [duplicate]                       ■                    // answer again
      ◇ [else]                            ■                    // no room: refuse
    COMMIT                                ■
    backup_fast
    backup_guarded
view_change
  DO_VIEW_CHANGE
    ◇ [quorum, new primary]               -> primary
    ◇ [else]                              ■
  START_VIEW                              -> backup
recovering
  RECOVERY_RESPONSE
    ◇ [f + 1 normal, primary among them]  -> backup
    ◇ [stale nonce]                       ■
    ◇ [else]                              ■
  NO_QUORUM                               -> stopped
stopped
  DECLARE_LOSS                            -> backup
```

This outline is abridged, and was written before membership and the second review: the full chart, with `transitioning`,
`leaving`, learners, the declared view and the mode named by the primary, is proposed in `vsr-verification.md`.

The graph is not a file of its own: it is written in Rust, in the crate it describes, as the next section shows.
`ultragraphdb_transactions_wal` gets a graph too: opening, scanning, a torn end, a corrupt entry, writing, syncing, truncating,
trimming.

### The statechart in Rust

The paper keeps two artifacts, a model and the code generated from it, and a workflow to keep them in step. Here
there is one. The statechart is a Rust macro invocation, `statechart!`, which keeps the format's rules (one fact per
line, names never positions, flat states each naming its parent, rows in the drawing's order) and is the only source.
`rustc` checks it, the same declaration expands to the dispatch, and the drawing, the QModel file and the coverage map
are derived from it by tests. The paper's direction is turned around: the model is not the source of the code, the
code is the source of the model. Nothing needs Node, XML or a generator step, and no dependency is added beyond `ultrastate_graph`, already in the tree.

```rust
statechart! {
    machine Replica, context ReplicaCore, event Input, signal Signal;
    initial -> starting;

    state starting {
        START {
            [marker_guarded_or_clean] -> backup / rejoin_from_disk;
            [else]                    -> recovering;
        }
    }
    state normal {
        initial -> backup;
        START_VIEW_CHANGE, PRIMARY_MISSED -> view_change;
    }
    state primary : normal {
        initial -> primary_fast;
        SUBMIT / prepare;
        PREPARE_OK {
            [quorum_within_w] / commit_and_acknowledge;
            [quorum_above_w]  / commit_hold_acknowledgement;
            [else];
        }
    }
    state primary_fast : primary {
        PEER_MISSED {
            [f_plus_one_left] -> primary_guarded / flush_first;
            [else];
        }
    }
    // backup, backup_fast, backup_guarded, view_change, recovering, stopped
}
```

A row holds names only; the code is in methods of the context, ordinary Rust that the compiler, clippy and the mutants
see. A method's name is its brief: `quorum_within_w` is drawn as "quorum within w". As in the paper, the brief lives
with the code and needs no field of its own. A row without a target is an internal transition. States are declared in
the order of the drawing's rows, a state after its parent, so the declaration reads as the outline it draws.

**What one declaration gives.**

| Output | How | In the paper's workflow |
|---|---|---|
| `State`, the transition identities (a row's index in the graph), `const GRAPH` | Expansion of the macro | Reading the model |
| Dispatch: one loop over a `match` on the state and, in it, on the signal, a signal a state does not name going to its parent by a constant assignment | Static code the optimizer can inline; exits, the action and entries by a constant table of parents a few levels deep; the initial chain is followed to a leaf | Code generated for QP |
| An unknown state, signal, guard or action | `rustc`: an unknown variant or method, at the name | The checker's name rules |
| A signal named twice in a state, states out of the outline's order, an initial target that is not below its state, a state with substates and no initial transition, a state that cannot be reached | `const` assertions, each naming its state | The rest of the checker |
| A choice that does not end in `[else]` | The grammar: every outcome of a choice is a row, drawn and counted; `[else] pass;` leaves the event to the parent | Not in the paper, whose choices may omit `else` |
| Marks | One in each generated arm, for each state entered, and for each signal no state handled, by the leaf it arrived in; compiled only with the crate's `cover` feature, which users turn on for their tests; written to a static table beside the machine, outside the model's state | Marks placed by hand |
| The drawing as text | Section 2.11 of the paper, ported: rows, indentation, nesting guides, lanes shortest first, a glyph where a line joins a lane and where a lane arrives, stubs, choices, folded states, levels | The reference renderer |
| The QModel export | For the reference implementation's interactive view and its focus | The model file |

All of it is one crate, `ultrastate_graph` (`add-statechart`, done; in the repository ultrastate, a git dependency
pinned in `[workspace.dependencies]`), with the counting and the renderer behind features its users turn on for their
tests, so `ultragraphdb_cluster_vsr`, `ultragraphdb_transactions_wal` and any other machine of this repository share it. The counts are kept per machine type in a process, and a binary's explorations run side
by side in one. So counts are read only by coverage runs: test targets of their own that run their models one after
another, reading and resetting the table between them. A row counted as taken was executed, even if the checker then
dropped its successor at a boundary; that a scenario's result was seen is what the model's reachability properties show.

**The workflow.**

1. The AI edits the macro.
2. `cargo check` reports a broken rule at its line, in seconds.
3. The drawing is rendered from the declaration on demand; no copy is kept as a file or compared by a test.
4. The person reviews the declaration's diff and the drawing rendered before and after it: the paper's "review the
   drawing and the diff". For focus on a state or a transition, the exported QModel opens in the reference
   implementation.

The departure from the paper: its model holds the code and generates the implementation, so the model can be edited
without the code. Here the model is the code's skeleton and is edited with it.

### The observed graph

A run of the checks compares the counters of every row taken with the declared graph in memory, as the log's coverage
run does, and fails naming each row never taken; it writes no file. Rendered on demand, the observed drawing is the
declared one with each row's count and each row never taken marked, so its difference from the declared drawing is
exactly the coverage gap, line by line, in its context. This is the paper's diff of
two versions, used to compare what the protocol can do with what the checks made it do.

Each model is compared on its own, and their union too. The pstack plugin's statechart skill (cited
in the paper, section 5.2) goes the other way: it draws the states a TLA+ model checker reached. Here the declared graph
comes first and the checker is measured against it.

**What a run reports.**

| Level | Covered when | Checked |
|---|---|---|
| States | Every state entered | Every pull request (`make test`): the union of the models |
| Transitions and branches | Every transition and branch, the `else` included, taken | Every pull request (`make test`): the union |
| Inherited transitions | Every transition of a superstate taken from each leaf state below it | Every pull request (`make test`): the union |
| Pairs | Every pair of transitions one replica can take in a row | Reported; a floor that only rises. The previous transition is kept outside the hashed state, so a pair seen only on a merged path is not counted: the figure can fall short, never overstate |
| Group configurations | Every tuple of the replicas' leaf states, up to symmetry, the graph allows | Reported; tuples the protocol forbids, such as two primaries in a view, are `Always` properties |
| Ignored signals | Each signal a leaf state received and no state handled | Reported: a message a protocol drops in silence shows here, and either is declared as a transition or is shown harmless |

Each model also names the transitions it exists to reach, and fails if it misses one.

### Covering much without exploring much

The graph serves both halves of the aim: no scenario over-explored, as many scenarios as possible covered.

- **Raise only the bound a gap needs.** An unreached branch says what it needs: a second view change, a third crash,
  a duplicate. Bounds stay at the smallest that reach every model's targets.
- **Drop what adds nothing.** Two models whose observed graphs and pairs are the same cover the same scenarios; one
  of them goes, or its bounds are cut.
- **Measure the cost of coverage.** A run reports states explored per transition or pair first reached. A model whose
  states grow while its coverage does not is exploring one scenario over and over, and is the first to cut.

## The log and the driver in `longshore_explore`

The log is explored as it is today (`wal_model`, `make explore`): real code on `SimIo`, every decision asked of a chooser, states merged by a
digest that leaves out history, with every merge audited. Its scenarios: writes completing out of order and a power
loss among them; a torn write of the state record; a corrupt entry with a valid successor against a torn end; a trim and
a truncate across a crash. The properties: what the log reports flushed survives any power loss, recovery finds every
entry it reported flushed and no entry it never wrote, and a corrupt entry is reported, never cut away.

One replica's driver is explored with a scripted peer behind a `LocalBus`, checking contract items 1 to 4. A deliberate
bug for each must be found.

## Loom where threads meet

A replica's core is one thread, so nothing inside it shares memory, and `ultragraphdb_cluster_vsr` offers no API across threads
(`stage-8-vsr`, V1). An application on another core that submits entries to a replica's core does so through its own
queue: in the database a partition's `PartitionMailbox`, whose loom model `openspec/notes/Loom-List.md` lists (item 22).
So `stage-8-vsr` adds no loom model. If a later change gives the crate a cross-core API, such as
publishing `durable` or `committed` to other cores, a loom model `vsr_model` comes with it.

## Deliberate bugs

Each level must find its own, under `--cfg longshore_mutant`, each bug built into a library of its own and run as a
target `vsr_mutant_<bug>`, as the log's are as `wal_mutant_<bug>` (`make explore`):

| Bug | Found by |
|---|---|
| A `recovering` replica's vote counted | `amnesia`, `recovery` |
| An acknowledgement above `durable + W` | `normal`, `amnesia` |
| A backup applying an uncommitted entry | `view_change` |
| `DoViewChange` choosing a shorter log | `view_change` |
| A stale `RecoveryResponse` accepted | `recovery` |
| A guarded `PrepareOk` before its sync | The driver's exploration |
| A fast `PrepareOk` before its marker is synced | The driver's exploration |
| A corrupt entry with a valid successor taken for the end | The log's exploration |
| Messages of two groups crossed on one link | `shared_link` |
| A submission accepted after `Reconfigure` in its epoch | `replace` |
| A new epoch started in the old epoch's view | `reconfigure_view_change` |
| A replica retired before `f' + 1` of the new group started | `replace`, `grow_shrink` |
| A learner's `PrepareOk` counted | `learner` |
| A message of an earlier epoch accepted | `grow_shrink` |
| A backup's rising `flushed` never reported | `normal` (L1 at `W = 0`) |
| A guarded primary counting a replica that has not flushed | `guarded`, `amnesia` |
| A message of a view sent before the view is durable | The driver's exploration; `view_change` with the adapter's record |
| `EpochStarted` before the epoch's log is flushed | The driver's exploration; `replace` |
| A replacement reusing its predecessor's nonce | `recovery` |
| Guarded mode announced only at the next heartbeat | `guarded`; P10 of `vsr-verification.md` |
| A view's primary chosen by the view alone, not by the view and the group | `shared_link`, with two groups whose view-0 primaries must differ |
| A fetched entry taken that does not chain | `view_change`, the stress simulator |

`cargo-mutants` then runs over both crates (`scripts/mutants.sh <crate> --diff <base>`): a mutant no check catches
fails the run unless `.cargo/mutants.toml` lists it with a reason.

## Open questions

- The fork could report merged states to a visitor, so the merge audit of `longshore_explore` applies to actor models
  too, in place of the run with every field hashed.
- Symmetry: clients are interchangeable, and so are identical groups. Replicas are not, because a view fixes its
  primary. A rewrite that renumbers replicas and rotates views with them would make them so, if the fork's `Rewrite`
  can express it.
- The QModel export: the schema allows only `qpc` and `qpcpp` as a framework. Either Quantum Leaps adds `rust`, or the
  export holds briefs only and is used to draw, not validated.
- `macro_rules!` parses nested choices by recursion, but a slip in its syntax gives a terse "no rules expected" error.
  Tests of malformed input keep the grammar honest. If the errors prove too poor, a procedural macro on `std`'s
  `proc_macro` alone, without `syn`, gives better ones, at the cost of a small crate of its own.
- Settled in `add-statechart`: other machines move to `statechart!` one a change, a machine when its coverage has a
  known gap or it is being changed anyway; in this repository the log's life (`LIFE_GRAPH`) is the first.
- What floors should pair and configuration coverage hold to before G1?
- Settled 2026-12-11: the replica's drawing is rendered on demand and kept as no file, and coverage is compared in
  memory, as the log's drawing (`model/log.txt`) was removed when it came to this repository.

## Sources

- stateright, the fork: `src/actor/model.rs` (crashes, recovery, lossy networks, boundaries), `src/actor/network.rs`,
  `src/checker.rs` (BFS, DFS, simulation, symmetry, visitors), `examples/raft.rs`, `examples/paxos.rs`.
- M. Samek, [State Machine Modeling for the AI Era: The Linear Statechart Notation](https://doi.org/10.5281/zenodo.24519411),
  preprint, Nov 25, 2026, CC BY 4.0: read in full on Dec 4, 2026.
- [ai-statechart](https://github.com/QuantumLeaps/ai-statechart), the reference implementation: README,
  `schema/qmodel-1.xsd`, `models/toaster.qmodel`.
- This repository: `openspec/changes/stage-8-vsr/specs/model-checking/spec.md`; `ultragraphdb_transactions_wal`'s
  `tests/model/` (`wal_model`, its explorations and campaigns) and `tests/README.md`; `scripts/explore.sh`,
  `scripts/mutants.sh`, `scripts/fuzz.sh`.
