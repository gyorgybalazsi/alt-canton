# Handover — alt-canton, 2026-08-20

**Next task: sub-project 2 of the guest-dispatch work.** Its five items are specified in
`docs/superpowers/specs/2026-08-20-altcanton-guest-dispatch-codegen-design.md` §14. Start there.
Everything below is context.

The codegen itself is done. PR #20 landed the `guest!` macro, converted `counter`, `iou`, and
`disclosure`, and moved the adversarial rig to `adversarial-guests/`. The section below records why
it mattered and what the brainstorm decided; read it as history, not as an open question.

## Where the project is

Layer 3 sub-project 3b is merged (PR #17, merge commit `7e4c8b5`). Each participant now holds its
own Neo4j store and its own projected sub-DAG of the ledger. No single authoritative graph exists.

PR #19 (`feature/nonempty-party-sets`) closes issue #18. See "PR #19" below for its state.

## Delivered: guest-dispatch codegen (PR #20)

### Why it matters

A contract author today hand-writes a dispatch table in the guest. `docs/contract-language.md` lists
it under Current limitations: "Guest dispatch is hand-written. Deriving it from the type definitions
is future codegen."

The cost is concrete. A guest exports seven functions. Four are keyed per choice
(`exercise_choice`, `controllers`, `choice_observers`, `consuming`) and three per template
(`signatories`, `observers`, `precond`). So a new choice needs four arms and a new template needs
three. Look at `adversarial-guests/probes/src/lib.rs` for the shape, now the only hand-written table
left.

Three of the four per-choice exports fall through to a silent default: `controllers` and
`choice_observers` to `vec![]`, `consuming` to `false`. Only `exercise_choice` rejects loudly. So the
arm nobody forgets is the loud one, and the arms whose absence is invisible are the rest.

That fault was real, not hypothetical. `example-contracts/iou/src/lib.rs` hardcoded its `observers`
export to `vec![]` instead of delegating. It was correct only by luck, because `Iou` declares no
observer. Commit `79ec608` fixed it.

### What PR #19 already did about it

PR #19 removed the *consequence*, not the *cause*. An empty required-authorizer set is now
unrepresentable, so a forgotten `controllers` arm rejects the transaction instead of committing an
exercise with no actor. `adversarial-guests/probes/src/lib.rs` carries a `Mute` choice that reproduces
the omission deliberately, and `crates/altcanton-execution/tests/error_kinds.rs` asserts the
rejection.

Codegen would remove the cause. The two are complementary, and #19's safety net does not depend on
codegen ever landing.

### What conformance cannot do here, and why it matters to the design

Conformance re-runs the same Wasm through the same dispatch table, deterministically. It reproduces
the identical wrong answer, so the recorded transaction matches. Conformance detects a lying
submitter, not a mis-wired guest. Do not expect it to cover this class.

### What the brainstorm decided

A `macro_rules!` macro named `guest!`, not a proc-macro or a build script. One invocation lists the
templates and the choices, and `Choice::Tpl` supplies each pairing. `probes` keeps its hand-written
table, because `Mute` and `Naughty` are inexpressible under codegen by design. The typed `CodeRef`
and the export error channel were deferred to sub-project 2, so that an ABI change would touch the
macro rather than four guest crates.

The questions it answered, kept for the reasoning

1. **Proc-macro or build script?** A derive over the `Template` and `Choice` impls, or a
   `build.rs` that generates the `impl Guest` block. The guest crates are standalone and excluded
   from the workspace, with `[package.metadata.component]` pointing at the shared WIT.
2. **What registers a template or choice with the macro?** An attribute on each impl, a single
   `contract!` macro listing them, or inventory-style collection.
3. **Does the generated table keep the silent defaults?** Deriving from the type definitions means
   the arms cannot be forgotten. Whether an unknown template should then reject loudly is a separate
   choice.
4. **Blast radius.** Four guest crates exist: `counter`, `iou`, `probes`, `disclosure`. Two contain
   adversarial arms on purpose. `probes` has a `Naughty` arm that bypasses the trait to cause an
   effect from a pure export. It also has a `Silent` template whose `signatories` returns nothing.
   Codegen must not make those inexpressible. Otherwise the determinism and purity tests lose their
   subjects.

Question 4 is the one most likely to be missed. Check `probes` before choosing a mechanism.

### Alternative worth weighing

The deferred boundary-encoding decision (see below) also touches guest authoring. Ask whether
codegen and a typed payload ABI should be designed together or kept apart. `docs/contract-language.md`
section "The boundary: a typed ABI carrying an opaque payload" holds that analysis.

## PR #19 — state and what it established

Branch `feature/nonempty-party-sets`, base `main`, closes #18.

A contract with no signatory used to be constructible, and it then vanished. It passed authorization
vacuously and drew no informee, so no participant stored it. The union of the projections lost it.
Layer 3 claims that union *is* the ledger.

`Create.signatories`, `Exercise.actors`, and `Fetch.actors` now hold
`altcanton_model::NonEmpty<PartyId>`.

**The design's central claim held.** `crates/altcanton-validation/src/partial.rs` is byte-identical
to `7e4c8b5`, and so are `require_subset`, `check_authorization`, and `authorize`. Roughly sixty
construction sites moved to a stronger type and neither duplicated implementation of the
authorization rule changed a byte. Two implementations of one rule existed because a runtime guard
would have needed writing twice; a type needed writing once.

**The invariant is narrow, and this matters.** A transaction's own required-authorizer sets are
non-empty. Party sets read back from a store are not, because `ContractStatus::Unknown` exists for a
contract a participant has never witnessed. `ContractInfo.signatories` therefore stays
`Vec<PartyId>`. Every action draws at least one informee from itself, never from the store. Two tests
in `crates/altcanton-validation/tests/partial_view.rs` pin that against a store answering `Unknown`.

Verified: `cargo test --workspace -- --test-threads=1` = 182 passed, 0 failed at `111c9e4`, which is
the 163 pre-branch baseline plus 19 new tests exactly. `cargo clippy --all-targets` gains no
warnings. Docker must be running for the Neo4j-backed suites.

## Open decisions that outlive this PR

**The boundary payload encoding.** Contract arguments cross the WIT boundary as JSON. The canonical
form and the Layer 3 wire format are both the field map instead. `docs/contract-language.md` records
the blast radius and names the trigger: **a new payload read path**. Such a path would inherit the
exact-JSON round-trip obligation. Only a handful of functions interpret a payload, so deferring
stays cheap until then.

**Layer 3's next sub-project.** 3c has no defined content. 3b absorbed its original scope, which was
consistency-driven first-sequenced-wins. The 3b spec records two futures for 3c. It collapses into 3d
(confirmation protocol plus mediator), or it is re-tasked to the submission path. Picking "3c" as a task
means first deciding what it is.

## Repo facts worth knowing before you touch anything

- **No CI exists.** No `.github/workflows`. Branch protection is unavailable on this private
  free-plan repo, and `gh pr checks` reports nothing. Every quality claim rests on local runs.
- **PR review bots are unavailable.** Requesting `copilot-pull-request-reviewer[bot]` on #19 did not
  register.
- `cargo fmt --check` fails on 422 diffs across the workspace. That is pre-existing compact style,
  not drift. Do not "fix" it.
- Pre-existing clippy warnings live in `altcanton-view`, `altcanton-ledger`, and the
  `altcanton-execution` tests. Flag only new ones.
- Guest crates are standalone, outside the workspace. Rebuild a fixture with
  `cd example-contracts/<name> && cargo component build --release` for `counter`, `iou`, and
  `disclosure`, or `cd adversarial-guests/<name>` for `probes`. Then copy the artifact to
  `crates/altcanton-execution/tests/fixtures/<name>.wasm`. Use absolute paths — a persisting shell
  `cd` has cost time here.
- The two long-running Neo4j containers (`altcanton-neo4j-alice`, `-bob`) are from the Layer 3 demo.
  All `docker run` invocations use `--rm` with no volume, so no store survives a container stop.
- The Docker-backed suites are slow: `altcanton-view/tests/pipeline.rs` and
  `altcanton-store/tests/integration.rs` each take about 110 seconds.

## Process lessons from the last session, worth carrying

The plan for #19 went through five verification rounds before execution and still contained defects
that only surfaced under implementation. Across five tasks the *code* drew one Important finding. My
*planning* drew five corrections:

- an over-narrow verification step
- an unanticipated error-precedence change in `proto_to_action`
- a `record_fetch` missing from a file list
- an inflated site count
- a fail-first step that could not fail, because the module was registered two steps later

Two concrete habits earned their keep:

- **Diff a modified pre-existing test before accepting it.** Task 2 repaired two codec fixtures. The
  assertions were unchanged and only an incidental field moved, which is legitimate. Had an
  assertion changed instead, that would have been a masked regression.
- **Prove a new assertion can fail.** The last commit on #19 strengthened a test. I then reverted
  the code briefly, watched the new assertion fail, and restored it. Task 1 never got that step, so
  its ten tests remain unproven as *able* to fail.

Two subagent seats went idle without reporting — one haiku, one opus. Sonnet seats reported reliably
every time. If a seat goes quiet twice, re-dispatch rather than chase.

## Artifacts

- Spec: `docs/superpowers/specs/2026-08-19-altcanton-nonempty-party-sets-design.md`
- Plan: `docs/superpowers/plans/2026-08-19-altcanton-nonempty-party-sets.md`
- Execution ledger, every ruling recorded:
  `.superpowers/sdd/2026-08-19-altcanton-nonempty-party-sets/progress.md`
- Contract-author reference: `docs/contract-language.md`
- Graph queries and the Layer 3 demo walkthrough: `docs/demo-cypher.md`
- Theory, including the covering argument #19 enforces:
  `docs/theory/ledger-model-foundations.md` section 1
