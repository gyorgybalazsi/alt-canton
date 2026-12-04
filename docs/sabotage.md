# Sabotage table

Each row breaks one promise that `create_args` or `exercise_args` makes. Each cell says which
tests in that crate go red. A 0 where this table says otherwise means that a test stopped guarding
what it was written to guard.

**No task regenerates this table any more, so treat it as a dated record. Never edit a cell.**
Regenerated 2026-09-08. A partial rerun on 2026-09-19 reproduced the first three rows byte for byte.

**The `cargo xtask sabotage` task was deleted on 2026-09-19.** One run took about an hour, at
11.5 minutes per row. Each row edits `altcanton-contract`, which every guest depends on, so each row
rebuilt most of the workspace. The run on 2026-09-19 was killed for low memory in row 4, and the
kill left `lib.rs` sabotaged. The table had not changed since 2026-09-08.

**To restore the task**, find the commit that deleted it and revert that commit:

```sh
git log --oneline -S 'fn sabotage' -- xtask/src/main.rs
git revert <the newest commit it lists>
```

Before a restored run, commit your work and stop rust-analyzer. The task edits `lib.rs` in place,
and rust-analyzer re-checks the workspace after every edit.

| Sabotage | `altcanton-contract` | `altcanton-execution` | `altcanton-model` | `altcanton-participant` | `altcanton-proto` |
|---|---|---|---|---|---|
| Hand `T::NAME`, `T::MODULE` to the constructor in `create_args` | 2 red: `create_args_hands_the_module_the_name_and_the_leaves_to_the_constructor_in_order`, `each_helper_reads_its_own_traits_name_on_a_type_implementing_both` | 1 red: `a_client_builds_a_create_command_from_the_template_type` | 0 | 0 | 0 |
| Discard the template's leaves in `create_args` | 1 red: `create_args_hands_the_module_the_name_and_the_leaves_to_the_constructor_in_order` | 1 red: `a_client_builds_a_create_command_from_the_template_type` | 0 | 0 | 0 |
| Discard the choice's leaves in `exercise_args` | 1 red: `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 1 red: `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | 0 | 0 |
| Pass the choice's own name where `exercise_args` owes the template's | 2 red: `each_helper_reads_its_own_traits_name_on_a_type_implementing_both`, `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 2 red: `a_choice_aimed_at_another_packages_contract_is_rejected`, `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | 0 | 0 |
| Pass the template's name where `exercise_args` owes its module | 2 red: `each_helper_reads_its_own_traits_name_on_a_type_implementing_both`, `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 2 red: `a_choice_aimed_at_another_packages_contract_is_rejected`, `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | 0 | 0 |

**Three crates reach this table by a doc mention rather than a helper call.** `altcanton-model`'s
`fieldmap.rs` names `create_args` in rustdoc. `altcanton-participant`'s `tests/submission.rs` and
`altcanton-proto`'s `tests/participant_wire.rs` name `exercise_args` in comments. Their zeros are
honest, because the task measured them. The task's search cannot tell a mention from a call.
`demo_network.rs` is the one real caller, and it is an example, so it never reaches this table.
