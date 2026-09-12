# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

**Every `§N` in this repo names the 3d design spec**,
`docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`, which runs
`## 1.` to `## 20.`. **`Task N` names a plan.** Plans carry no §-numbered sections.

## What this session did

**It started the Solana layer, and then it verified the result and found it defective.** Four
pull requests merged, all on 2026-09-12.

- **`ce716aa` — PR #127, the toolchain.** The pin moves from rustc 1.97.1 to 1.98.1, and the six
  `.wasm` fixtures are rebuilt under it. The rebuild is not housekeeping: an A/B at one path
  showed all six fixtures change with the compiler, so without it every later
  `just build-contracts` would leave six modified files for good.
- **`cebd233` — PR #129, the design.** `docs/superpowers/specs/2026-09-12-altcanton-solana-ordering-design.md`:
  a Solana program assigns every sequence, each node verifies the order against the chain itself,
  and a relay delivers payloads while proving it holds them.
- **`842656e` — PR #130, the first repair.** Four verification lenses and a spike found **nine
  blockers** in that design.
- **`1a9a868` — PR #131, the repair of the repair.** One lens scoped to #130's own diff found
  **thirteen more**, five substantive.

**The design is piece one of five.** The others are several synchronizers, the topology ledger,
order-time conflict detection, and keys for parties. The document opens by saying which it is.

## Current measured state

Each number was taken on 2026-09-12.

- **`main` is at `1a9a868`**, in sync with origin, working tree clean. **No pull request is open.**
  **39 issues are open**, one more than this morning: #128, the relay's batch-retention rule.
- **The suite ran in full under the new compiler, before the design work**: `cargo check
  --workspace --all-targets` exits 0 with zero compiler warnings, and the six groups exit 0 at
  **673 passed, 0 failed, 5 ignored** — 514 workspace, 99 `altcanton-participant` at one thread,
  18 `altcanton-store`, 28 `altcanton-view`, 6 `altcanton-ledger`, 8 `just test-contracts`.
  Every group's result lines were checked for a nested test binary; none appeared.
- **After the fixtures were rebuilt, the two groups that read them ran again** — `altcanton-execution`
  names them in 21 files and `altcanton-participant` in 8 — and returned the same 514 and 99.
- **`just lint` exits 0 at the same seven pre-existing warning locations**, and no others.
- **`docker ps` is clean**, and no `.wasm` fixture is modified in the working tree.
- **`just sabotage` did not run**, and the table below is unchanged. All four merged diffs return
  zero hits for `create_args` and `exercise_args`, measured by grepping each range.

## The next thing to do

**Run ONE lens over `git diff 842656e 1a9a868` — PR #131's own diff — and only then `plan`.**
The pilot asked for that review in a fresh session, on 2026-09-12.

**Why that diff specifically.** #131 has had no review pass, and it is a repair of a repair.
Three rounds have now each found the defects in the previous round's fixes: four lenses found
nine in the design, one scoped lens found thirteen in the first repair, and nothing has looked
at the second. Give it the brief that worked: does the repair introduce new false claims, and
does it contradict what it did not touch?

**After that, `plan`.** The design asks for three branches — the `Orderer` trait first, then the
program with `batch.rs`, then the relay, the reader and the demo. Only the third needs a
validator.

## Open decisions

**None.** The pilot took seven on 2026-09-12: the first piece to build, what the chain must
guarantee, where the chain runs, finalized as the only commitment level, avm as the build path,
the receipt mechanism, and "accept no gaps" — which turned four conceded gaps into mechanisms.
**Five accepts carry that date**, all recorded in the design's own open questions.

**Nine decisions in the design are mine, not the pilot's**, each listed with its alternative so
none reads as settled. The ninth — ordering moves off the mediator's loop and the apply loop —
is already built into the Design, so overturning it changes the Design rather than a list entry.

## Loose ends

- **Five facts in the design are unmeasured**, and its open questions name them: the finality
  time at `--ticks-per-slot 8`, a real dependency resolve against this workspace, the client API
  that builds an Ed25519SigVerify instruction, the release trains on the day the plan starts, and
  whether an Anchor build is byte-reproducible here — which decides whether the `.so` is committed.
- **Issue #128** carries the relay's retention rule, including what a node does when it asks for
  a batch that was pruned.
- **The demo has not run under rustc 1.98.1.** PR #127's evidence stops at the test suite.
- **`cargo-build-sbf` 4.3.0 and platform-tools v1.57 are now installed on this machine**, from the
  spike. Nothing in the repository depends on them yet.

