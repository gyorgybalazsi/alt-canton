# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

Durable facts do not belong here. They were here, they went stale, and moving them out is why
this file is short.

## Where things stand — 2026-08-22

**The typed payload boundary is merged**, as PRs #48 and #49. A payload is now a code ref, an
optional choice name, and a flat list of named scalar leaves; JSON has left the payload path.
`CHANGELOG.md` carries what changed and why, and PR #49's description carries the measurements
with the commit they were taken at.

Measured at `21723a2`, the merge of PR #49, and unchanged by the docs commits since:

| Group | Now | Before, `7311a81` |
|---|---|---|
| non-Docker workspace | 235 passed, 0 failed, 0 ignored | 212, 0, 4 |
| `altcanton-store` | 15 passed | 13 |
| `altcanton-view` | 19 passed | 14 |
| `altcanton-ledger` | 6 passed | 6 |
| `just test-contracts` | 8 passed | 8 |
| `just lint` | exit 0, 7 warnings | the same 7, same files |

**Every contract id in the Layer 3 demo is unchanged**, which is what says the canonical bytes
survived the rewrite: ids are content-addressed from the payload. `Shared` is still
`4e894b13447621f98a02aad1c8d8c9629cacd3d20800c6ad987670f6d1110c61`.

## What is next

- **PR 3 of the encoding** — hostile-guest probes, the remaining documentation, and the
  optional dedup of `scalar_to_bolt` and the reserved-key lists (spec §19.1 decision 1, still
  the pilot's). Both copies now carry a `Timestamp` arm and a nested-list rejection, so a dedup
  has two more reasons and one more risk: they must not drift apart first.
- **Issue #50** — `leaf` and `path` name a tree the payload no longer has. **Sequenced behind
  issue #30 on purpose**: a WIT rename rebuilds six committed `.wasm` fixtures, and a fixture
  diff means nothing while the build embeds an absolute path. Do not start the rename first.
- Then **3c** (`feature/layer3-3c-submission-service`, spec written, marked blocked), then **3d**.
- Open issues carry the rest: #47, #41, #39, #38, #37, #30, #16, #15.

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
