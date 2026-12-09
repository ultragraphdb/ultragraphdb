# Verifying longshore_vsr: correct, and fast

Dec 9, 2026 · @Marvin Hansen · a plan, revised after its first review the same day, and again for proofs in Lean
(`update-statechart-proofs`): nothing here is built

How `longshore_vsr` is shown to be correct and shown to be fast, and in what order its tests are written. It builds on
three documents and repeats none of them: `VSR Distribution Protocol.md` (the protocol), `add-vsr`'s `design.md` (the
contract: V1 to V17, the theorems T1 to T11, the liveness properties L1 to L6, the driver's contract 1 to 7) and
`vsr-checking.md` (the levels of checking: stateright for the protocol, longshore's explorer for the driver, the
statechart as a map of coverage). What this plan adds:

1. **Wrong states made unrepresentable**, by types and by the replica's statechart, so that most rules are kept by the
   compiler or by construction and the data path carries no check it does not need (*Unrepresentable by construction*).
2. **The replica's chart in full**, proposed for task 0.1: written in Lean, shown here as the `statechart!` declaration
   generated from it, with the protocol's own rules proved of its rows (*The replica's chart*).
3. **The order of work**: which tests are written, red, before which code (*The order of work*).
4. **The evidence for correctness**, traced from every part of the contract to the checks that hold it (*Correctness*).
5. **The evidence for speed**: properties of cost that are deterministic, held as tests, and budgets measured on real
   machines, fixed before anything is measured (*Speed*).
6. **The gaps a second reading of VR Revisited found** in the design and the specification, with the failure each
   allowed and where each is now closed (*Gaps found and closed*).
7. **Proofs in Lean**: the theorems T1 to T11 proved over a Lean model of the group, for every run and size, and every
   step of the checks replayed against that model (`update-statechart-proofs`; `add-vsr`, *Replication proved in
   Lean*). The spike `bench/spikes/lean-refinement/` showed the link on a small chart.

The paper is Liskov and Cowling, *Viewstamped Replication Revisited*, MIT-CSAIL-TR-2012-021 (`ctx/vr-revisited.pdf`),
read in full for this plan; section numbers below are its.

## The rule behind the plan

A rule is checked as early as it can be: by the compiler before a test runs; by construction before a property needs
to; by a property before a model checker needs to; by a model before only a stress run would find it. Each step left
leaves less to find later and less to check on the data path.

| Where a rule is kept | How | Example | Costs at run time |
|---|---|---|---|
| The compiler: types | A value that breaks the rule cannot be built | A learner has no `Voter`, so its answer cannot be counted | Nothing |
| Lean: the chart's rows | Theorems of the Lean chart's rows, by `decide`, each with a counter-chart that breaks it | No row of `recovering` sends a vote | Nothing |
| Lean: the protocol | T1 to T11 proved over the model of a group, every run and size | The committed log is a prefix everywhere (T4) | Nothing |
| Construction | The one function that changes a value keeps the rule | `Rows::raise` takes the larger op, so a duplicate counts once | A `max` |
| The edge | Checked once, where bytes become a message | A checksum; a message of an older view dropped before dispatch | One check a message |
| Properties | Hegel, against a reference | Any order and repetition of answers gives the same `committed` | Tests only |
| Models | stateright over the real replicas, within bounds; every step replayed against the Lean model | Refinement, T1 to T11, L1 to L6 | Tests only |
| Stress | The simulator from a seed, beyond the bounds | Long histories, many faults at once | Tests only |
| The explorer | Every completion order of the driver on `SimIo` | A fast `PrepareOk` only after its marker is durable | Tests only |
| Measurement | Benches and X4 | Nanoseconds a step | Nothing |

A replica keeps on the data path only the checks no earlier level can make: a message's checksum (its bytes come from
outside), the chain of its parent checksum (only the bytes can say), and the comparisons that decide the protocol
(a quorum, the exposure bound).

## Unrepresentable by construction

The protocol core is a value (V16). These are the types it is made of, and what each makes impossible. Those that hold
a value (`GroupSize` behind `Configuration`, `Op`, `View`, `Epoch`, the `Voter` token, the positions record) are domains
declared in Lean with a lower and an upper bound and generated as Rust types whose only constructor checks them
(`update-statechart-proofs`, P6), so a theorem's domain and the Rust type's are the same set.

| Rule | Representation | What it removes from the data path | What else holds it |
|---|---|---|---|
| Nothing in a message is used before its checksum holds | `Checked<'a>`, made only by `Format::check` at the edge; handlers take typed views of it (`Prepare<'a>`, `PrepareOk`, ...), never bytes | Every handler's own validation; one check a message | Fuzz targets per parser; the scenario "A damaged message" |
| A message of an older epoch or view reaches no handler | The edge classifies a message by its epoch and view before dispatch (*Signals*); a handler sees only its own epoch and view, or a later view of the view-change protocol | A comparison of views in every handler | Chart rule R5; the deliberate bug "a message of an older view acted on" |
| An answer is counted once; a learner never | `Rows`: one row a voter, indexed by `Voter`, which only `Configuration` makes, and only for its members; `raise` keeps the larger op (V4) | Per-op sets; a duplicate's bookkeeping; `committed` and `durable` are the `(f + 1)`-th of at most five values | Hegel: any order and repetition of answers; T10; deliberate bugs |
| Quorums intersect | `Configuration`: `2f + 1` endpoints or one, distinct, at most the planned size; `f` is derived from it, never set apart | Nothing at run time: the refusal is at `reconfigure` and at plan | The scenario "A configuration of even size"; a property over every size |
| Positions keep their order | `Positions`, fields private: `flushed ≤ prepared`, and on a primary `durable ≤ committed ≤ prepared`; raised only by methods that keep the order | Re-checks scattered through handlers | Debug assertions; an `Always` property in every model |
| A committed entry is never truncated | `truncate` takes a `Divergence`, made only by the chain's comparison and only above `committed` | — | T4; the deliberate bug "`DoViewChange` choosing a shorter log" |
| A truncation never leaves `flushed` above it | `truncate` lowers `flushed` in the same call | — | Driver's contract 3 |
| Fast only on a durable marker | No `mode` field: a replica's mode is its chart leaf, and every row into `primary_fast` and `backup_fast` is a branch of `FAST_DURABLE` | A mode that could disagree with the marker | Chart rule R2; driver's contract 2 |
| A message of a view leaves only after the view is durable | `Durable<View>`, a token made only where `VIEW_DURABLE` is handled, and required by the outbox for any message of that view | — | Driver's contract 6; the deliberate bug |
| A recovering replica votes and answers nothing | Vote messages are built from `&Voting`, which only a normal or view-change phase lends | — | Chart rules R1 and R3; T3 |
| A status's data exists only in that status | `Phase`, an enum with the data of each status: the `Rows` of a primary, the tally of a view change, the nonce and responses of a recovery, the count of `EpochStarted`s of a replica leaving | `Option`s and stale fields; and, for the checks, states that differ only in data no status uses (*The cost of checking at scale*) | The agreement of `Phase` with the chart's leaf: a `debug_assert` after every dispatch, and part of the one well-formedness property every model checks once a state |
| An entry is neither copied nor lost | `Held`: a handle to a registered buffer, not `Clone`, released by one call | Copies of bodies | P4; the allocation guard |
| A journal request or an event always finds room | The plan sizes the outbox for the most of them one step can give (V16) | An error path on every request | A plan test at the largest step |
| A flush starts before a view change, and a primary hears from idle backups | The plan refuses timers out of order (V13) | — | A plan test |
| A nonce is never reused | `Nonce { incarnation, counter }` (V8) | — | The model `recovery` |
| Nothing is allocated past build | Every table a fixed array sized by the plan | The allocator | The allocation guard, through every scenario |

