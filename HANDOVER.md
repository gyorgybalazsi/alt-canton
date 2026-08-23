# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

Durable facts do not belong here. They were here, they went stale, and moving them out is why
this file is short.

## Where things stand — 2026-08-23

**3c is done**, on `feature/layer3-3c-service`. The participant now serves a `Submission` gRPC
service. A client submits commands to one participant. The participant interprets them against
its own store. It submits the result to the sequencer. It waits for its own apply loop to process
that sequence. It reports the outcome. `crates/altcanton-proto/proto/participant.proto` carries
the wire, and `docs/contract-language.md` now names it beside `interp.rs`'s `Command` as
something a client assembles.

**The demo now drives through the service.** `demo_layer3.rs` submits every command over gRPC
instead of calling the interpreter directly. It still produces five transactions with one
rejection, at `seq=4`. Alice witnesses 4 of 5 and bob 3 of 5, unchanged.

**Four pieces carry the wiring.** `--listen <host:port>` binds the service. It requires
`--store-uri` and at least one `--component`. `--component <package>=<path>` registers a package
and its wasm component. It is repeatable. `Neo4jStore` derives `Clone`, so the service holds an owned
store handle that shares the apply loop's connection pool rather than opening a second one.
`apply_stream` and `subscribe_and_apply` take a new `broadcast::Sender<(u64, ApplyOutcome)>`. The
apply loop publishes each sequence's outcome on it. The service holds a `broadcast::Receiver`
of the same channel and resubscribes per request, so the apply loop holds the last sender. A
sender kept beside it would keep the channel open for the service's whole life, and a request
waiting on a loop that has stopped could never fail with `Aborted`.
`altcanton_proto::codec::args_to_proto` and `proto_to_args` are now public, for the same
request the service decodes and the transaction it builds.

**This closes issue #15.** `main.rs` rejects `--submit` once `--store-uri` is set, because the
3b view path owns the subscription and never returns. Before 3c, that left a participant with a
store unable to submit at all. The submission service closes that gap: a participant with a
store now takes commands over gRPC.

**Issue #54 records an accepted trade, not a fix.** A client supplies the 32-byte seed a request
commits with. A colliding seed lets a client choose the contract ids it produces. The issue
names why that is accepted rather than closed.

**The suite runs in six groups now, not five.** `altcanton-participant` takes its own group at
`--test-threads=1`. Its `tests/apply_loop.rs` starts a Neo4j container per test and six tests
now do, which the workspace group would have run in parallel. `CLAUDE.md` carries the commands.

Measured at `4e786e1`, and green in all six groups:

| Group | Now | Before, `023fb6c` |
|---|---|---|
| non-Docker workspace, participant excluded | 244 passed, 0 failed, 5 ignored | 248, 0, 0 |
| `altcanton-participant` | 31 passed | in the workspace group |
| `altcanton-store` | 18 passed | 17 |
| `altcanton-view` | 21 passed | 21 |
| `altcanton-ledger` | 6 passed | 6 |
| `just test-contracts` | 8 passed | 8 |
| `just lint` | exit 0, 7 warnings | the same 7, same files |

The five ignored are `ignore` doc-tests in `altcanton-contract` and
`altcanton-contract-macros`, four of them in `guest.rs` and `lib.rs`. The `023fb6c` column
records zero ignored, which this run does not reproduce and did not re-measure.

`altcanton-store` gains one test, `a_cloned_store_reads_what_the_original_wrote`, pinning the new
`Clone` impl.

**Two test files are new since `023fb6c`, not three.** `crates/altcanton-participant/tests/submission.rs`
holds 8 tests and runs in the participant group. `crates/altcanton-proto/tests/participant_wire.rs`
holds 5 tests and runs in the workspace group. `git diff --diff-filter=A --name-only 023fb6c HEAD
-- crates/` names those two and no other test file.

**`crates/altcanton-participant/tests/apply_loop.rs` is not new.** It existed at `023fb6c` with
one test, and it holds six now. That growth is why the participant needs its own group.

## What is next

- **Issue #50** — `leaf` and `path` name a tree the payload no longer has. **Sequenced behind
  issue #30 on purpose**: a WIT rename rebuilds six committed `.wasm` fixtures, and a fixture
  diff means nothing while the build embeds an absolute path. Do not start the rename first.
- Then **3d**.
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
