# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

**Every `§N` in this repo names the design spec**,
`docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`, which runs `## 1.`
to `## 20.`. **`Task N` names a plan.** Plans carry no §-numbered sections.

## The branch in flight: `fix/pin-verdict-before-notice`

**This section records the current piece of work.** Everything below it records PR #116, which
merged to `main` at `e40baf1`. That record still holds, and the sabotage table is still the one
to read.

**The branch adds one test and changes no behaviour.** It closes #120. Nothing pinned the order
of `run.rs`'s two passes over a settled batch. The mediator sends the addressed verdicts and the
broadcast settlement notice together. A notice handled first drops the `Pending` the verdict
beside it is about to read, and the node then writes nothing.

- `40a00c5` — `a_notice_before_its_verdict_in_one_batch_still_applies`, in
  `crates/altcanton-participant/tests/apply_loop.rs`. `start_sequencer` splits into an inner that
  can leave `mediator::run` unspawned.
- `55db4e2` — a `/code-review high` finding. The test asserts that every view of the confirmation
  response approved, before it builds the verdict that credits them.
- `ea6fc35` — a second `/code-review high` finding, over the commit above. The test now selects
  over the mediator inbox and the submission's own handle, so a failed submission reports its
  `Status` rather than a timeout blaming the response.

**`submit_addressed_verdict` always pushes the notice last, so the real mediator cannot produce
this order.** The test plays the mediator itself. It reads the participant's confirmation response
off its own inbox, builds the approving verdict that response earns, and submits the batch notice
first. `addressed_to` preserves a batch's order per subscriber, which is what makes that the order
`p1` reads.

### Measured at `ea6fc35`

**Every number below was retaken at `ea6fc35`**, the last commit that changes code. An earlier set
was taken at `40a00c5` and two review passes changed the test after it.

- **The test fails with the two passes collapsed into one.** The request answers `Skipped` where
  `Applied` is required, over a graph holding nothing. It passes in 7.90 s with `run.rs` restored
  byte-identical.
- **Both of the test's own panic arms fire.** Swapping the command for one the submission service
  refuses makes the select's handle arm name `InvalidArgument` and `_lock`. Without that probe the
  arm is unreachable in a passing run, and an unreachable arm proves nothing.
- **The `altcanton-participant` group reads 89 tests**, single-threaded, exit 0. That is one more
  than the 88 this file records for `e40baf1`, and
  `grep 'test result' | grep -v '0 filtered out'` came back empty. **The other five groups did not
  run**, and the suite total below is therefore unremeasured. This branch changes no library or
  binary source: its diff against `e40baf1` touches this file and `apply_loop.rs` alone.
- **`just lint` exits 0 at the same seven pre-existing warning locations.** None is in a file this
  branch touches.
- **The sabotage table is unchanged, and `just sabotage` did not run.** The branch's diff against
  `e40baf1` names neither `create_args` nor `exercise_args`, in a call or in a comment, so the
  recipe's grep finds nothing new. Measured by grepping that diff, which returned zero matches.
- **PR #122 is open**, and it closes #120. Two `/code-review high` passes ran over it. The first
  read `40a00c5` and the second read `55db4e2`, the commit written to fix the first.

## What this session did

**It executed the #105 plan in full: six tasks, six commits, and the mediator's verdict is now
addressed and narrowed.** Six commits over the seven the design and plan already carried, this
rewrite included, on `feature/verdict-privacy-design`, over `main` at `dfd4273`.

- `3e922bb` — Task 1. `Verdict` carries `reject_view_hash`, the view whose rejecting answer settled
  it. One new wire field, `optional bytes reject_view_hash = 5`.
- `7ad3c62` — Task 2. `Aggregator::start` takes the mediator's `Topology` and builds
  `recipients`: per participant, every view hash it received.
- `7766cc1` — Task 3. `settle_finished` sends one envelope per recipient in one sequenced batch,
  each carrying a `Verdict` that `narrow` cut to that recipient's views.
- `fd81733` — Task 4. `crates/altcanton-sync/tests/verdict_audit.rs`, which runs §11's audit over
  the body the mediator actually addressed.