Two of these are kept partly at run time, and the plan says so rather than claim more: the agreement of `Phase` with the
chart's leaf, since a statechart's leaf and its context's data are two values, and the `Configuration`'s size, which
comes from the application's call. Making the first a matter of construction, by letting a statechart's states own
their data, was weighed and not taken: it would make the machine a large value that is no longer `Copy`, change
`longshore_statechart` throughout, and check nothing faster than a one-byte comparison a state does
(*The cost of checking at scale*).

## The replica's chart

The replica's dispatch is one `statechart!` declaration (`longshore_statechart`, `docs/statechart.md`), generated from
the replica's chart written in Lean (`update-statechart-proofs`): the chart the theorems are proved over is the chart
the replica runs. Status and mode are read from its leaf and kept nowhere else. The declaration below, shown as the
emitter prints it because it reads more easily than its Lean form, is proposed as the contract's chart for task 0.1;
its drawing, `crates/longshore_vsr/model/replica.txt`, is what the review reads once it compiles.
`vsr-checking.md`'s outline is the abridged first version of it.

### Signals

`step` turns one input into one or more events and dispatches each. The edge does two things before dispatch, so that
no handler repeats them: it checks a message (`Checked`), and it classifies it by the replica's epoch and view.

| Signal | What makes it |
|---|---|
| `SUBMIT`, `RECONFIGURE`, `CHECKPOINTED`, `DECLARE_LOSS`, `RETIRE` | A call of the application |
| `OPENED`, `FLUSHED`, `VIEW_DURABLE`, `FAST_DURABLE`, `NONCE_DURABLE`, `EPOCH_DURABLE` | A completion of the journal: the log opened with its report, `flushed` raised, a record of the kind named made durable |
| `HEARTBEAT`, `RETRANSMIT`, `PEER_MISSED`, `PEER_BACK`, `VIEW_CHANGE_DUE`, `RECOVERY_DUE` | A tick that fires a timer, or a peer heard again |
| `PREPARE`, `PREPARE_OK`, `COMMIT`, `START_VIEW_CHANGE`, `DO_VIEW_CHANGE`, `START_VIEW`, `RECOVERY`, `RECOVERY_RESPONSE`, `REQUEST`, `GET_STATE`, `FETCHED`, `START_EPOCH`, `EPOCH_STARTED` | A message of the replica's epoch, of its view, or of a later view of the view-change protocol. `REQUEST` is `RequestPrepare` and `RequestHeaders`; `FETCHED` is an answer that chains (V9) |
| `OLD_EPOCH`, `LATER_EPOCH` | A message of an earlier epoch; one of a later epoch, or `NewEpoch` |
| `OLD_VIEW` | A message of an earlier view, or a duplicate of the view-change protocol of the current one |
| `LATER_VIEW` | A `Prepare` or `Commit` of a later view |
| `VIEW_CHANGE_SEEN` | A `StartViewChange` or `DoViewChange` of a later view |
| `SAYS_FAST`, `SAYS_GUARDED` | A `Prepare` or `Commit` whose mode differs from the last one the primary named, dispatched before the message itself |
| `EPOCH_ENDS` | A raised commit number passing the epoch's `Reconfigure` entry, dispatched after the message that raised it |

### The declaration

