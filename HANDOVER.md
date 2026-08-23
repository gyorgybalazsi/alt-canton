# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

Durable facts do not belong here. They were here, they went stale, and moving them out is why
this file is short.

## Where things stand — 2026-08-23

**Structured logging is done**, on `feature/structured-logging`, branched from `main` at
`4492b54`. The nine `println!`/`eprintln!` calls on the Layer 3 service path are now `tracing`
events. Each binary builds a JSON subscriber inline in `main`, writing newline-delimited events
to stderr. `RUST_LOG` selects the level and the default is `info` — see "The pilot's decision on the
default level" below, which is the authoritative statement.

**Three spans carry identity.** `sequencer` wraps the synchronizer's actor. `participant` wraps a
participant's apply loop and holds a `node` field. `submit` wraps one request and holds `node` and
`act_as`. The Layer 3 demo runs all three logical nodes as tokio tasks in one process, so a span
is the only thing that tells their events apart.

**Measured on a demo run at `RUST_LOG=info`:** 22 events under the `participant` span and 14 under
`sequencer`. Sequence 2 reads as one `sequenced` event followed by two `applied` events, one per
participant. That is the correlation sub-project 3d needs to debug an aggregated verdict.

**Every event that has a node in scope carries `node` as a field. That is the guarantee; the
span is a convenience.** `ParticipantStore` holds the node it belongs to, so `altcanton-view`'s
events name themselves too. A filter that names targets disables every target it does not name:
under `RUST_LOG=altcanton_view=debug` the apply loop's span is not recorded, and an event relying
on it arrives anonymous into a demo that runs two participants in one process. The gap test pins
both halves — the span really is `null` under that filter, and the event is readable anyway.

**The three identity spans are `error_span!` all the same, and must not be lowered.** No *level*
filter drops one. Three review rounds found anonymous events because they sat lower.

**`neo4rs` is cut to WARN, and must not be cut further.** The first commits used
`neo4rs=error`, to drop its once-per-connection notice about client-side routing. A directive
silences a whole target, and that one also hid two genuine misconfiguration signals: neo4rs warns
when a store URI's embedded credentials are ignored, and when its path is. The cut is `warn` now,
which drops only the eight connection-pool lines it writes at INFO and keeps every warning. **Do
not remove the directive** — the decision section below records why it is there.

**The demo's narration is byte-identical** to a run before the change. Its per-sequence `applied`
lines are gone on purpose: they were INFO-level facts, and `transactions witnessed: 4 of 5` is
what proves the claim. Alice still witnesses 4 of 5 and bob 3 of 5, and `Shared` is still
`4e894b13447621f98a02aad1c8d8c9629cacd3d20800c6ad987670f6d1110c61`.

**Fourteen assertions were each proved able to fail** before being trusted, and each turned the
intended assertion red rather than a neighbouring one: deleting the `sequenced` event,
downgrading the reaped-subscriber warning to INFO, deleting the `rejected` event, dropping its
`node` field, mislabelling the root-authorization gate, reporting `sequence + 1` from the
submission service, renaming `detail` back to `message` on the failure event, reporting a full
channel as `closed`, widening the sequence gap's `missing_from`, keeping a reaped subscriber in
the list, putting the `Debug` form of the parties back, dropping `node` from the sequence-gap
event, lowering the `participant` span to `warn_span!`, and restoring `record_skipped`'s
unguarded write.

Measured at this branch's head, and green in all six groups:

| Group | Now | Before, `4492b54` |
|---|---|---|
| non-Docker workspace, participant excluded | 245 passed, 0 failed, 5 ignored | 244, 0, 5 |
| `altcanton-participant` | 34 passed | 32 |
| `altcanton-store` | 18 passed | 18 |
| `altcanton-view` | 23 passed | 21 |
| `altcanton-ledger` | 6 passed | 6 |
| `just test-contracts` | 8 passed | 8 |
| `just lint` | exit 0, 7 warnings | the same 7, same files |

**The `Before` column is derived, not run.** Every group was measured at this branch's head. The
`Before` figures are those numbers minus a delta counted exactly: `git ls-tree` at `4492b54` and
at this head gives 9 versus 10 test functions in `altcanton-sync`, 32 versus 34 in
`altcanton-participant`, and 21 versus 23 in `altcanton-view`, with `altcanton-store` and
`altcanton-ledger` unmoved. Those four are the tests this branch adds, and every group is green,
so no existing test changed state.

