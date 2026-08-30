# Handover — alt-canton

**What this file is.** The state of the last piece of work, plus the sabotage table. It is
rewritten per piece of work, so it goes stale by design. What stays true lives in `CLAUDE.md`:
the commands, the repo's traps, the measurement discipline, and the architecture.

Durable facts do not belong here. They were here, they went stale, and moving them out is why
this file is short.

## Where things stand — 2026-08-30

**3d's second branch is open as PR #70, at `fd596fb` on `feature/3d-mediator-and-verdict`.** Ten
tasks built it. Execution found corrections in nine of them. The plan's "Corrections after execution"
section, in `docs/superpowers/plans/2026-08-30-altcanton-3d-mediator-and-verdict.md`, carries all
eleven. Every task adds library code. **Nothing in a process calls any of it yet.** Branch three
wires it to the sequencer and the participants.

**A whole-branch review ran after the ten tasks, and it earned its seat.** Each task review reads
one task, so none of them could see a seam. The whole-branch review found one correctness defect
and three lesser ones. **`check_tree` accepted an informee tree with zero views**, because the
declared and unclaimed root sets were then both empty and equal, and the root hash over an empty
list verified. `Aggregator` treated an empty wait-set as satisfied. The two together settled an
approve with no confirmations at all. That is the hole §10's answerability check exists to close,
one level up. It is closed now in both places, because nothing enforces the ordering between them.

The other three were a check raising another check's reason code, two unraised codes the documents
had miscounted, and the two unenforced orderings named under "What is next". One fix wave closed
all four.

**A second review pass then ran on the open pull request, and it found no correctness defect.**
It found one behaviour gap and six smaller faults. One commit closes all seven.

**The behaviour gap was a silent vote.** A sender may name one confirming party it hosts and one
it does not. The mediator counted the first and dropped the second with no signal at all. A
stale topology produces exactly that shape. The transaction would then time out with nothing
saying why. `Aggregator::on_response` now reports a partly ignorable entry as well as a wholly
ignorable one. §10 records the rule, and
`a_party_the_sender_does_not_host_is_reported_even_when_the_entry_counts` is its guard.

**Four guards had no test.** `Aggregator::warn` has four arms and only three were driven. A lost
`WrongRoot` warning would have gone unnoticed.
`every_ignored_entry_writes_a_warning_naming_the_mediator` now drives all four arms. Check 6's
store-failure arm and its reassembly-failure arm had no test either. The reassembly arm carries a
comment claiming check 6 rejects rather than panics when a caller reaches it before check 3.
Nothing checked that claim, and a test does now. `hash_with` writes a domain separator with no
length prefix. Two domains therefore stay apart only while no separator is a prefix of another.
Nothing stated that and nothing checked it. **Every new test was sabotaged, and each sabotage
reddened only the test that names it.**

**The other two faults were documentation.** `altcanton-sync`'s crate doc still said "No ledger
logic", which the mediator ends. `mediator.rs` carried a `use` statement in the middle of the
file.

Module by module: `altcanton-model::canon` is the length-prefixed canonical byte writer `ids.rs`
set the convention for, now the one copy every hash in the project goes through.
`altcanton-model::topology` holds `Topology::hosts(party, seq)`, the party-to-participant map,
which ignores its sequence argument today. `altcanton-validation::hash` computes the four field
hashes (core, inputs, informees, anchors) and the view hash built from them, plus the root hash.
The root hash covers the submitters, per the pilot's 2026-08-30 decision recorded in the plan's
Finding 1. `altcanton-validation::spine` is `AncestorStep`, the envelope `envelope_for` builds, and
`check_inclusion`, §9's check 1. `altcanton-validation::checks` is §9's checks 4, 5 and 7, over a
layered store that reads a view's own inputs before the participant's. `altcanton-validation::grounding`
is §9's check 6. It grounds a nested action against an ancestor view the recipient holds in full,
never against a spine step. A step carries only opaque hashes, so nothing in it names a party.
`altcanton-validation::locks`
is the in-flight lock registry and §9's check 8. `altcanton-validation::informee` is §7.2's
informee tree, the blinded projection a mediator receives. `altcanton-validation::reason` is
§7.2's closed reason-code set, one enum both the recipient checks and the mediator key on.
`altcanton-sync::mediator` is the mediator itself: `check_tree`'s shape and answerability checks,
the `Aggregator`'s counting of confirmations into one verdict, its two deadlines, and the verdict
it produces.