```rust
statechart! {
    machine Replica, context Core, event Input<'_>, signal Sig;
    initial -> starting;

    state starting {
        OPENED {
            [new_group_primary] -> primary / begin_group;
            [new_group_backup]  -> backup / begin_group;
            [replacement]       -> recovering / begin_replacement;
            [learner_on_disk]   -> learner / rejoin_as_learner;
            [retired_on_disk]   -> retired;
            [promised_nothing]  -> member / rejoin_from_disk;     // guarded or clean, no corrupt hole
            [else]              -> recovering / begin_recovery;   // fast, or a corrupt hole
        }
    }
    state member {
        initial -> normal;
        OLD_EPOCH / answer_new_epoch;
        OLD_VIEW;
        LATER_EPOCH, EPOCH_ENDS {
            [in_next_configuration] -> transitioning / learn_epoch;
            [else]                  -> leaving / learn_epoch;
        }
        REQUEST / answer_from_log;
        GET_STATE / answer_checkpoint;
        CHECKPOINTED / trim;
    }
    state normal : member {
        initial -> backup;
        VIEW_CHANGE_SEEN -> view_change / advance_view;
        LATER_VIEW -> backup / take_later_view;              // drop after commit, fetch (5.2)
        START_VIEW {
            [later_view] -> backup / adopt_start_view;
            [else]       / answer_in_view;                   // a resent StartView: answer again
        }
        START_VIEW_CHANGE, DO_VIEW_CHANGE;
        RECOVERY / answer_recovery;
        START_EPOCH / answer_epoch_started;
        RETRANSMIT / resend_start_epoch;
    }
    state primary : normal {
        initial -> primary_guarded;
        SUBMIT {
            [reconfiguring] / refuse_reconfiguring;
            [pipeline_full] / refuse_full;
            [else]          / prepare;
        }
        RECONFIGURE {
            [next_valid] / prepare_reconfigure;
            [else]       / refuse_configuration;
        }
        PREPARE_OK, FLUSHED / tally {
            [acknowledges] / commit_and_acknowledge;
            [commits]      / commit_hold_acknowledgement;   // above W
            [else];
        }
        EPOCH_ENDS {
            [in_next_configuration] -> transitioning / announce_epoch;
            [else]                  -> leaving / announce_epoch;
        }
        HEARTBEAT / send_commit;
        RETRANSMIT / resend_prepares;
    }
    state primary_guarded : primary {
        PEER_MISSED;
        PEER_BACK {
            [more_than_f_plus_one] / write_fast_marker;
            [else];
        }
        FAST_DURABLE {
            [more_than_f_plus_one] -> primary_fast;
            [else]                 / write_guarded_marker;
        }
    }
    state primary_fast : primary {
        PEER_MISSED {
            [more_than_f_plus_one];
            [else] -> primary_guarded / flush_and_announce;   // Commit naming guarded, at once
        }
        PEER_BACK;
    }
    state backup : normal {
        initial -> backup_guarded;
        PREPARE {
            [next_in_chain] / hold_write_answer;
            [gap]           / request_missing;
            [duplicate]     / answer_again;
            [else]          / refuse_no_room;
        }
        COMMIT / apply_committed_answer;
        FLUSHED / report_flushed;
        VIEW_DURABLE / answer_in_view;
        FETCHED / take_fetched;
        VIEW_CHANGE_DUE -> view_change / advance_view;
        PEER_BACK;
    }
    state backup_guarded : backup {
        PEER_MISSED;
        SAYS_GUARDED;
        SAYS_FAST / write_fast_marker;
        FAST_DURABLE {
            [primary_says_fast] -> backup_fast;
            [else]              / write_guarded_marker;
        }
    }
    state backup_fast : backup {
        PEER_MISSED, SAYS_GUARDED -> backup_guarded / flush_first;
    }
    state view_change : member {
        VIEW_DURABLE {
            [log_view_written] -> primary / send_start_view;
            [else]             / send_start_view_change;
        }
        START_VIEW_CHANGE / count_start_view_change {
            [f_others_log_whole] / send_do_view_change;
            [f_others]           / withhold_vote;            // a corrupt entry among its last headers
            [else];
        }
        DO_VIEW_CHANGE / count_do_view_change {
            [quorum_log_held] / write_log_view;
            [quorum]          / fetch_chosen_log;
            [else];
        }
        FETCHED / take_fetched {
            [chosen_log_held] / write_log_view;
            [else]            / fetch_next;
        }
        START_VIEW -> backup / adopt_start_view;
        VIEW_CHANGE_SEEN, VIEW_CHANGE_DUE -> view_change / advance_view;
        RETRANSMIT / resend_view_change;
        PREPARE, COMMIT, RECOVERY;                            // until StartView (4.2)
    }
    state recovering : member {
        initial -> recovery_waiting;
        LATER_EPOCH {
            [in_next_configuration] / recover_in_next_epoch;
            [else]                  -> retired / retire;
        }
        START_VIEW {
            [declared] -> backup / adopt_declared_view;
            [else];
        }
        RECOVERY_RESPONSE / count_response {
            [f_plus_one_with_primary] -> backup / adopt_primary_state;
            [else];
        }
        OLD_EPOCH, REQUEST, GET_STATE, LATER_VIEW, VIEW_CHANGE_SEEN,
            PREPARE, COMMIT, START_VIEW_CHANGE, DO_VIEW_CHANGE, RECOVERY;
    }
    state recovery_waiting : recovering {
        NONCE_DURABLE / send_recovery;
        RETRANSMIT / resend_recovery;
        RECOVERY_DUE {
            [retries_left] / retry_recovery;
            [else]         -> stopped / report_stopped;
        }
    }
    state stopped : recovering {
        DECLARE_LOSS -> view_change / declare_loss;
        RETRANSMIT / resend_recovery;
    }
    state learner : member {
        PREPARE / follow;
        COMMIT / apply_committed;
        FETCHED / take_fetched;
        START_EPOCH, LATER_EPOCH {
            [named_in_it] -> transitioning / learn_epoch;
            [else]        / follow_epoch;
        }
        RETIRE -> retired / retire;
    }
    state transitioning : member {
        FETCHED / take_fetched {
            [through_epoch_end] / flush_and_record_epoch;
            [else]              / fetch_next;
        }
        EPOCH_DURABLE {
            [primary_of_view_zero] -> primary / start_epoch;
            [else]                 -> backup / start_epoch;
        }
        START_EPOCH;
        RETRANSMIT / resend_fetches;
    }
    state leaving : member {
        EPOCH_STARTED / count_started {
            [f_prime_plus_one_started] -> retired / retire;
            [else];
        }
        FETCHED / take_fetched;
        RETRANSMIT / resend_start_epoch;
    }
    state retired {}
}
```

How it reads:

- **Seventeen states**, the leaves being the statuses: `primary_guarded`, `primary_fast`, `backup_guarded`, `backup_fast`
  (normal, with the mode nested under the role, since the notation has no orthogonal regions), `view_change`,
  `recovery_waiting`, `stopped`, `learner`, `transitioning`, `leaving`, `retired`, and `starting`. `member` holds what
  every replica that knows its epoch does: drop a stale message in one place, answer fetches, learn a later epoch.
- **Every view starts guarded** (`primary`'s and `backup`'s initial transitions), and the only rows into fast mode are
  branches of `FAST_DURABLE` (V6). A group of one never has more than `f + 1` reachable, so it never leaves guarded.
- **Hierarchy does the protocol's exceptions.** `recovering` names every fetch and every vote with no action, so the
  answers `member` and `normal` give are never given while recovering (T3). `primary` overrides `EPOCH_ENDS` to announce
  the epoch. `stopped` lies below `recovering`, so a stopped replica still recovers when `f + 1` normal replicas answer,
  and a declared `StartView` ends either (V11).
- **A declared loss reuses the view change**: `declare_loss` writes the view and log view together, and
  `view_change`'s `VIEW_DURABLE` takes the branch into `primary`, which sends the declared `StartView`.
- **Writes before messages show as rows**: a view change sends `StartViewChange` on `VIEW_DURABLE`, a recovery sends
  `Recovery` on `NONCE_DURABLE`, a new epoch starts on `EPOCH_DURABLE`, fast mode starts on `FAST_DURABLE`. That a
  `DoViewChange`, `StartView` or `PrepareOk` waits for its record is kept by the `Durable<View>` token in the actions,
  since those actions also run on other rows.
- **Actions are names**; their code is methods of `Core`, ordinary Rust the compiler, clippy and the mutants see. A
  guard takes `&self`, so deciding never changes state.

### The protocol's rules on the chart, proved of its rows