- `a847971` — Task 5. Check 2 skips a held view the verdict never credits, warns, and drops the
  top holding it.
- Task 6 is this rewrite, plus the `CHANGELOG.md` entry.

## Current measured state

Each number names the day it was taken.

- **The branch is `feature/verdict-privacy-design`, thirteen commits over `main` at `dfd4273`**,
  this rewrite included, and it has no pull request. **Every measurement below was taken at
  `a565529`**, the last commit that changes code. The working tree was clean throughout.
  Measured 2026-09-09.
- **The suite reads 662 tests in six groups: 514, 88, 18, 28, 6 and 8.** The baseline was 640
  (497, 83, 18, 28, 6, 8) at `dfd4273`, so this work adds **22**: two in `altcanton-proto`,
  fifteen in `altcanton-sync`, five in `altcanton-participant`. **All six were measured at
  `1fb9196`**, each as its own command with `docker rm -f` between the Docker ones, and every
  group's `grep 'test result' | grep -v '0 filtered out'` came back empty, so no child test binary
  inflated the sum.
- **`just sabotage` reproduced the table below byte-identical at `a565529`**, in a 42-minute run
  that left the tree clean, at `1fb9196`. Nothing this work adds calls `create_args` or `exercise_args`.
- **`just lint` exits 0 at the same seven pre-existing warning locations**, none of them in a
  crate this work touched: `altcanton-execution/tests/conformance.rs:110`,
  `altcanton-view/src/pipeline.rs:61` and `:508`,
  `altcanton-view/tests/e2e_multi_participant.rs:73`, `altcanton-ledger/src/lib.rs:28`, and
  `altcanton-ledger/examples/demo.rs:5` and `:7`.
  `cargo clippy -p altcanton-sync -- -D warnings` exits 0. Both measured at `1fb9196`.
- **The demo runs end to end, and it measures the change.** Five transactions, five mediator
  verdicts — four approving and the fifth rejecting — with recipient counts 2, 1, 2, 2 and 2.
  **alice's node read five verdicts and bob's read four.** Bob is no recipient of the alice-only
  transaction, and under the old broadcast he read that one too. No node logged an omitted view.
  The demo's rebuild left the six `.wasm` fixtures byte-identical here, so nothing needed
  restoring. **Re-run at `a565529` after the settlement notice landed, with the same shape** —
  alice's node read five verdicts and applied four, bob's read four and applied three, and no node
  logged an unaddressed release. That is the only end-to-end evidence that a notice does not
  pre-empt the verdict beside it in the same batch. Measured 2026-09-09.
- **36 issues are open**, measured 2026-09-09. #105 is closed by this work and is still open on
  GitHub: closing it is the next action.

## Open decisions

**None.** The design's three pilot decisions of 2026-09-08 are all implemented: the verdict is
addressed with one body per recipient; a participant-authored reject detail is gated on
`Verdict.reject_view_hash`; and check 2 skips a held view the verdict does not mention.

## What the plan got wrong, and what changed because of it

The plan was verified by five fresh-context lenses and still carried three defects that only
running it exposed. Each is worth remembering, because none of them is a typo.

- **Task 4's test asserted Task 5's signature, so its own commit could not compile.** The plan's
  execution note said "Task 4 must land first" while Task 4's code read
  `assert_eq!(audit_verdict(...), Ok(Vec::new()))` — a shape Task 5 creates. Task 4 landed
  asserting `Ok(())`, and Task 5 widened the line with its other call sites. **A plan that orders
  two tasks by a signature must say which task the assertion compiles against.**
- **Task 5's fixture dropped a view the node had also answered for, so check 3 rejected it.**
  Design section 5's scenario is a view the node *holds and never answers for* — the skew sends it
  carol's views while it hosts alice alone. The plan's fixture used `answered(&views, &["alice",
  "bob"])`, which answers for every view it holds. The test now hosts alice alone and picks a
  `confirming_by_view` key absent from `sent`. **Ask which views a fixture answers for, not only
  which it holds.**