**The participant's `Before` reads 32, not the 31 this file carried previously.** That 31 was
measured at `4e786e1`, before 3c's last review commits added a test, so it was never the
merge-base number. `just sabotage` regenerates its table unchanged, because none of the four new
tests names a `create_args` helper.

**A review pass after the code found five things, and four are fixed.** One was a real defect.
The interpreter-failure warning declared a field named `message`, which is also where `tracing`
puts the event's own text. A JSON reader keeps the last duplicate key, so that event reported the
gRPC status as its message and the label was unreachable — and this branch's own
`with_message` convention would then never find it. The field is `detail` now, and reinstating
the bug turns the test red.

Three of the four faults on the submission path wrote nothing at all, which contradicted the
stated contract. One event at the end of the path now covers all four, and `code` tells them
apart. The reaped-subscriber warning regained the full-versus-closed discriminant the old prose
carried, as a `reason` field. A broken subscription gained the ERROR event its two siblings
already had.

**A second review round found six more, and five are fixed.** The first mattered most: the
round-one `subscription failed` event covers the rarer arm. A reaped subscriber ends the stream
*cleanly* — the sequencer drops its sender, the `ReceiverStream` yields `None`, and
`stream.message()` answers `Ok(None)`, never `Err`. The end-of-stream arm now reports too, and
`sequencer_events.rs` pins the mechanism behind that claim: after a reap the subscriber's channel
closes rather than erroring, bounded at five seconds so a regression fails instead of hanging.

The sequence-gap path was the one fatal path in `apply_sequenced` with no event, and the apply
loop reported it under the generic `store error` label — sending an operator to Neo4j for a
delivery problem. It names itself now, with the missing range as fields.

Three smaller ones. The `neo4rs` directive was dead in the synchronizer, which links no store, so
that binary dropped it — later rounds removed it everywhere, see the top of this file. The claim that a config error reports through the
subscriber was false: `?` out of `main` goes through Rust's `Termination`, which writes one
non-JSON line straight to stderr. Both comments now say that.

**A third review round found five, and four are fixed. It found no correctness bug.** The one
that mattered was a violation of this branch's own invariant: the sequence-gap ERROR carried no
node. `apply_sequenced` takes none to give, and the `participant` span that would have supplied
it was INFO, so the default filter dropped it.

**That round raised two of the three identity spans to WARN**, which the fourth round then
found insufficient. See the top of this file for where they ended up. The measurement from this
round still stands: against the previous commit on the same demo run, the `rejected` event had
no `span` key at the default level and gained
`{"node":"alice-node","name":"participant"}`.

Three smaller ones. `CLAUDE.md` claimed the three subscriber blocks must stay identical, which
the code deliberately broke at the time — the synchronizer omitted the `neo4rs` directive.
Later rounds removed the directive everywhere, so the three copies are identical again. `submission_events.rs` anchors its fixture
path to `CARGO_MANIFEST_DIR`, because a bare relative path resolves only under cargo's working
directory and breaks under a debugger. And the sequencer's reap comment justified a field by
contrasting it with a span copy that does not exist, since the `sequencer` span carries no
fields.

**A sixth review round found no correctness defect and five things, four fixed.** The plan
document was the one that mattered: it still carried `info_span!` in its event table under the
words "the contract this plan implements", so sub-project 3d could have copied it and reinstated
the anonymous-event bug that two rounds paid to fix. It now opens with the eight ways execution
diverged, and the table says it is superseded.

**A test this branch added held a span guard across an await** — the exact footgun the branch
documents elsewhere. Under a current-thread runtime the guard stays entered while other tasks
run on the same thread, so their events would have been attributed to alice. It uses
`.instrument` now.

**That round split the reap by level**, putting `closed` at INFO. The ninth round reversed it —
see the top of this file — because a subscriber killed by SIGKILL presents as `Closed` too. Both
are WARN now, and `reason` carries the discriminant. The test drives both causes either way.

**The three capture tests scope their subscriber to `altcanton_*` targets.** They match on
`fields.message` alone, so an unscoped capture was correct only while no dependency emitted an
event by the same name — with bollard, hyper, h2, tonic, neo4rs and a wasmtime compile all
running under it.

**A seventh review round found the last real hole, by measuring a claim rather than reading
it.** Three rounds had rested identity on a span, and the claim justifying that — "no filter
short of `off` excludes ERROR" — is false. `EnvFilter` disables every target a directive set does
not name, whatever the level. Under `RUST_LOG=altcanton_view=debug`, which is how an operator
watches the reject gates, the apply loop's span is not recorded at all.