## What not to relearn

**A design can be internally consistent, survive four review rounds, and still promise a check
the chain cannot perform.** The receipt check said the program "compares those bytes itself".
Agave's `precompiles/src/ed25519.rs` resolves each offset against another instruction unless the
index is `u16::MAX`, so an attacker has the precompile verify its own key over its own message
while the program reads planted bytes. **A spike built that transaction and the check accepted
it.** Pinning the count, the three indices and the message length rejected it. Four lenses
reached the weakness by argument; only building it proved the argument right.

**A forgery you failed to build is not a forgery that cannot be built.** Three of my own
construction faults each produced a red test that read like "the design is fine": LiteSVM
registers no ed25519 precompile without its `precompiles` feature, a message-shape mismatch
killed the transaction on length, and a signature covered more bytes than the header declares.
The honest leg had to go green first, or every other result was noise.

**After a repair, point the next pass at the repair.** Four lenses over the whole design cost
four agent runs and produced one false finding. One lens over the repair's diff cost a single run
and found thirteen defects. Two of them were the fix miscounting itself — "Eight decisions" over
nine items, "fourteen plus seven" over twenty-six rows — in a document where I had fixed the
identical defect one round earlier.

**A count is evidence only while a reader can reproduce it at that commit.** The design printed
repository-wide counts of 39 and 21; the repair then deleted the sentence that contained those
literals, so at the commit printing them they are 38 and 20. Three greps of mine gave three
different answers to one question, because an alias, a `push`, a tail expression and two
multi-line bindings each escaped a different pattern.

**A wrapped phrase defeats a single-line grep.** Two lenses claimed §7.1 never says
`SequencedMessage` is final — it does, across two lines. Then my own grep for a sentence I had
written myself missed it the same way. Grep for a short fragment, never a clause.

**End a measured command with `exit $rc`, and chain post-merge checks with `&&`.** Two background
jobs reported exit 0 while cargo had exited 1, because each ended in `tail`. And a `;` chain ran
every verification against a merge that had already failed, printing a 366-line "squash carried
the tree?" diff that meant nothing. `gh pr merge` seconds after a push fails with
`mergeable=UNKNOWN`; poll until it reads `MERGEABLE`.

## The sabotage table

**`just sabotage` produces the table below. Re-run it whenever you add a test. Never edit a cell.**
Regenerated 2026-09-08. It is byte-identical to the table this work inherited.

| Sabotage | `altcanton-contract` | `altcanton-execution` | `altcanton-model` | `altcanton-participant` | `altcanton-proto` |
|---|---|---|---|---|---|
| Hand `T::NAME`, `T::MODULE` to the constructor in `create_args` | 2 red: `create_args_hands_the_module_the_name_and_the_leaves_to_the_constructor_in_order`, `each_helper_reads_its_own_traits_name_on_a_type_implementing_both` | 1 red: `a_client_builds_a_create_command_from_the_template_type` | 0 | 0 | 0 |
| Discard the template's leaves in `create_args` | 1 red: `create_args_hands_the_module_the_name_and_the_leaves_to_the_constructor_in_order` | 1 red: `a_client_builds_a_create_command_from_the_template_type` | 0 | 0 | 0 |
| Discard the choice's leaves in `exercise_args` | 1 red: `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 1 red: `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | 0 | 0 |
| Pass the choice's own name where `exercise_args` owes the template's | 2 red: `each_helper_reads_its_own_traits_name_on_a_type_implementing_both`, `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 2 red: `a_choice_aimed_at_another_packages_contract_is_rejected`, `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | 0 | 0 |
| Pass the template's name where `exercise_args` owes its module | 2 red: `each_helper_reads_its_own_traits_name_on_a_type_implementing_both`, `exercise_args_passes_the_templates_key_beside_the_choices_own_name` | 2 red: `a_choice_aimed_at_another_packages_contract_is_rejected`, `a_client_builds_an_exercise_command_from_the_choice_type` | 0 | 0 | 0 |

**Four crates reach this table by a doc mention rather than a helper call.** `altcanton-model`'s
`fieldmap.rs` names `create_args` in rustdoc. `altcanton-participant`'s `tests/submission.rs` and
`altcanton-proto`'s `tests/participant_wire.rs` name `exercise_args` in comments. Their zeros are
honest, because the recipe measured them. The recipe's grep cannot tell a mention from a call.
`demo_layer3.rs` is the one real caller, and it is an example, so it never reaches this table.
