# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

Durable facts do not belong here. They were here, they went stale, and moving them out is why
this file is short.

## Where things stand — 2026-08-23

**PR 3 of the encoding is done**, on `feature/payload-encoding-pr3`. It carries the
hostile-guest probes, the documentation, and the dedup that spec §19.1 decision 1 left to the
pilot. It also carries a bug the dedup uncovered.

**Two reserved-name lists had drifted, and neither was correct.** Each writer touches one name
the other does not. `altcanton-store` sets `_lock` on the target of an exercise or a fetch and
removes it when the commit ends. `altcanton-view` strips `tmp_tx` from every node in the
transaction, `Created` included. A payload field of either name was destroyed, and the stored
payload then disagreed with the contract id it was hashed from. Measured before the fix: a
contract created with `_lock` in its payload read back as `FieldMap({"v": Int(1)})` after one
non-consuming exercise.

There is now one list, in `altcanton-store`, holding eight names. It drops `choice_name`, which
no writer touches on a `Created` node. `altcanton-execution`'s `fieldmap_from_leaves` reads it
too, so the boundary has a fourth rule beside no-empty-name, no-dot and no-duplicate.

**A review pass after the code found six more defects**, and all six are fixed. Two mattered.
A client's command carries a field map rather than leaves, so it missed the boundary's rules
entirely. And a `timestamp` leaf's extremes have no Neo4j representation, which is the same
store-error-stops-the-node hazard the name rules close, so the boundary rejects one of those too.

Measured after those fixes, and green in all five groups:

| Group | Now | Before, `21723a2` |
|---|---|---|
| non-Docker workspace | 248 passed, 0 failed, 0 ignored | 235, 0, 0 |
| `altcanton-store` | 17 passed | 15 |
| `altcanton-view` | 21 passed | 19 |
| `altcanton-ledger` | 6 passed | 6 |
| `just test-contracts` | 8 passed | 8 |
| `just lint` | exit 0, 7 warnings | the same 7, same files |

**Four routes carry a payload to the store, and all four are covered.** A guest's leaves meet
`payload_from_wit`; a client's command meets `check_field_map` in `run_commands`; a peer's
transaction meets `check_payloads` in `apply_sequenced`. The fourth, a hand-built `Transaction`
through `validate_and_commit`, relies on the store's own guard and reports a store error rather
than a rejection. That is accepted, not overlooked: `validate_and_commit` is Layer 1's direct API
and its only callers are that layer's demo and tests.

**The Layer 3 demo runs unchanged.** `Shared` is still
`4e894b13447621f98a02aad1c8d8c9629cacd3d20800c6ad987670f6d1110c61`, alice witnesses 4 of 5
transactions and bob 3 of 5.

**Only `probes.wasm` moved.** A forced rebuild printed six `Creating component` lines and the
other five fixtures came out byte-identical, so the unchanged hashes mean something.

## What is next

- **Issue #50** — `leaf` and `path` name a tree the payload no longer has. **Sequenced behind
  issue #30 on purpose**: a WIT rename rebuilds six committed `.wasm` fixtures, and a fixture
  diff means nothing while the build embeds an absolute path. Do not start the rename first.
- Then **3c** (`feature/layer3-3c-submission-service`, spec written, marked blocked), then **3d**.
- Open issues carry the rest: #47, #41, #39, #38, #37, #30, #16, #15.
- **Spec §19.1 decision 2 was answered no.** The deferred payload-encoding decision gets no
  GitHub issue of its own. The merged spec and the CHANGELOG record the closure, and an issue
  opened only to close it adds nothing.

## Evidence the tests can fail

**`just sabotage` produces the table below. Re-run it whenever you add a test; do not edit a
cell.** The two `?` sabotages are gone: `leaves()` is total, so neither helper returns a
`Result` any more. Two leaf sabotages replace them, because the leaves are what the `Result`
used to carry.

| Sabotage | `altcanton-contract` | `altcanton-execution` | `altcanton-model` | `altcanton-participant` |
|---|---|---|---|---|
| Hand `T::NAME`, `T::MODULE` to the constructor in `create_args` | 2 red: `create_args_hands_the_module_the_name_and_the_leaves_to_the_constructor_in_order`, `each_helper_reads_its_own_traits_name_on_a_type_implementing_both` | 1 red: `a_client_builds_a_create_command_from_the_template_type` | 0 | no test names a helper |
| Discard the template's leaves in `create_args` | 1 red: `create_args_hands_the_module_the_name_and_the_leaves_to_the_constructor_in_order` | 1 red: `a_client_builds_a_create_command_from_the_template_type` | 0 | no test names a helper |
| Discard the choice's leaves in `exercise_args` | 1 red: `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 1 red: `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | no test names a helper |
| Pass the choice's own name where `exercise_args` owes the template's | 2 red: `each_helper_reads_its_own_traits_name_on_a_type_implementing_both`, `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 2 red: `a_choice_aimed_at_another_packages_contract_is_rejected`, `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | no test names a helper |
| Pass the template's name where `exercise_args` owes its module | 2 red: `each_helper_reads_its_own_traits_name_on_a_type_implementing_both`, `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 2 red: `a_choice_aimed_at_another_packages_contract_is_rejected`, `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | no test names a helper |

**`altcanton-model` joined the table by discovery**, because `fieldmap.rs`'s rustdoc names
`create_args`. Its `0` is honest — measured, nothing red — but it is a doc mention rather than a
helper call, and the recipe's grep cannot tell the two apart.