**So `ParticipantStore` now holds the node it belongs to, and every pipeline event names itself.**
That closes the class rather than the instance, and it removes a special case this file, CLAUDE.md
and the plan each had to explain: `apply_sequenced` no longer has "no node of its own". Measured
on the real demo under that exact filter: eleven events, every one with `span: null` and every one
carrying its node.

Three smaller ones. The `sequencer` span was built at the `spawn` call site, so it would have
taken a caller's span as its parent for the actor's whole life — latent today, but `spawn` is
public and 3d adds a mediator. A client's own mistake reports at INFO now rather than WARN: a
client looping a bad request was writing one default-visible warning per attempt, carrying its
own unbounded `act_as` and `detail`. And a Cargo.toml comment said one test reads the JSON back
when two do.

**An eighth review round found no functional bug and six things, five fixed.** The first
reversed a call made in this branch's first commits, and the reasoning is worth keeping: a
directive silences a whole target, not the one message that motivated it. See the top of this
file.

Two more were about which faults stay indistinguishable. `NotFound` is reachable from client
input alone — an exercise naming an archived contract — so it joins `InvalidArgument` on the INFO
side; a client polling one was writing a default-visible warning per attempt with its own
unbounded content. And `request failed` carried no sequence, though two of the four faults it
covers happen after a sequence exists. The JSON writer emits a span's fields and its name but
never an id, so two concurrent submissions from one party could not be paired with their
outcomes. The `submit` span now declares `seq` empty and records it.

Two smaller ones. `applied`, `skipped` and `submitted` omitted the `node` field their siblings
carried, which made CLAUDE.md's invariant false for a consumer that does not project span fields
onto events. And the "one line that is not JSON" note missed a second source: an unparseable
`RUST_LOG` makes `from_env_lossy` print `ignoring ...` and then run at the default, so a typo'd
level shows neither events nor a machine-readable reason.

**Issue #61 carries the sixth.** A participant reaped for lag exits 0, exactly like an orderly
shutdown, so a supervisor does not restart it. The event is there now, but this participant
cannot tell the two apart — the sequencer knows which it was, and that fact is in the other
process. Changing the exit code is a behaviour change, not an observability one.

**A ninth review round found no logic defect and nine things, eight fixed. Two of them reversed
earlier rounds of this branch, and the reason is the same both times.** A level was lowered on
the argument that a client caused the fault, when the code cannot in fact tell.

`NotFound` is back at WARN. A client naming an archived contract causes it, and so does a
participant that has not yet applied the create — the interpreter cannot separate them, so this
cannot either, and a node serving wrong answers is the costlier of the two to miss.
`dropping subscriber` is back at WARN for both causes. A subscriber that hung up on purpose looks
identical to one killed by SIGKILL, the OOM killer, or a dropped link; below the default filter
that left no trace in either process. `reason` still carries `full` against `closed`.

**The sequencer's events now carry `node = "synchronizer"`.** They had none at all, and the
`sequencer` span carries only a name, so a consumer that does not project span context saw three
events with no emitter. Measured on a demo run: six events, none of them missing a node.

**Four coverage gaps closed.** The `undecodable payload` event is driven by submitting three
bytes of garbage. The WARN half of the client-versus-node split is driven by a create for a
package this participant never registered. And the three untested `gate` literals —
`consistency`, `payload`, `duplicate_contract` — are each driven now, which matters because 3d
aggregates on that field and a mistyped literal would have shipped silently.

**Issue #62 carries the one worth knowing about.** The subscriber writes to stderr synchronously,
and the sequencer emits an event per submit from inside the single ordering actor. Under
`RUST_LOG=info` a reader that stops draining a pipe stalls global ordering. **Raising the default
to INFO made that reachable without configuring anything**, which is not the premise #62 was
filed under; the issue now says so. The fix is a non-blocking writer, which trades dropped events
for the block and deserves its own decision.

**A tenth review round found a real bug, and this branch's own test had been arranged so it
could not show.** The apply loop did not advance its watermark for a payload it could not decode.
The next delivered sequence then read as a hole, `apply_sequenced` reported a sequence gap, and
the node stopped for good — so one sender's malformed bytes would have taken down every
store-backed participant on the network. That is the opposite of the arm's own rule, which says
an undecodable payload is the sender's problem and not this node's.

**The test submitted the garbage last**, so nothing followed it and the failure never surfaced.
Moved to the middle it fails with `Closed` on the outcome channel, because the loop is dead.
`altcanton_view::record_skipped` fixes it, doing the same bookkeeping `ApplyOutcome::Skipped`
already did for a transaction a participant does not witness: nothing applied, progress recorded.