`statechart!` checks the notation's rules when the generated declaration compiles. The protocol's own rules are
theorems of the Lean chart's rows, proved by `decide` in `crates/longshore_vsr/lean/`, as the spike proved its
`commits_are_guarded`; the step theorems of T1 to T11 rest on them rather than on the rows one by one, so a row added
that keeps the rules needs no new proof. Each rule has a counter-chart, the replica's chart with one row changed, for
which its negation is proved, so a rule that holds of everything is found.

| Rule | What it says | What it keeps |
|---|---|---|
| R1 | Actions that send a vote or a `PrepareOk` (`hold_write_answer`, `answer_again`, `answer_in_view`, `apply_committed_answer`, `report_flushed`, `send_do_view_change`, `answer_recovery`) appear only in rows owned by `normal`, `backup` and its substates, or `view_change` | T3; a learner's answer counted in no quorum (T10) |
| R2 | Every row whose target is `primary_fast` or `backup_fast` is a branch of a `FAST_DURABLE` choice | Driver's contract 2 |
| R3 | `recovering` names `REQUEST`, `GET_STATE`, `PREPARE`, `COMMIT`, `START_VIEW_CHANGE`, `DO_VIEW_CHANGE` and `RECOVERY` with no action, and no state below it names any of them | A recovering replica answers and votes nothing (V8) |
| R4 | `prepare`, `prepare_reconfigure` and the `commit_*` actions appear only in rows owned by `primary` and its substates; the rows into `primary` come only from `starting`, `view_change` and `transitioning` | T5, T9 |
| R5 | `member` handles `OLD_EPOCH` and `OLD_VIEW`, and no state below it names `OLD_VIEW` | Stale messages dropped in one place (V12) |
| R6 | `retired` has no rows, and the rows into it come only from `starting`, `recovering`, `learner` and `leaving` | A retired replica does nothing (T10) |
| R7 | Every row into `primary`, `backup` or `member` from `view_change`, `recovering` (or below), `transitioning` or `starting` has an action that adopts a state: `adopt_*`, `send_start_view`, `start_epoch`, `begin_*`, `rejoin_*` | No replica becomes normal without taking a log |

An action's name stands for what it does, so the rules are only as good as the names. The types keep the rest: a vote
needs `&Voting`, a message of a view needs `Durable<View>`. The rules catch a row in the wrong state; the types catch
an action that does more than its name.

### The drawing, and a change to the chart

`cargo test` holds the declaration to `crates/longshore_vsr/model/replica.txt` (`check_drawing`), and
`LONGSHORE_REDRAW=1` writes it again. A pull request that changes the chart changes the drawing in the same commit,
and the review reads the drawing's diff beside the declaration's (`docs/statechart.md`, *Reviewing a change*). The
QModel export opens in the reference implementation for a focused view.

## The order of work

Tests are written first, red, from the contract; code is written until they pass; then the next. Every scenario of the
`replication` specification becomes a test of the same name before the code it holds exists. Every gap closed by the
second review (*Gaps found and closed*) gets a test that fails on the gap. The steps follow `tasks.md`'s groups.

### Step 0: the chart is the contract (tasks 0.1 to 0.5)

1. The replica's chart written in Lean; R1 to R7 proved of its rows, each with its counter-chart.
2. The declaration generated from it, with every guard returning `false` and every action empty, in the new crate. It
   must compile: the notation's rules hold.
3. `model/replica.txt` written and reviewed with the contract. From here the drawing is the reviewed form.

The event borrows the message it carries (`Input<'_>`). The macro takes the event as a type (`event $Ev:ty`) and uses it
only as `ev: &$Ev` and in `<$Ev as Event>::signal(ev)`, so a lifetime passes through. Checked on Dec 9, 2026: a machine
declared with `event Input<'_>` compiled, and dispatched an event borrowing a buffer that was not `'static` to the branch
its guard read from that buffer. No change to `longshore_statechart` is needed for it.

### Group 1: the crate (tasks 1.1 to 1.5)

| Red first | Then |
|---|---|
| Plan refusals: a configuration of even size, a duplicate endpoint, a peer-missed timeout not below the view-change timeout, a heartbeat not below the peer-missed timeout, an outbox smaller than the largest step's journal requests and events | `VsrSizes`, `VsrConfig::plan` |
| Hegel: every message encodes and checks again to itself; any flipped bit is refused; a header's fields are read where the format declares them, for the default format and a 256-byte format of the application's | `vsr::Format`, `Checked` |
| Fuzz targets for every message's parser, run once in CI before the parser is written | The parsers |
| The bus conformance suite (`longshore_vsr::check`) against a bus that loses, duplicates, reorders and delays: a message whole or not at all, a held message intact until released, a refused send reported, reachability reported, nothing allocated | `LocalBus` |

### Group 2: the protocol core (tasks 2.0 to 2.8)

Each task's tests are unit tests of `step` on a scripted group (`LocalBus`, one thread, the inputs given by hand),
named for the spec's scenarios, then properties.

| Task | Red first |
|---|---|
| 2.0 `step` | T11: two replicas given one run's inputs agree byte for byte; nothing allocated in a step; jitter from the seed only; `Phase` agrees with the leaf after every dispatch |
| 2.1 Normal operation | "Committed and applied in order"; "Submitted to a backup"; "Answers duplicated and reordered", and as a Hegel property over any order and repetition; "Acknowledged from disks"; "A slow disk"; "An idle group at W = 0" (F1) |
| 2.2 Modes | "One replica lost"; "Guarded mode announced" (F18); "A backup that believes it is fast" (F2); "Back to fast"; a group of one never fast (F13); a `FAST_DURABLE` arriving after the group went guarded again leaves it guarded |
| 2.3 Retransmission | "A lossy bus"; a message of an older view changes nothing; "StartView lost" (F7) |
| 2.4 View change | "The primary fails"; "The pause bounded" (F19); "Many groups on three nodes" and "One node lost" (F17); "A voter restarts from its disk", the paper's 8.2 scenario (F5); the new primary fetching from the log it chose while the others are in `view_change` (F8); a corrupt entry withholding the vote |
| 2.5 Recovery | "A fast replica restarts"; "A replacement"; "A replacement's nonce" (F6); "A corrupt entry found on restart"; a replica rejoining from its disk reports nothing prepared it cannot chain (F12) |
| 2.6 Catching up | "Behind the trimmed log"; "A fetched entry that does not chain" (F8); `retain` lets a short absence catch up from the log (F16) |
| 2.7 A declared loss | "All three lose their memory"; "The loss declared" (F11) |
| 2.7b Membership | "A replica replaced"; "A group grown and shrunk"; "The primary fails during a reconfiguration"; "A message of an old epoch"; "A learner"; "A configuration of even size" (F4); "A group grown with no replica leaving" (F10); no `EpochStarted` before its flush (F9) |