- **The exception swallowed an existing check-2 test outright, with no sabotage needed.**
  `a_verdict_omitting_a_confirming_party_of_a_held_view_is_rejected` drops alice's entry for a view
  whose only confirming party is alice, so after Task 5 the verdict credits that view nowhere and
  check 2 skips it. The plan predicted this class — "if the second no longer fails under that
  sabotage, the exception has swallowed the check" — but expected it under a sabotage rather than
  outright. That test now pushes a decoy entry so the view stays credited, and deleting check 2's
  inner loop still turns it red. **An omitted party and an omitted view are the same shape whenever
  a view has one confirming party.**

One thing the plan left to the implementer, and it needed a type. Task 5 says "every top holding an
omitted view is dropped from `passed`", and `Pending::passed` was a `Vec<Action>` with no record of
which views a top covered. It is now `Vec<PassedTop>`, where a `PassedTop` carries the top's view
hashes beside its reassembled subtree.

## Loose ends

- **#105 is not closed on GitHub yet.** The work that closes it is committed; closing the issue is
  the pilot's to call. **#106 already carries its comment**, posted 2026-09-08 in the design
  session, so nothing is owed there.
- **PR #116 is open**, and #105 is closed against it. `main` protection is local-only here, so a PR
  buys review rather than enforcement.
- **A `/code-review high --fix` pass raised four findings on 2026-09-09, and the pilot took three
  decisions.** Its one applied fix — audit check 3 skipping a view check 2 omitted — was
  **reverted**: its justification was measured false, because the subscribe guard means a party-map
  skew cannot leave a view both uncredited and answered for, so the only cause is a mediator
  dropping a view it should have credited and §18.4 item 4 is what catches that. The asymmetry is
  now written at check 3 and in design section 5, and
  `a_verdict_dropping_every_entry_for_an_answered_view_is_rejected` pins it — the review's revert
  left that path with no test, and the pre-existing own-answer test does not reach it, which was
  measured by sabotage. The other three findings are filed as **#117**
  (an unplaceable plain informee leaves a `Pending` no verdict settles), **#118** (a dropped top is
  reported to the client as `Applied`) and **#119** (the unplaceable-informee warning is unbounded
  on submitter-authored data).
- **#117 is measured, confirmed and fixed, and it was the one thing standing between this branch
  and a merge.** A participant that receives a view envelope the mediator's map does not place it
  for records a `Pending` **and locks every consumed contract its store holds** —
  `consumed_and_held` reads the store, not the hosted parties. `on_verdict` was the only caller of
  `LockRegistry::release`, which has no expiry, so that contract was dead on that node for the
  process's life. `main` cannot reach this, because the verdict broadcast there; **this branch
  introduced it.** The fix is a `SettlementNotice` broadcast in the same batch as the addressed
  verdicts, carrying the root and nothing else.
  `a_settlement_notice_frees_a_lock_the_mediator_addressed_no_verdict_for` measures the whole path,
  with a control proving the `Conflict` came from the lock rather than from check 4.
  **`run.rs` handles every verdict in a batch before any notice**, because a notice taken first
  would drop the `Pending` the verdict beside it is about to read.
- **A fourth `/code-review high --fix` pass on 2026-09-10 bounded the mediator's warning and
  corrected four stale claims, four of them mine.** `recipient_views` wrote one WARN per unhosted
  informee over a submitter-authored tree, so a sender chose how many lines the mediator wrote and
  the synchronous stderr writer stalled the process hosting the sequencer. One warning per tree
  now, with counts and no party named: that closes **#119**, at the cost of the per-view diagnosis
  the issue named as the trade. It also fixed a `CHANGELOG` bullet that declared the notice as two
  fields and then listed four, a reject detail pairing the network's code with a sentence about
  local addressing, a `two_phase.rs` docstring still saying §7.1 broadcasts every verdict, and the
  design's accept list still claiming no contract lock — which the same document had already
  retracted and #117 had measured. `a_notice_after_its_verdict_changes_nothing` pins the invariant
  the two-pass ordering rests on; **it does not pin the order itself**, which needs a Docker-backed
  test — that is **#120**. **#121** carries the tolerated-input gap at verdict time.