**The bug predates this branch.** What this branch did was rewrite that arm, add the gap's ERROR
event, and write the first test that drives it. This is the one behaviour change in an otherwise
observability-only PR.

**The gap event no longer asserts a cause it cannot know.** It said "deliveries were missed",
which was wrong for exactly the case above — the delivery arrived and this node dropped it. It
now reports what it observed: this store applied nothing for those sequences and cannot recover
them.

**An eleventh review round found a hole in the tenth round's own fix.** `record_skipped` wrote
the watermark unconditionally, going round both guards `apply_sequenced` applies. A participant
restarting against a persisted store at sequence 42, on a network that has reached 100, would
jump its watermark to 101 if the first message after resubscribing happened not to decode — and
carry on serving a store that had silently lost 43 to 99. The gap guard exists to stop exactly
that.

**One guard now serves both callers.** `check_watermark` holds the idempotency check and the gap
check, and `apply_sequenced` and `record_skipped` both go through it. Converging the two is what
made the hole visible, which is the same technique that found `_lock` during the encoding work. A
test drives all three cases, and reverting to the unguarded write turns it red.

Three smaller ones. The synchronizer binary's own startup event named no emitter, because
`SYNCHRONIZER` was private to `sequencer.rs` — the demo measurement could not have caught it,
since the demo never runs that binary. Both identity spans now say `parent: None` rather than
relying on where the line sits: `apply_stream` is public, and a 3d caller awaiting it from inside
a mediator span would have nested every apply event under that span for the node's life. And a
sixth-round paragraph in this file still described a level the ninth round had reversed.

## The pilot's decision on the default level — 2026-08-23

**The default is `info`, and `neo4rs` is cut to WARN.** The `warn` default hid five lines that
used to print unconditionally, and the sharp case was the 3a transport path: its whole output is
one event per delivered message, so an unconfigured run was indistinguishable from a hung process.

Measured on one demo run: 6 JSON lines at the old `warn` default, 33 at a plain `info`, 25 with
the `neo4rs` cut. The eight lines that cut removes are connection-pool chatter — pool sizes and
new connections — and every warning neo4rs raises survives, including that a store URI's embedded
credentials or its path are being ignored. An earlier revision used `neo4rs=error` and lost those
two; `warn` is the level that keeps them.

Measured on the 3a path with `RUST_LOG` unset, which is what this changed: the participant writes
`participant starting`, `submitted payload` and `delivered`, and the synchronizer writes
`sequencer listening`, `subscribed` and `sequenced`. The round trip reads end to end across two
processes.

**The cost is the demo.** Its narration is stdout and the events are stderr, so in a terminal the
two interleave. `just demo-layer3-up 2>/dev/null` reads the story alone, and `1>/dev/null` reads
the events alone. The narration itself is byte-identical to a run before this branch.

**A twelfth review round found no functional bug and eight things, all fixed.** One mattered.
The client-versus-node level split judged by `Status::code()`, and `InvalidArgument` cannot draw
that line: `status_of` maps `ExErr::Reject` to it, and the interpreter raises `Reject` for a guest
that fails a precondition or returns a bad result. A node started with a stale `--component` was
reporting its own misconfiguration at INFO, under a label meaning the caller got it wrong.

**The split judges by origin now.** `validate_request` is the one step that examines the request
itself, so a failure of it is the client's and every failure after it is not. The test proves the
distinction is real: two events now carry `InvalidArgument`, one from validation at INFO and one
from the guest at WARN, and reverting to the code-based split turns it red.

`request failed` also carries `seq` as a field where one exists, not only on the span — the
branch's own rule is that the field is the guarantee.

**Five stale claims, all created by the commit that raised the default.** The top of this file
still said the default was `warn`, and several paragraphs cite the top as authoritative. It also
still said no dependency is suppressed, which would have led the next session to delete the
`neo4rs=warn` directive that CLAUDE.md says to keep. The 3a path's comment still told an operator
to set `RUST_LOG=info` and go read an open question that is now closed. And CLAUDE.md had two
bullets saying the same thing about stdout and stderr.

**Issue #62's premise changed with it**, which is the one worth a second look. The synchronizer's
per-submit stderr write can stall global ordering, and while the default was `warn` no event on
that path fired unconfigured. At `info` it does, so the stall is reachable with no configuration.
The issue carries the correction.