### Group 3: the driver (tasks 3.1 to 3.3)

The driver's exploration is written before the driver: items 1 to 4, 6 and 7 of the driver's contract as properties
of every completion order on `SimIo`, with power losses among them, each with its deliberate bug. Then the driver.
Then `NetBus`, against the conformance suite of group 1, on `SimIo`, `PosixIo` and `UringIo`.

### Group 4: checks (tasks 4.1 to 4.5)

The actor models of `vsr-checking.md`, the stress simulator, the deterministic properties of speed (*Speed*), the
deliberate bugs, `cargo-mutants`, the allocation guard and `vsr_uring`. By here most of them pass on their first run:
group 4 adds breadth, not the first test of anything.

### Group 5: measurement (tasks 5.1 to 5.3)

The budgets B1 to B3 were accepted in this plan's review, before any number is measured, as the note asks of G1 and
G2; the first measurement may set them again relative to itself (*Budgets, measured*).

### What a step is done with

A task is done when its tests pass, the crate's chart rules and drawing hold, nothing allocates past build, and the
coverage run still takes every row it took before. A group is done when its review's findings are fixed and
`cargo-mutants` over what the group changed leaves no survivor that is not listed with a reason; the full mutation run
is at the end of a group, not of a task.

## Correctness

### The levels and where their tests live

| Level | What | Where | When it runs |
|---|---|---|---|
| Compile | The notation's rules (the macro), the types | The generated `src/replica/chart.rs` | Every build |
| Proofs | R1 to R7 of the chart's rows, T1 to T11 of the model; the generated declaration held to the emitter | `crates/longshore_vsr/lean/` | `scripts/test-lean.sh`, every pull request |
| Refinement | Every step of the models and the stress simulator replayed against the Lean model, exhaustive by count, every row taken | `tests/model/`, `tests/sim/`, the Lean replay | With the models and the stress runs |
| Units | `step` on scripted groups, one test a scenario | `tests/units/` (`vsr_units`) | Every pull request |
| Properties | Hegel: codecs, `Rows`, positions, the plan, `step` against a reference log | `tests/props/` (`vsr_props`) | Every pull request |
| Models | stateright over the real replicas, the models of `vsr-checking.md` | `tests/model/` (`vsr_model`), parts of `scripts/test-explore.sh` | Every pull request, in parts, on macOS and in the Linux container |
| Coverage | The models' union over the chart | `tests/cover/` (`vsr_cover`, a process of its own) | Every pull request |
| Stress | Groups of real replicas from a seed (`vsr-checking.md`, *The stress simulator*) | `tests/sim/` (`vsr_sim`) | A few hundred seeds on every pull request; thousands each night |
| Driver | longshore's explorer on `SimIo` | `tests/explore/` | `scripts/test-explore.sh` |
| Bus | `longshore_vsr::check` | `src/check.rs`, `tests/contract/` | Every pull request on `SimIo` and `PosixIo`; `vsr_uring` on Linux |
| Allocation | The guard through every scenario | `tests/alloc/` (`vsr_alloc`) | Every pull request |
| Fuzzing | Every message's parser; the edge's classification | `fuzz/fuzz_targets/vsr_*` | A minute on a pull request, ten each night |
| Mutation | `cargo-mutants` over the crate | `scripts/test-mutants.sh` | Changed lines on a pull request; the full run at the end of a group |

### Traceability

Each part of the contract, and the levels that hold it. A blank means that level does not reach it, not that it is
left unchecked.

| Contract | Compile | Units, properties | Models | Stress | Driver, bus, kernel |
|---|---|---|---|---|---|
| V1 Layer and plan | Types | Plan refusals | | | `vsr_uring`; allocation guard |
| V2 Failure model | | | Crashes, amnesia, disk loss in every model | All faults | Power loss in the exploration |
| V3 Format | `Checked` | Codec properties; "A damaged message" | | Flipped bits | Fuzzing |
| V4 Positions, exposure | `Positions`, `Rows` | Order and repetition properties; "A slow disk" | `normal`, `amnesia` | T1 every step | Contract 3 |
| V5 Normal operation | R4 | Scenarios of 2.1 | `normal` | Yes | |
| V6 Modes, marker | R2; no mode field | Scenarios of 2.2 | `guarded` | Yes | Contracts 1, 2, 4 |
| V7 View change | `Durable<View>` | Scenarios of 2.4 | `view_change` | Yes | Contract 6 |
| V8 Recovery | R3; `Nonce` | Scenarios of 2.5 | `recovery`, `amnesia`, `five` | Yes | Contract 6 |
| V9 Catching up | `Divergence` | Scenarios of 2.6 | `view_change`, `recovery` | Yes | |
| V10 Trimming | | `retain` | | Yes | |
| V11 Declared loss | | Scenarios of 2.7 | `amnesia` | | |
| V12 Bus, retransmission | R5 | "A lossy bus", "StartView lost" | Duplicating networks | Loss, duplication, reordering | Conformance suite |
| V13 Timers | Plan | Plan refusals | Timers fire in any order | Yes | |
| V14 Messages | Typed views | Codec properties | | | Fuzzing |
| V15 Events, refusals | Typed | Every refusal by a unit test | | | |
| V16 Step | Outbox sizing | T11 by replay | Actors are the real `step` | Each replica run twice | Allocation guard |
| V17 Membership | `Configuration`; R4, R6 | Scenarios of 2.7b | `replace`, `grow_shrink`, `reconfigure_view_change`, `learner` | Joins, leaves | Contract 7 |
| T1 to T11 | Lean proofs | | `Always` properties until and after their proofs; every step replayed against the model | Every step, and replayed | |
| L1 to L6 | | | `Eventually` properties | After faults stop | |
| Driver's contract 1 to 7 | `Durable<View>` | | | | The exploration; the suite for 5 |

### Coverage of the chart

The coverage run counts what the models and the stress simulator took, not the unit tests: units are cases chosen by
hand, and counting them would hide what the models miss.

- **Every row**, the `[else]` of every choice included, is taken by the union of the models; each model names the rows
  it exists to reach and fails if it misses one (`Coverage::model`).
- **Inherited rows from each leaf**: a row of `member` or `normal` taken from every leaf below it, through the pairs the
  coverage table records; a leaf from which an inherited row was never taken is reported.
- **Ignored signals**: a signal a leaf received and no state handled is listed in `tests/cover/ignored.rs` with the
  reason it is harmless (a `RECOVERY_DUE` after leaving `recovery_waiting`, anything sent to `retired`), and any pair not
  listed fails the run. A message the protocol drops in silence is thus either declared in the chart or argued for.
