# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

Durable facts do not belong here. They were here, they went stale, and moving them out is why
this file is short.

## Where things stand — 2026-08-29

**3d is designed and not built.** The branch is `feature/layer3-3d-confirmation-mediator`,
off `main` at `5fcdd40`. It carries 21 commits and **no code at all**. Every one edits
`docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`, except the
first, which adds `LICENSE`, `NOTICE` and a `Cargo.toml` line.

**The repository is Apache-2.0 now.** It carried no license, so it was all-rights-reserved by
default. That mattered once 3d began deriving logic from Canton's source deliberately. `NOTICE`
says no Canton source is bundled, and §2 of the design carries the policy: reimplement, never
port, and name the Canton file, symbol and date read for every derivation.

**Fifteen review rounds ran against the design.** Rounds 1 to 4 found contradictions and one
broken property. Rounds 5 to 9 found real gaps. Rounds 10 to 15 found refinements. The review
converged in the sense that it stopped finding defects, and **it did not converge by running out
of rounds** — see "What is next" for why to stop anyway.

### The four findings worth carrying forward

**1. Proving a lemma showed its consumer was wrong.** §18.6 proves obligation 3, that a view's
confirming parties equal the authorization scope increment. The proof succeeded. It then showed
that §9's check 6 quantified over confirming parties where the model requires only required
authorizers. The two differ by the target's signatories, which an exercise adds to the child
scope precisely because they are not in the parent's. **The check would have rejected almost
every nested exercise.**

**2. One hash design caused four separate defects.** The view hash was a single hash over the
whole view, so no party could verify a part without holding all of it. The mediator could not
check the informee data it was handed, a recipient could not prove where its view sat, one spine
could not serve an envelope holding two maximal views, and a core carried no parent link. §6.6
now hashes four field hashes, and the pilot chose that over leaving four gaps to the branch.

**3. A submitter could throw away an honest veto.** It declared a smaller confirming set to the
mediator than to the recipients. Coverage held and unanimity broke, so no amount of honesty
helped. §10 now recomputes every view hash from the informee data it is given.

**4. Two checks the design relied on were never in its list.** The informee recomputation that
§18's third accept depends on entirely, and the lock conflict §11 rejects under its own reason
code. §9 has eight checks now. **A condition on a check nobody runs is not a condition.**

### The decisions the pilot made

- **Canton's local filter, over the old accept.** A participant discards a view its own checks
  rejected, rather than writing it. Canton keeps a failed view's valid subviews, which reversed
  a closure rule written a day earlier. Read in `ModelConformanceChecker.findValidSubtransactions`
  on 2026-08-29.
- **§19 records five decisions**, all closed on 2026-08-29: the sequencer delivers every
  sequence to every subscriber; the seed tree ships ahead of 3d; 3d ships as three branches;
  3d precedes issues #30 and #50; a tolerated contract gets a warning.
- **Responses batch per participant**, reversing the per-view choice of 2026-08-24.
- **The verdict carries what the mediator counted**, so a participant checks the arithmetic and
  sees its own answer dropped or altered.
- **Apache-2.0**, over the Rust ecosystem's dual MIT/Apache norm, to match Canton.

### What §20 still holds

- **§18's theorem is stated and not proved.** §18.5 states it as eight obligations and one
  hypothesis about graphs. **Obligation 3 is the only one discharged.** Obligation 9 has
  published machine-checked work behind it. Item 5 is the hypothesis, and no proof reaches it.
- **The §6.6 redesign is newly written and unbuilt.** It is the largest single piece the
  view-tree branch carries.
- **Canton's `commitAfterFailedActivenessCheck` stays unadopted**, because §2 forbids taking a
  decision whose reason is absent from the code.

## What is next

- **Start §19's second decision: the seed tree, in its own pull request.** It changes
  `altcanton-model` and `altcanton-execution`, and it moves every derived contract id with the
  demo's recorded hashes behind them. On its own branch a reviewer sees that nothing else moved.
- **Then 3d's three branches**, in §19's order: conformance and the one-core entry point; the
  mediator and the verdict; views on the wire.
- **Do not run a sixteenth review round.** Rounds 13 to 15 yielded two real gaps out of six
  findings, and the next reader cannot tell a real finding from a plausible one at that ratio.
  **Every defect this session came from reading a document nothing has executed.** The next real
  ones come from a compiler.
- **Issue #50 and issue #30 now sit behind 3d**, by §19's fourth decision, which reverses what
  `CLAUDE.md` says about the queue.
- Open issues carry the rest: #62, #59, #58, #56, #55, #54, #47, #41, #39, #38, #30, #16.

## Evidence the tests can fail

**`just sabotage` produces the table below. Re-run it whenever you add a test; do not edit a
cell.** **This piece of work added no test and no code**, so the table is the payload-encoding
work's, reproduced unchanged. It is still accurate for the tree. The next piece of work adds
tests, and it regenerates the table rather than extending this one. The two `?` sabotages are gone: `leaves()` is total, so neither helper returns a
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