**The six-group suite reads 537 passed, at `fd596fb`.** Workspace holds 448, participant 34, store
18, view 23, ledger 6, contracts 8. Two fix waves moved that number. The final-review wave added
`a_tree_with_no_views_is_rejected` and `an_aggregator_with_no_views_never_approves_and_times_out`,
closing the zero-view verdict hole, which took workspace from 442 to 444. The second review pass
added four more — `no_domain_separator_is_a_prefix_of_another`,
`a_store_failure_while_walking_an_ancestor_is_rejected_by_check_six`,
`a_view_that_does_not_reassemble_is_rejected_rather_than_panicking` and
`a_party_the_sender_does_not_host_is_reported_even_when_the_entry_counts` — which takes workspace
to 448 and the total to 537. Every test this branch added lands in the workspace group. The four
Docker groups and `just test-contracts` are unchanged from `main` at `aa76373`. There, the
six-group total was 412, with workspace at 323. The inflated-sum check
(`grep 'test result' <log> | grep -v '0 filtered out'`) came back empty across all six logs.

**`just lint` carries exactly 7 warning locations, unchanged from `aa76373`.** All seven sit in
three crates — `altcanton-ledger`, `altcanton-view` and `altcanton-execution` — and none is this
branch's. `just lint` exits 0 at `fd596fb`.
`cargo clippy -p altcanton-sync --all-targets -- -D warnings` does **not** exit 0. It builds that
crate's tests, which dev-depend on `altcanton-participant`. That crate depends on
`altcanton-ledger` and `altcanton-view`, which pull the same seven locations in.
`cargo clippy -p altcanton-sync -- -D warnings`, without `--all-targets`, does exit 0. That is the
gate `CLAUDE.md` now states.

**`just sabotage` reproduced the table below byte-identical.** No test this branch added calls
`create_args` or `exercise_args`, so no cell moved.

**The demo ran end to end, unchanged.** `just demo-layer3-up` rebuilt the six wasm fixtures as its
second-to-last step, as it always does. `git checkout -- crates/altcanton-execution/tests/fixtures/`
restored them. None is committed. Nothing on this branch touches a binary, so the narration and the
verdict-free outcome match a run before it.

**Finding 3's accept, in full.** §9 states that check 6's cross-view half is "a walk over the steps
a recipient already holds." That is false. A spine step carries only opaque field hashes. Nothing
reads a party's identity out of one. Check 6 grounds a required authorizer against the recipient's
own held ancestor chain instead. §6.5 delivers those enclosing views in full. Check 6 never grounds
against a spine step. **What it concedes.** A required authorizer of a top view's topmost action sometimes needs a
cross-view witness from outside the view. Check 6 accepts, rather than rejects, an authorizer who
is neither a submitter nor a confirmer of any ancestor this participant holds. It does so only
when this participant does not host that authorizer. §18.6 bounds the concession on that last
condition. A hosted authorizer would have its grounding ancestor view delivered here by §6.5. The
view under check would then not be a top view at all. The concession costs nothing extra: this
participant never had a way to ground that authorizer in the first place.
`an_ungrounded_party_this_participant_does_not_host_is_conceded` is the test that pins it, and it is
the concession's only guard.

**Four reason codes nothing raises yet: `payload`, `verdict_evidence`, `view_hash` and
`contract_id`.** All four are declared in `altcanton-validation::reason` and enumerated in its
closed-set test. None is constructed anywhere in this branch. `payload` and `verdict_evidence`
belong to §11's apply path, which branch three builds. `view_hash` and `contract_id` are different:
check 1 (`spine.rs`'s `check_inclusion`) already exists and already fails, but it returns its own
`InclusionError`, which nothing maps into §7.2's set; check 2 (`seeds.rs`'s `check_seeds_and_ids`,
from the previous branch) likewise returns its own `SeedError`, unmapped. **Branch three owes the
mapping**, at the point where a recipient turns a check's failure into a wire rejection: an
`InclusionError` becomes `ReasonCode::ViewHash`, a `SeedError` becomes `ReasonCode::ContractId`.
§7.2 calls a reason code no test proves reachable a bug, so this branch names all four rather than
leaving any silent.

**`Topology::hosts` ignores its sequence argument**, so §10's "as of the request's own sequence"
rule has no behavioural test yet. A real topology ledger, keyed by sequence, arrives with branch
three's wire. `the_aggregator_keeps_the_requests_own_sequence` pins what can be pinned today.
`Aggregator::start` records the sequence it is given. It does not prove the mediator reads
topology correctly as of it.

## What is next

**3d's third branch puts this library on the wire.** It adds `confirmation.proto` and addressed
delivery per §6.5 and §7.1. It builds the two-phase apply loop §12 describes: interpret, wait on a
verdict, then apply or reject. It builds the verdict audit §11 requires. It adds the demo's verdict
narration. It closes issue #56. Privacy on the wire is that branch's to build, not before it.