- **Pairs and group configurations** are reported, with floors that only rise (`vsr-checking.md`).

### The cost of checking at scale

The models, the stress simulator and the explorations are where the state space grows combinatorially, so what a
state costs to make, hash and store, and how many states there are, decide whether a check runs in minutes or not at
all. The choices below are the fastest found, measured where they could be.

**Coverage counting off the shared table.** `longshore_statechart` counts into one static table of atomic counters for
a machine type, and every checker thread that dispatches a replica increments the same cache lines. Measured on
Dec 9, 2026 on the Mac (Apple M3 Max, release build), a three-signal machine of this chart's shape:

| Counting | 1 thread | 4 threads | 8 threads | 12 threads |
|---|---|---|---|---|
| Off | 0.86 ns an event | 0.93 | 0.93 | 0.96 |
| On, one shared table, as today | 1.62 | 59.2 | 317 | 392 |

With counting on, eight threads dispatch some 340 times slower than with it off. The replica dispatches on every step, so
counting as it is now would dominate every multi-threaded model. Counters kept a shard a thread instead, each shard
aligned to its own cache lines and the shards summed when the table is read, cost 1.21 ns a hit at eight threads,
against 215 ns for one shared table, in the same run. So, as a change to `longshore_statechart` of its own, before
`add-vsr`'s group 4:

1. **Counters sharded per thread**: a fixed number of shards, a thread taking one at its first count and sharing it only
   past that number, the shards summed by `read` and cleared by `reset`. No allocation; the counts stay exact.
2. **No counting in explored builds** (`--cfg longshore_explore`), which `openspec/project.md` already says of coverage
   tables and `longshore_statechart` does not yet do: `longshore_wal`'s explorations count today. Coverage is read from
   coverage runs, which are ordinary builds; explorations and the large stress runs check correctness and count
   nothing.

**Only live data in a state.** A replica's status data is a `Phase` enum, so a state holds and hashes only what its
status uses. A flat struct with every status's fields would hash more bytes, and worse, data left from an earlier
status would split states that behave alike, multiplying the states for nothing. The enum is the largest single saving
here, because it cuts the number of states, not the cost of one.

**The agreement checked once a state, not once a dispatch.** The leaf is one byte, and its agreement with `Phase` is a
lookup and a comparison. In debug builds (units, properties, stress) it is a `debug_assert` after each dispatch. In the
models and explorations, which run in release, it is part of the one well-formedness property each model already
checks once a state, beside the order of positions, so a violation comes with its path and the step costs nothing more.

**The hash leaves out what cannot change behaviour.** A replica's digest takes its leaf, not the machine's history
memory, which the chart declares none of and which is a constant there; nor diagnostic counters, nor the bodies of
entries (one byte each in a model), nor buffer addresses (`vsr-checking.md`, *Remove incidental state*).

**What each model costs is reported**: states, states a second, bytes hashed a state, and the time on CI, so a model
whose cost grows without new coverage is the first to be cut (`vsr-checking.md`, *Measure the cost of coverage*).

### How long the checks may take

CI's machines are slower than the development hosts, so a faster check is preferred wherever two check the same thing:
it finishes sooner on every pull request. The times below are budgets on CI, measured there, not on the Mac.

| Tier | What | Budget on CI |
|---|---|---|
| Every pull request | Build with the chart's rules, the fixtures, units, properties, the drawing, the allocation guard, the bus suite on `SimIo` and `PosixIo` | 2 minutes |
| Every pull request | The coverage run (models at the bounds that reach their named rows) | 3 minutes |
| Every pull request | The stress simulator, a few hundred seeds | 3 minutes |
| Every pull request | The models and the driver's exploration, as parts of `scripts/test-explore.sh` beside the other crates' | 10 minutes a part, side by side |
| Every pull request | The deliberate bugs, sharded with the other crates' | Within the existing shares |
| Each night, and `main` | The stress simulator at thousands of seeds; fuzzing ten minutes a target | No budget a pull request waits on |
| End of a task group | The full `cargo-mutants` run over the crate | Sharded over machines |

A check that grows past its budget is made faster first: its bounds cut to the smallest that still reach its named
rows, its state reduced, its work split into parts. Only what cannot be made faster moves to the nightly tier, and a
check that pull requests rely on never moves there in silence.

### Deliberate bugs

Each built with `--cfg longshore_mutant` and found by the level named; the table in `vsr-checking.md` lists them with
the second review's additions. A bug in the chart itself (a vote from `recovering`, a fast leaf entered other than on
its marker) is a counter-chart for which a rule's negation is proved, rather than a mutant: a chart that breaks a rule
proves no theorem, so no declaration is generated from it in a passing build.

## Speed

### Fast by design

The protocol is fast because of what it does not do, and each of these is a property a test can hold.

| Design | What it saves | Held by |
|---|---|---|
| Acknowledgement from memory under `W` | A sync on the normal path, when `W > 0` | P7 |
| The commit number in every `Prepare` | A `Commit` message under load | P1 |
| A cumulative `PrepareOk`, one a turn | An answer per entry | P1 |
| One sync for every group of a core | A device flush per group per barrier | P3 |
| Entries never copied: the bus lends, the log writes from where they lie | A copy of every body | P4 |
| Nothing allocated past build | The allocator | P5 |
| Header-only view changes, at most `pipeline` headers | Messages that grow with the log | P6 |
| Checked once at the edge, classified once | Repeated validation in handlers | P6, P9 |
| Static dispatch from the chart, a `match` the optimizer inlines | Indirect calls, tables of handlers | B3 |
| Fixed tables of at most five rows | Hashing, sets, sorting | B1, B2 |

### Properties of cost held as tests

On the simulator, with fixed delays, these are exact and deterministic: no noise, no machine, held on every pull
request. They are numbers of longshore's own behaviour only, never of a dependency's.