**A thirteenth review round found no functional bug and five things, all fixed. The first is the
same lesson for a third time.** The level split still claimed blame, and after validation this
code cannot know it. A client exercising a mistyped contract id gets `NotFound` from the
interpreter; so does a participant that has not yet applied the create. A guest failing a
precondition on the client's own argument values gets `Reject`; so does a node running a stale
`--component`. Each pair is one code from two situations.

**So the level says how far the request got, not whose fault it was.** INFO means this node
rejected it before doing anything. WARN means this node began work and could not finish. That is
knowable; blame is not. The comment says so, and says not to build an alert rule reading WARN as
"this node is broken".

**`RUST_LOG=` set but empty skipped the `neo4rs` cut.** `var_os` answers `Some("")`, while
`from_env_lossy` treats an empty value as no directives at all — so the run supplied nothing and
still lost the cut. Measured both ways on a demo run: 33 JSON lines with 8 of pool chatter before,
25 with none after. A shell wrapper or a compose file exporting the name empty is the ordinary way
to hit it.

**Two conceded gaps got dispositions, which the discipline requires.** Issue #63 carries the
unbounded volume and content a client can drive through `request failed`. Issue #62 widened: the
synchronous stderr write is on the participant's apply loop and its request path too, not only the
sequencer's ordering actor, and both modules now name it where their writes are.

## What is next

- **Issue #50** — `leaf` and `path` name a tree the payload no longer has. **Sequenced behind
  issue #30 on purpose**: a WIT rename rebuilds six committed `.wasm` fixtures, and a fixture
  diff means nothing while the build embeds an absolute path. Do not start the rename first.
- Then **3d**.
- **Two follow-ups this branch filed.** Issue #58: `altcanton-store::commit`'s rollback is
  silent, and that crate emits nothing. Issue #59: six test files now duplicate their harness
  helpers instead of sharing a `tests/common/mod.rs`.
- Open issues carry the rest: #56, #55, #54, #47, #41, #39, #38, #37, #30, #16.
- **Spec §19.1 decision 2 was answered no.** The deferred payload-encoding decision gets no
  GitHub issue of its own. The merged spec and the CHANGELOG record the closure, and an issue
  opened only to close it adds nothing.


## Evidence the tests can fail

**`just sabotage` produces the table below. Re-run it whenever you add a test; do not edit a
cell.** The two `?` sabotages are gone: `leaves()` is total, so neither helper returns a
`Result` any more. Two leaf sabotages replace them, because the leaves are what the `Result`
used to carry.

| Sabotage | `altcanton-contract` | `altcanton-execution` | `altcanton-model` | `altcanton-participant` | `altcanton-proto` |
|---|---|---|---|---|---|
| Hand `T::NAME`, `T::MODULE` to the constructor in `create_args` | 2 red: `create_args_hands_the_module_the_name_and_the_leaves_to_the_constructor_in_order`, `each_helper_reads_its_own_traits_name_on_a_type_implementing_both` | 1 red: `a_client_builds_a_create_command_from_the_template_type` | 0 | 0 | 0 |
| Discard the template's leaves in `create_args` | 1 red: `create_args_hands_the_module_the_name_and_the_leaves_to_the_constructor_in_order` | 1 red: `a_client_builds_a_create_command_from_the_template_type` | 0 | 0 | 0 |
| Discard the choice's leaves in `exercise_args` | 1 red: `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 1 red: `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | 0 | 0 |
| Pass the choice's own name where `exercise_args` owes the template's | 2 red: `each_helper_reads_its_own_traits_name_on_a_type_implementing_both`, `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 2 red: `a_choice_aimed_at_another_packages_contract_is_rejected`, `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | 0 | 0 |
| Pass the template's name where `exercise_args` owes its module | 2 red: `each_helper_reads_its_own_traits_name_on_a_type_implementing_both`, `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 2 red: `a_choice_aimed_at_another_packages_contract_is_rejected`, `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | 0 | 0 |

**`altcanton-model` joined the table by discovery**, because `fieldmap.rs`'s rustdoc names
`create_args`. Its `0` is honest — measured, nothing red — but it is a doc mention rather than a
helper call, and the recipe's grep cannot tell the two apart.

**`altcanton-participant` and `altcanton-proto` join the table the same way, new this
sub-project.** `crates/altcanton-participant/tests/submission.rs` names `exercise_args` in a
comment, and `crates/altcanton-proto/tests/participant_wire.rs` does too. Neither test calls
either helper. Both `0`s are honest — measured, nothing red — but they are doc mentions, not
guarded calls. `demo_layer3.rs` is the one real caller in this branch, and it stays an example,
so it never reaches this table at all.