**Two cross-task orderings are unenforced today, and branch three's pipeline must respect both.**
Neither is a type or a runtime guard; each is only a doc-comment `# Preconditions` note on this
branch. First: check 3 (`check_view_conformance`, reassembly) must run before check 6
(`check_envelope_grounding`), and check 7 (`check_view_informees`) must run before check 6 as well
— check 6 reads a held ancestor's *declared* informees on the assumption check 7 already proved
them equal to the recomputed ones, and it reads the reassembled subtree on the assumption check 3
already proved it reassembles. Second: `check_tree` must run before any `Aggregator::start` —
`Aggregator::start` assumes the tree it is given already passed every one of `check_tree`'s shape
and answerability guards, including the branch's own new empty-tree guard — both new guards were
sabotaged during this fix wave, and each reddened only its own test:
`a_tree_with_no_views_is_rejected` (`mediator_tree.rs`) alone for `check_tree`'s guard, and
`an_aggregator_with_no_views_never_approves_and_times_out` (`mediator_aggregation.rs`) alone for
`Aggregator`'s.
Nothing in the library enforces either ordering; the binary that wires checks 1 through 8 and the
mediator together on branch three is what has to run them in this order.

**Three open items this branch found and did not close.**

- **A view's input contracts are never checked against a recipient's own store.** §9's check 7
  resolves a target through the layered store, which answers from the view's inputs first and
  never consults the store on a hit. So a submitter that declares false signatories for an input
  contract makes every recipient recompute the informee set it wants. §18's third accept says an
  omitted informee is caught when one confirming participant is honest, and for this vector the
  condition does not deliver. **It is not a blocker for 3d**, because §18's second accept already
  concedes that nothing authenticates a confirmation at all. Issue #71 carries it, and §18 now
  states the narrower guarantee.
- **A store failure inside `check_view_conflict` reports as `conflict`.** §7.2's closed reason-code
  set has no row for a store failure. The code is imprecise today: the request did not conflict,
  the store broke. Adding a row is a §7.2 table edit and a design change, left to branch three.
- **§11's verdict audit must expect a participant's own entries after a rejecting entry in the same
  batch to be absent from `counted`.** `Aggregator::on_response` counts the rejecting entry and
  returns, so later entries in the same batch are never used by the aggregation. A participant that
  sent `[reject, approve]` in one batch would otherwise misread the outcome. It would see its
  missing approve as a dropped response, not as a batch the aggregator stopped reading early.

**Four deferred findings the whole-branch review triaged, and cleared to ship.** Each was raised
by a task review and held back for a reviewer who could see the branch whole. None blocks a merge.

- `canon.rs` writes `put_bytes` and `put_code_ref` as three-line blocks where `fieldmap.rs` keeps
  two-statement bodies on one line — inherited from the plan's own template code.
- `put_u32` and `put_str` have transitive coverage only; no test calls either directly.
- §6.3 numbers nine items in a list titled "What a view holds." The ninth — the submitters — sits
  on the envelope, not the view. The header line says so; the list still reads as one list.
- `the_aggregator_keeps_the_requests_own_sequence` cannot fail except by corrupting `start`'s field
  assignment, because `hosts` ignores its sequence argument, per the row above. The behavioural
  test arrives with the topology ledger.

**Three things this branch inherits, still true and still unclosed.**

- **The transaction seed is the master key to the whole seed tree.** Anyone holding it derives
  every node seed. They then confirm a create's contents by guessing them and checking the id.
  `Transaction.seed` (`crates/altcanton-proto/proto/transaction.proto:5`) still travels on the wire.
- **§9's check 2 concedes the outermost view's topmost seed**, because its parent sits in a view
  this participant may never hold. `the_topmost_seed_of_a_view_is_taken_as_given` is the test that
  pins the concession.
- **Issue #56 closes on the third branch and not before.**

**Open issues carry the rest:** #63, #62, #61, #59, #58, #56, #55, #54, #50, #47, #41, #39, #38,
#37, #30, #16. §19 decision 4 puts 3d ahead of #30 and #50.

## Evidence the tests can fail

**Five sabotage readings back the seed tree**, grouping the eight edits PR #65 measured by hand
against that same code. Deleting position or parent from the seed formula reddens 8 tests, including
both byte-format pins. Routing a create through the transaction seed, a fixed child position, or a
sibling-blind counter reddens 6 wiring tests. Ignoring position below the root reddens exactly one,
`a_nested_creates_position_counts_inside_its_body_too`, which is the only test in the suite that
composes depth with a non-zero position. Removing the builder's guard reddens 2 tests, both
dedicated to it. Putting the guard's position back on the parent frame reddens one of those two,
`an_exercise_recorded_after_a_later_frame_opened_panics`. **Task 3 of
`docs/superpowers/plans/2026-08-29-altcanton-node-seed-tree.md` holds the eight rows, each with
its edit and its measured red set.**

**`just sabotage` produces the table below. Re-run it whenever you add a test; do not edit a
cell.** PR #65 added tests to `altcanton-model` and `altcanton-execution`. None of them calls
`create_args` or `exercise_args`. A fresh run reproduced the table below byte-identical, so no
cell moved. The two
`?` sabotages are gone: `leaves()` is total, so neither helper returns a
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