| | Property |
|---|---|
| P1 | Messages: in a group of `2f + 1` with no fault and submissions that keep the pipeline full, each entry costs exactly `2f` `Prepare`s and at most `2f` `PrepareOk`s; no `Commit` while prepares flow; no message sent twice |
| P2 | Bytes: beyond the entry itself, carried once to each backup, an entry costs at most `2f` `PrepareOk` headers, as the bus's counters show |
| P3 | Syncs: a core with 1 group and one with 100, given the same rate of entries, sync the same number of times: one barrier's sync covers every group |
| P4 | Copies: a backup writes an entry to its journal from the buffer its bus lent it, and a primary sends it from the buffer its application built it in, by address |
| P5 | Allocation: none after build, through every scenario of the specification, view changes, recoveries, state transfers and reconfigurations among them |
| P6 | Work: on the normal path a step examines a bounded number of headers, independent of the log's length; a view change at most `pipeline` headers from each of `f + 1` replicas, besides what it fetches (diagnostic counters, outside explored builds) |
| P7 | Round trips: with a one-way delay `d` and a sync `s` everywhere, an entry submitted to an idle group is acknowledged at `2d` with `W` at least its size in fast mode, and at `2d + s` at `W = 0` or in guarded mode, to the tick, and never later: no heartbeat, no second round |
| P8 | A view change: from the primary's crash to the new primary's first commit takes at most the view-change timeout with its largest jitter and one tick, three record writes in sequence (the view before `StartViewChange`, the new primary's log view before `StartView`, a backup's before its `PrepareOk`), and four one-way delays when the new primary holds the chosen log, two more when it fetches; and only the groups the crashed replica led pause, the others committing on without a gap (V7, *The pause*) |
| P9 | Dispatches: a backup takes at most two events an entry and one a barrier; a primary at most `1 + 2f` an entry and one a barrier |
| P10 | Mode: when a backup fails, the other backups are told guarded one one-way delay after the primary goes guarded, whatever the heartbeat, and each starts its flush on that message |
| P11 | Spread: with `G` groups over `n` replicas listed in one order, each replica is primary of `G / n` groups in view 0, give or take one |

P7 would have caught F1: before it, an entry at `W = 0` with nothing after it waited for a later prepare that never
came.

### Budgets, measured

Accepted in this plan's review as the starting budgets. They come from the hardware UltraGraphDB targets: a drive of
some 29 GB/s fed by five to seven receiving cores, so 4 to 6 GB/s a core, or 1 to 1.5 million entries of 4 KiB a second,
some 700 ns an entry for everything a core does with it. The protocol takes a sixth of that at most.

If the first measurements diverge from them, the budgets are set again relative to what was measured, and recorded with
it in `bench/results/`: from then on a change may not make a step slower than the recorded baseline on the same machine,
beyond the bench's own spread, without a reason stated in its pull request. The ratios hold where the absolute numbers
may not: the protocol's share of an entry's time on a core (B1, B2), and the dispatch's share of a step (B3).

| | Budget | Measured by |
|---|---|---|
| B1 | A backup's protocol work for one entry (the `PREPARE` step with its header's checksum, the chain, the journal request and the `PrepareOk`, and a share of `FLUSHED`): at most 100 ns, the body's checksum excluded | `benches/vsr_step.rs` (criterion, `longshore-bench`), on a DGX Spark's performance core and on the Mac |
| B2 | A primary's for one entry (`SUBMIT`, `2f` `PREPARE_OK`s, a share of `FLUSHED`), `f = 1`: at most 200 ns | The same bench |
| B3 | The chart's dispatch: at most a fifth of a step. Measured today at 7.4 ns an event declared against 4.1 ns flattened (`bench/results/statechart-dispatch.md`); at two events an entry on a backup, some 15 ns of B1 | The same bench, against the step with its dispatch replaced by a direct call |

The body's checksum is the format's and bound by memory bandwidth; `longshore_crc`'s benches measure it. A bench
asserts `!COVER_ON`, so it never measures the coverage counters.

### X4, the protocol's cost on one host

As the note's X4 and task 5.1 have it: three replicas on one host over Unix-domain sockets with injected delay,
`W = 0` against `W` of one entry and of the pipeline, 1, 16 and 100 groups a core. Reported: CPU an entry on each
replica, bytes an entry, entries a second, the acknowledgement's latency at the median and p99. Loopback measures
cost, never real latency: X5, on real nodes, is `verify-vsr`'s. A run stops at its first failure or at one and a half
times an item's expected time, and is examined before it is run again. Results go to `bench/results/vsr-x4-*.md` with
their raw lines, and P1 to P3 are checked against the bus's and the journal's counters of the same run.

### What is not claimed

No latency on a real network and no comparison with another system: those are X5's and `verify-vsr`'s. No number in
CI: the budgets are measured and recorded, the properties P1 to P9 are what CI holds.

## The primary is a role, not a single point of failure

One replica of a group is primary in a view and orders its entries, as in every protocol of VR's family. No guarantee
depends on which replica that is, or on its staying up:

| If the primary fails | Because |
|---|---|
| No acknowledged entry is lost | An entry commits on `f + 1` replicas, and a view change takes its log from `f + 1`: the two sets meet (T1, T4) |
| No two primaries commit | A backup that has started a view change answers no prepare of the old view (V7; 8.1) |
| The group serves again, within a bound | The next replica in turn takes the role by a view change, within V7's *The pause* (P8, L2) |
| The other groups do not pause | Primaries are spread by view and group (V7, *Who is primary*; P11): a node leads only its share |
| The remaining backups flush at once | A backup that misses its primary goes guarded on its own; when a backup fails, the primary tells the others at once (V6; P10) |

Deciding the mode (F2) gives the primary no power over safety: a guarded commit counts only what replicas reported
flushed, and a view starts guarded. What stays inherent is that a slow but living primary slows its group without a view
change, since its heartbeats still arrive; a slow disk on it does not, since in fast mode two flushed backups suffice.
The stress simulator injects such slowness, and a view change on a lack of progress waits for a measured need. The fast
path after CURP (gate G2) later takes the primary out of the latency of entries that commute.

## Gaps found and closed

The design and the specification read again beside the paper, section by section, and against themselves. Each gap is
closed in `add-vsr`'s `design.md` (its *Second review* table), in the `replication` and `model-checking` deltas, and,
where they stated it, in `VSR Distribution Protocol.md` and `vsr-checking.md`.