- **A third `/code-review high` pass on 2026-09-10 found two client-visible defects, both in code
  this branch added, and both are fixed.** The settlement notice released the lock and warned but
  reported no outcome; `wait_for_outcome` loops with no timeout, so a submitting node the mediator
  addressed no verdict blocked its `SubmitCommands` RPC for ever. **A node's `--parties` is proved
  at subscribe time and its `--party-map` is not**, so a node can address itself views for parties
  it does not host and reach that state with no malice. The notice now carries `approve` and §7.2's
  `reason_code`, and the node reports `Rejected` under that code or `Skipped` on an approve — never
  `Applied`, because it wrote nothing. **Carrying the code is one step past what the pilot chose**,
  and it is what makes `Rejected` truthful: the alternative was inventing a code the node does not
  know. The second defect is #118, fixed rather than deferred: a top dropped because the verdict
  credited none of its views did not reach `apply_views`' `discarded` count, so a node that wrote a
  strictly partial projection reported `Applied` to its client. That pass's third finding is #119,
  still open.
- **A second `/code-review high` pass on 2026-09-09 found a defect this work introduced, and it is
  fixed here.** `collect_addressed` and `collect_subtree` recursed over a submitter-authored tree.
  Measured: `check_tree` **accepts** a chain of 20 000 views — every hash valid, every view
  answerable — and `Aggregator::start` then died with `fatal runtime error: stack overflow,
  aborting`. The synchronizer hosts the sequencer, so one message took the network down. Both walks
  are iterative now, and `crates/altcanton-sync/tests/mediator_depth.rs` pins it at depth 50 000;
  restoring either recursion aborts that test binary with SIGABRT. That pass also corrected #117:
  **the claim that such a participant holds no contract lock is retracted**, because
  `consumed_and_held` keeps a consumed contract on *store* presence alone, with no reference to
  hosted parties. Nothing has measured whether the lock strands, and #117 carries that as its first
  task. Its two other findings are the already-filed #118 and #119; two small ones are fixed here —
  the `rejected` warning now logs its reason code, which the narrowing made necessary, and check
  1's doc comment records that it reads this recipient's own views alone.
- **`altcanton-view`'s `a_rejection_names_the_gate_that_fired` is flaky.** Nobody has established
  the cause. It passed in group 4 on 2026-09-09. Do not manufacture a fix for it.
- **Five test files hold near-identical `start_participant` helpers.** Issue #59 predates this work.
- **The 3d B2 session's four loose ends are all filed and still open**: #112, #113, #114 and #115.
  Read the issues rather than a copy of them here.

## What not to relearn

**A settled verdict and a `check_tree` rejection take different paths on purpose.**
`submit_addressed_verdict` sends one envelope per recipient; `submit_verdict` still broadcasts, and
`handle_payload`'s `check_tree` arm is its only caller. That verdict's recipients would be an
informee list the submitter authored and `check_tree` refused, so there is nobody honest to address
it to. `a_malformed_tree_verdict_reaches_a_participant_hosting_nobody` is what pins that, and it
subscribes as `p3` precisely because the two tests that read such a verdict before both subscribed
and submitted as `p1`.

**The recipient map is a second implementation of §6.5's selection, and one test is the whole
disposition.** `envelope_for` takes `&[View]` and the mediator holds an `InformeeTree`, so they
cannot share a function. A mediator selecting fewer views drops counted entries §11's check 2
requires, and **every transaction then rejects with `verdict_evidence`**.
`the_mediators_recipient_map_is_the_submitters_own_addressing` asserts the two hash sets are equal
in both directions, and `verdict_audit.rs` asserts the consequence.

**A test that asserts an absence needs a positive control, and the plan was right to refuse the
sabotage it first asked for.** `a_tree_addressed_past_the_mediator_stalls_rather_than_rejecting`
submits its tree to `"not-the-mediator"`, so no aggregation starts and **no verdict exists on any
path** — addressing versus broadcasting changes nothing it can observe. Re-pointing its watcher
from `"watcher"` to `"p1"` was still necessary, because a bystander now sees no verdict either way.
The control resubmits the same tree to the mediator and reads the verdict that follows.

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