| # | Gap | What it allowed | Closed by |
|---|---|---|---|
| F1 | Nothing carried a backup's rising `flushed`, and `Commit` had no answer | At `W = 0`, an entry with no later submission was never acknowledged; an idle primary heard from no backup and went guarded | A `PrepareOk` when `flushed` rises and in answer to every `Commit` (V5, V12, V14) |
| F2 | Each replica judged its own mode by the peers it heard from | A backup hears from no other backup, so it could not judge; a primary could count a backup's memory as a disk | The primary decides and names the mode; a guarded primary counts only reported `flushed`, its own included (V6) |
| F3 | Answers "counted as a set" | What a cumulative, duplicate or reordered `PrepareOk` counts was open | One row a voter, raised only; `committed` and `durable` the `(f + 1)`-th highest (V4) |
| F4 | Even configurations allowed, with quorums of `f + 1` | In four replicas, two quorums of two need not meet: two primaries could commit different entries at one op | Configurations of `2f' + 1` or one (V17) |
| F5 | A replica rejoining from its disk had not recorded its view | The paper's 8.2 scenario: a replica votes for view `v + 1`, crashes, rejoins in view `v`, answers the old primary, and its delayed vote starts `v + 1` without what was committed meanwhile | The view durable before a message of it; the log view before `StartView` and the first `PrepareOk` (V7; driver's contract 6) |
| F6 | The nonce a counter in the record | A replacement's counter starts again and can match a response to its predecessor's `Recovery`, mixing two recoveries (8.2) | Incarnation and counter (V8) |
| F7 | `StartView` resent until "the view starts"; no `PrepareOk` after it | A backup whose `StartView` was lost stayed in `view_change` for good; the new primary could not commit the uncommitted suffix | Resent until each backup answers; backups answer it (V7, V12) |
| F8 | Fetches answered only by normal replicas; no way to walk headers back | A new primary could fetch from no one while the others were in `view_change`; finding a divergence fetched bodies one by one | Trust by the chain, not the sender; `RequestHeaders` (V9, V14) |
| F9 | `EpochStarted` before the new group had flushed | The replicas leaving could remove their logs while the old epoch's last entries were in the new group's memory alone | Flush and record before `EpochStarted` (V17; driver's contract 7) |
| F10 | Only leaving replicas resent `StartEpoch`; no answer to a duplicate | A group that grew, with no replica leaving, could leave a joining replica uninformed | Every old replica resends; a duplicate is answered (V17) |
| F11 | Others "recover from" the declared source | Recovery needs `f + 1` normal replicas, and the source is the only one: the group stayed stopped | A declared `StartView` (V11) |
| F12 | `flushed` and a rejoining replica's log trusted beyond what they showed | A truncated entry reported flushed; a suffix a later view replaced reported prepared | `flushed` lowered by truncation; a rejoining replica trusts only what chains (V4, V8) |
| F13 | A group of one could be fast | A fast marker sends it to a recovery that needs a response from another replica, which there is none | Always guarded (V6) |
| F14 | Timers unordered; a full outbox could drop a journal request | A view change before the flush; a lost write | Plan refusals (V13, V16) |
| F15 | No liveness stated | A model could pass while its group stalled | L1 to L6 |
| F16 | Nothing kept beyond the checkpoint | Every short absence cost a state transfer | `retain` (V10) |
| F17 | A view's primary chosen by the view number alone | In view 0 one node could lead every group: all the primary work on its cores, and every group paused at once when it was lost | The primary of view `v` of group `g` at index `(v + g) mod n` (V7, *Who is primary*) |
| F18 | Guarded mode reached the other backups with the next `Prepare` or heartbeat | At idle, up to a heartbeat more before the remaining backup flushed, widening the window a second failure has | `Commit` naming guarded sent at once (V6) |
| F19 | No bound on the pause a primary's failure causes | Nothing held the view change to a time, so a slow one would pass every check | The bound of V7, *The pause*, held by P8 |

Examined and left as they are:

- **A replica cut off raises its view on every timeout**, and on its return forces one view change. The paper's protocol
  does the same and is live (8.1); the stress simulator measures how often it happens, and a fix waits for a measured
  cost.
- **Non-deterministic operations** (4.4) are the application's: an entry is opaque. `docs/vsr.md` will say how an
  application chooses such values before it submits (task 5.2).
- **The client table** (4.1, 4.5) stays the application's (`design.md`, *Questions settled*).
- **Witnesses as in Harp** (6.1), **batching** (6.2) and **reads** (6.3) are left out, the application's, or settled.
- **`CheckEpoch`** (7.3) is an acknowledged entry in the new epoch (V17).

## Decided in review (Dec 9, 2026)

1. **The budgets B1 to B3** stand as starting budgets, and are set again relative to the measurements if those diverge
   (*Budgets, measured*). CI's machines are slower, so faster checks are preferred (*How long the checks may take*).
2. **The primary decides a group's mode** (F2), reversing the first evaluation's "each replica decides its own".
3. **An event that borrows its message** compiles and dispatches as the macro stands (*Step 0*).
4. **The agreement of `Phase` with the leaf** stays a check at run time, made where it costs least; the larger saving is
   in counting coverage, which goes to sharded counters and out of explored builds (*The cost of checking at scale*).
5. **The primary is a role, not a single point of failure**, made explicit with three changes: primaries spread by view
   and group (F17), guarded mode announced at once (F18), and the pause a primary's failure causes bounded (F19)
   (*The primary is a role*).
6. **Proofs in Lean, with the Lean chart as the source.** Google's Anneal was evaluated and rejected. The theorems are
   proved over a Lean model, the replica's declaration is generated from the Lean chart, and every step of the checks
   is replayed against the model (`update-statechart-proofs`). R1 to R7 move from `const` checks in Rust to theorems of
   the chart's rows. What this proves and what it only checks is stated in that change's design.
7. **Every domain bounded below and above, generated from Lean.** The types of *Unrepresentable by construction* that
   hold a value (`GroupSize`, `Op`, `View`, `Epoch`, the `Voter` token, the positions record) are declared in Lean
   with both bounds and generated, and the rotation and the quorum are functions generated with their proofs, so they
   hold for every input (`update-statechart-proofs`, domains and functions). A replay's exhaustive exploration is a
   proof by exhaustion within its bounds, given the trusted base; beyond them it is evidence, sharpened by generated
   states at the domains' edges.

## Open questions

1. **`Eventually` in stateright** holds on paths that end; L1 to L6 need paths that end with no fault left to inject.
   Whether the fork's boundary expresses that, or the models need a phase after which no fault is injected, is settled
   with the first model.
2. **Floors for pair and configuration coverage**, still open from `vsr-checking.md`.

## Sources

- B. Liskov and J. Cowling, *Viewstamped Replication Revisited*, MIT-CSAIL-TR-2012-021, 2012 (`ctx/vr-revisited.pdf`):
  read in full on Dec 9, 2026.
- `openspec/design/VSR Distribution Protocol.md`, `openspec/design/vsr-checking.md`, `openspec/changes/add-vsr/`
  (`design.md`, `proposal.md`, `tasks.md`, `specs/`).
- `docs/statechart.md` and `crates/longshore_statechart/` (the declaration, its rules, coverage, the drawing);
  `crates/longshore_wal/src/life.rs` and its coverage run, the one machine declared with it so far.
- `bench/results/statechart-dispatch.md` (dispatch), `bench/results/wal-compared.md` (syncs on the target drives).
