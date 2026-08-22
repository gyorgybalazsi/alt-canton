# Handover — alt-canton, 2026-08-22 (the `disclosure` split, issue #45)

This branch is `feature/split-disclosure`, branched from `9f04926`, the merge of PR #43. It closes
issue #45: **the typed client helpers now have a non-test caller.**

PR #43 added `altcanton_contract::create_args` and `exercise_args` so a submitter never writes a code
ref or a choice name as a string. The repo's only in-repo submitter kept writing both by hand, and
could not stop: the helpers take the template and choice *types*, and a client can only name a type
that lives in a plain library crate. `disclosure` was one guest crate.

## What this branch does

1. **`example-contracts/disclosure-lib` is new.** It holds `Shared`, `Private`, `Revealed`,
   `Archive` and `Reveal`, moved unchanged, plus the `module!("disclosure")` declaration and the
   code-ref test that pins what the host registers.
2. **`example-contracts/disclosure` shrinks to a component crate** — `mod bindings`, its own
   `module!`, one `guest!` invocation over the imported types, and a test that it answers for
   templates it does not define. It is the shape `example-contracts/token` already had.
3. **`demo_layer3.rs` builds all five commands from those types.** Five hand-written strings are
   gone: two `CodeRef::new("disclosure", …)` and three `choice: "…".into()`.
4. `altcanton-participant` dev-depends on `altcanton-contract` and `disclosure-lib`. An example is
   compiled by `cargo test`, so a dev-dependency reaches it.

**One `exercise_args(&Archive)` serves both archivals.** The choice's own template never reaches the
command: the host resolves the target's code ref and routes by that. That is why the demo's second,
stale-view archive reuses the first one's parts.

## The evidence that matters

**Every contract id in the demo is unchanged.** Ids are content-addressed from the payload, so
identical ids mean the rewritten commands produce byte-identical payloads:

| Contract | id |
|---|---|
| `Shared` | `4e894b13447621f98a02aad1c8d8c9629cacd3d20800c6ad987670f6d1110c61` |
| `Private` | `5355afb9b6b0…` |
| `Revealed` | `debdc0415b9a…` |

Alice witnessed 4 of 5 transactions and bob 3 of 5, bob holds no `Private`, and both rejected
`seq=4` naming the same archived contract. That is the same reading PR #43 recorded, from a demo
whose commands are now built a different way. **A passing demo says the pipeline ran; identical
content-addressed ids say the inputs were the same.**

## Verified state of this branch

Measure the suite in five groups, never one command. Every row measured at this branch's head.

| Group | This branch | `main` at `9f04926` |
|---|---|---|
| non-Docker workspace | 212 passed, 0 failed, 4 ignored | 212, 0, 4 |
| `altcanton-store` | 13 passed | 13 |
| `altcanton-view` | 14 passed | 14 |
| `altcanton-ledger` | 6 passed | 6 |
| `just test-contracts` | **8 passed** | 7 |
| `just lint` | exit 0, 7 warnings | the same 7 |

**The store suite needs `-- --test-threads=3`.** At default parallelism it has failed 12 of 13 with
`WaitContainer(StartupTimeout)`, which is the container flake the quirks section records.

**`just test-contracts` gains one**, which is `disclosure-lib`'s code-ref test. The workspace count
does not move: the demo is an example, and an example carries no tests.

**Exactly one `.wasm` fixture moved.** `disclosure.wasm` had to — its source changed crates. The
other five were checked byte-identical before and after, so the diff carries no path churn. It was
built in a worktree, so its bytes carry that path; issue #30 covers why that is not a signal.

## What this branch does not do

- **No test guards the demo's use of the helpers**, and `just sabotage` says so: `altcanton-participant`
  now appears in the table with `no test names a helper` in every row. The demo is verified by
  running it, not by a unit test. A test would need `scenario()` to move out of the example and into
  the crate, which is a bigger change than this one.
- **Nothing checks that the demo's types agree with the committed `.wasm` it runs.** Issue #47,
  filed by this branch's review. The hazard predates the split — a hand-written `json!` literal
  drifted from the fixture the same way — but the split changes the *signal*: `cargo check` passing
  now looks like evidence the payload matches the component, and it is not.
- **Issue #39 is untouched.** Nothing checks that a component lists every template its library
  defines, and this split is exactly what makes that forgettable — `disclosure` now has the same
  shape `token` does. Add a template to `disclosure-lib`, forget it in `disclosure`'s `guest!`, and
  everything compiles.
- `counter`, `iou` and `probes` keep their single-crate shape.

## The rule this changed

`docs/contract-language.md` said to split a package when **another package** needs to name its
types. That is incomplete, and `disclosure` is the counter-example: no package imports it, and it
still needs the split, because a **client** names its types. The guide now says both.

## Evidence the tests can fail

**`just sabotage` produces this table. Re-run it whenever you add a test; do not edit a cell.** It
applies each sabotage, prints the failing test names per crate, and restores the file. It refuses to
start when `crates/altcanton-contract/src/lib.rs` has uncommitted changes, because it restores with
`git checkout`. The recipe's header lists the eight ways it could once have reported a `0` it never
measured, all closed and each made to fire before it was trusted.

| Sabotage | `altcanton-contract` | `altcanton-execution` | `altcanton-participant` |
|---|---|---|---|
| Hand `T::NAME`, `T::MODULE` to the constructor in `create_args` | 2 red: `create_args_hands_the_module_and_the_name_to_the_constructor_in_order`, `each_helper_reads_its_own_traits_name_on_a_type_implementing_both` | 1 red: `a_client_builds_a_create_command_from_the_template_type` | no test names a helper |
| Discard `arg` in `exercise_args`, answer `Value::Null` | 2 red: `exercise_args_reads_the_choice_name_and_the_argument_from_the_choice_type`, `exercise_args_returns_the_serialization_error_rather_than_panicking` | 1 red: `a_client_builds_an_exercise_command_from_the_choice_type` | no test names a helper |
| Read `<C as Choice>::Tpl::NAME` in `exercise_args` | 3 red: `each_helper_reads_its_own_traits_name_on_a_type_implementing_both`, `exercise_args_answers_null_for_a_fieldless_choice`, `exercise_args_reads_the_choice_name_and_the_argument_from_the_choice_type` | 1 red: `a_client_builds_an_exercise_command_from_the_choice_type` | no test names a helper |
| Replace `create_args`' `?` with `.unwrap()` | 2 red: `create_args_does_not_call_the_constructor_when_serialization_fails`, `create_args_returns_the_serialization_error_rather_than_panicking` | 0 | no test names a helper |
| Replace `exercise_args`' `?` with `.unwrap()` | 1 red: `exercise_args_returns_the_serialization_error_rather_than_panicking` | 0 | no test names a helper |

**`altcanton-participant` joined the table on this branch**, because `demo_layer3.rs` now calls the
helpers. Its cells read `no test names a helper`, which is the true state: the demo is verified by
running it. The crate set is discovered rather than pinned, so it appeared without the recipe being
edited — that discovery was added in PR #43 for exactly this moment.

The fixture A/B carries its own control, described above.

## Repo facts worth knowing before you touch anything

- **No CI exists.** No `.github/workflows`, and `gh pr checks` reports nothing. Every quality claim
  rests on a local run whose output you paste.
- **A test that asserts the transaction tree does not assert the ledger would accept it.** Run
  `altcanton_validation::validate` over what the interpreter produced, as
  `crates/altcanton-execution/tests/validation.rs` does. The cross-package suite went four review
  rounds asserting shape alone while its flagship example built an unauthorized transaction.
- **The guest example crates pin their own `Cargo.lock`**, so `token-lib` resolves `serde_json`
  1.0.151 standalone while the workspace resolves 1.0.150 for the same crate as a dev-dependency.
  No behavioural difference for these types, but it is real skew across the boundary that
  dev-dependency creates. **`disclosure-lib` now has the same split, and it matters more**: the
  crate on the far side of that skew feeds a runnable artifact, `demo_layer3`, not only a test.
- **`cargo clippy --workspace` does not reach the example crates**, because they sit outside the
  workspace. Three unused imports shipped through that gap. `just lint` now runs clippy in each of the
  eight example crates as well, and all eight are clean.
- **The toolchain is pinned** to `1.97.1` in `rust-toolchain.toml`, which also declares the
  `wasm32-wasip1` target. Bump it deliberately, in its own commit.
- **Keep `rust-src` out of the components list.** It changes the emitted `.wasm` bytes, because rustc
  then embeds a local sysroot path instead of the remapped `/rustc/<hash>/` form. Issue #30 carries
  the measurement. A developer who adds it locally silently changes the fixtures they build.
- **`altcanton-contract` is a path dependency of every guest crate**, so editing it *can* change all
  six `.wasm` fixtures, even for a guest whose own source never changed. It does not always. Adding a
  generic function no guest calls emits nothing into any guest, measured on this branch. Run a
  same-path A/B rather than assuming either way.
- **Never run `cargo clippy --fix` on `altcanton-contract`.** It rewrites `guest!`'s
  `crate::bindings` to `$crate::bindings`, which breaks every guest.
- **A green `cargo test -p altcanton-contract` does not prove the macro compiles in a guest.** The
  `bindings` module it expands against is a hand-written stand-in. Only `just build-contracts` catches
  drift from wit-bindgen's real output.
- **There are now six committed fixtures**, not four. `token.wasm` and `market.wasm` joined them.
- **`guest!`'s rejections are tested.** `crates/altcanton-contract/tests/ui/` holds one case per rejection, several rejections needing more than one, and
  all of them share one `#[test]`, so adding a case moves no count. Regenerate expected output with
  `TRYBUILD=overwrite cargo test -p altcanton-contract --test compile_fail`, and **read the diff**.
- **The Layer 3 guide's Cypher has one source**, `crates/altcanton-participant/examples/guide/*.cypher`.
  The doc quotes it and `tests/guide_queries.rs` fails when the two drift.
- **`cargo fmt --all --check` is not a gate**, and chasing its count is a mistake. Never reformat an
  existing line, and write a new line in the style of the file it joins.

## The measurement discipline that keeps paying

- **A test that cannot fail proves nothing, so prove it fails.** Every assertion PR #35 added was
  proved able to fail, one at a time, with the source restored and checked byte-identical afterwards.
  Guard removal turns exactly its own ui case red. Sabotaging `Mint` to create a `Listing` fails the
  create-direction test **on the code ref while the call still succeeds**, which is why the assertion
  had to be the routing one.
- **A reviewer who shares your premises cannot test them.** Nine self-read rounds on this branch
  polished the description of a gap that a tenth round, run by someone else, closed in one edit.
  Each round checked what the last round changed and never re-asked whether the premise underneath
  was true. **Sixteen outside rounds ran here and all sixteen found something ten self-reads had not**,
  so one outside round is the floor, not the target. Keep asking for them while they keep finding.
- **Do not state an error message you have not seen.** Issue #42 was filed saying a swapped code ref
  gives `Precondition on Token#token failed: unknown template`. Running it gives
  `ExErr::MissingModule("Token")`: the interpreter resolves the module before any guest runs, so no
  precondition executes. The reasoning was plausible and the message was wrong. A throwaway test
  that panics with the real error takes two minutes.
- **A `0` from a measurement script must mean "measured, found nothing", never "did not measure".**
  `just sabotage` could report `0` **six** ways without measuring anything. All six are closed, each
  guard was made to fire before it was trusted, and the recipe's own header lists them.
- **A measurement's output must be deterministic, or every re-run is a false signal.** The same
  recipe printed failing test names in libtest's completion order, which varies under parallelism:
  five runs of one row gave four distinct outputs. It sorts them now. A reader told to diff against
  a committed table cannot use a reading that changes on its own.
- **Do not check a generated artifact against the generator that produced it.** The sabotage table
  was verified by regenerating it and diffing: it matched, and both sides carried the same corrupted
  names. Check a generated artifact against what it claims about the world — here, against the test
  names `cargo test` prints.
- **A comparison needs a control that says it can detect anything.** This branch's fixture A/B
  reported "identical", which is also what a build that never re-ran reports. A one-character change
  to `encode` in the same file moves `counter.wasm`, and that is the reading that makes the A/B mean
  something.
- **Never append a command after the one being measured.** `just build-contracts > log 2>&1; echo
  "EXIT=$?"` reports success whatever the recipe does.
- **An unchanged hash has two causes.** The build produced the same bytes, or the build never ran.
  Read the build log before reading the hash.
- **Conformance cannot detect a changed guest.** It re-runs the same fixture and compares the result
  against itself, so both sides change together.
- **State a measured number with the commit it was measured at.**
- **Verify a plan against the code before executing it.** PR #35's plan was converged and carefully
  written, and it still carried four defects, all introduced by merges that landed after it. This
  branch's own handover note was two documents short. **Grep for every renamed symbol** rather than
  trusting a plan's list of documents.

## Environment quirks on this machine

- **The `dlc-attestor-stack` compose project was deleted by the pilot on 2026-08-21.** While it was
  cycling, the Docker suites failed with `WaitContainer(StartupTimeout)` — not assertion failures.
  Removing it made them pass at default parallelism.
- **The store and view suites start one Neo4j container per test.** Thirteen tests, thirteen
  containers, all booting at once at 80–120% CPU each. That survives an idle machine and fails on a
  busy one. `-- --test-threads=3` is the reliable fallback. This is a latent flake with no issue yet.
  **It fired again on 2026-08-22**, on an idle machine with no other containers running: 12 of 13
  failed with `WaitContainer(StartupTimeout)` and the same command at three threads passed 13. Use
  three threads by default rather than treating the fallback as exceptional.
- **A `cd` inside a `just` recipe can leak into the next shell command.** Use `git -C <path>` or
  absolute paths after running one.
- A stray `crates/altcanton-execution/src/bindings.rs` appears when cargo-component resolves the host
  crate. `.gitignore` names that one path, because every real guest's `src/bindings.rs` is committed.
- `sleep` in a foreground Bash call is blocked. Use `run_in_background`, or an `until` loop.
- The Layer 3 demo leaves two Neo4j containers and a guide server on port 8474 running by design.
  `pkill -f demo_layer3` then `just neo4j-layer3-stop` clears both. Its container names and host ports
  are fixed, so two sessions cannot run it at once.
- **`just demo-layer3` appends to those databases.** `bootstrap()` only creates constraints and never
  clears data, so restart the containers for a clean run.

## Decisions the pilot took, so do not re-open them

- **Do item 4 properly, both directions, with the shared library crate.**
- **Split only the package that gets imported.** `counter`, `iou`, `disclosure` and `probes` keep
  their single-crate shape.
- **Guard 4 stays a type check.** A key check accepts a program where two Rust types share a `MODULE`
  and a `NAME`. `tests/ui/guard4_twin_type.rs` is that program.
- **`trybuild` over a hand-rolled compile-fail harness**, taken after the toolchain was pinned.
- **Pin the toolchain to an exact version**, and keep `rust-toolchain.toml` the complete description
  of the build compiler.

## Open issues

- **#30** — `.wasm` fixtures depend on the absolute build path *and* on the installed rustup component
  set. Six fixtures now, so slightly worse. Not a blocker.
- **#34** — cross-package contract id derivation was never examined. Filed by PR #35, and linked
  from the spec's §12.
- **#38** — `module!` is self-declared, so a crate writing `module!("token")` is part of package
  `token` to the compiler and may define choices on its templates. Until PR #35 the orphan rule
  made that impossible; the marker change removes the restriction on purpose, because it is what lets
  a component serve a library crate's templates. The guards enforce consistency within a declaration,
  not authority over a package name. Same root cause as #37.
- **#41** — two components can carry divergent copies of one library crate. Rebuilding only the
  importer is **silent**: serde ignores unknown fields, so the defining component computes party sets
  from a stale payload shape and nothing errors. The split is what creates two copies.
- **#44** — a client can cross the two parts either helper returns: one template's code ref with
  another's arguments, or one choice's name with another's argument. Filed by this branch, and it is
  what returning a pair costs. It fails hard and names the missing field, but the message blames the
  defining package. Two structurally compatible payloads make it silent.
- **#40** — `exercise_args` drops `C::Tpl`, so nothing ties the target contract to the choice.
  It fails loudly today and stops doing so once two packages declare a choice with one name and
  compatible arguments. The hazard moved from `Command::exercise` with the helper.
- **#39** — nothing checks that a component lists every template its library crate defines. Add one to
  `token-lib` and forget it in `token`, and everything compiles and stays green. **This branch makes
  it twice as reachable**: `disclosure` now has the same split shape, so the same omission is
  possible there, in the package the Layer 3 demo drives.
- **#37** — nothing ties a registered module id to the package its component serves. A swapped path
  or a copy-pasted `module!` starts cleanly and turns a deployment fault into a contract-logic
  rejection. PR #35 closed the two neighbouring cases — a module registered twice, and one not
  registered at all — and this is the third. Closing it needs a WIT export naming a component's
  package, so it is not a small change.
- **#36** — a non-finite `f64` becomes `null` on the way to the ledger, and the failure is reported as
  a precondition fault, blaming the contract author. Found while reviewing PR #35's typed command
  constructors: two of the three failure modes their documentation named turned out not to be
  failures at all. The coercion predates that work and applies equally to the untyped path.

## Housekeeping

- This work is on `feature/split-disclosure`, branched from `9f04926`, in the worktree
  `.claude/worktrees/split-disclosure`. Delete both after merging.
- `.claude/worktrees/item5-helper` is PR #43's worktree and can go too.
- **Another session works in the main checkout.** On 2026-08-22 it held
  `feature/layer3-3c-submission-service`, four commits designing Layer 3 sub-project 3c. Check
  `git branch --show-current` before assuming the checkout is on `main`, and use a worktree.

## Artifacts

- **This branch has no spec and no plan of its own.** Issue #45 is the argument for it, and it
  carries the measurement that the helpers had no non-test caller.
- PR #35: `docs/superpowers/specs/2026-08-21-altcanton-cross-package-design.md` and
  `docs/superpowers/plans/2026-08-21-altcanton-cross-package.md`. §9 of the spec now says both
  internal edges are dev-only.
- Sub-project 4: `docs/superpowers/specs/2026-08-21-altcanton-error-channel-design.md` and its plan
- Sub-project 3: `docs/superpowers/specs/2026-08-21-altcanton-template-identity-design.md` and its plan
- Sub-project 2: `docs/superpowers/specs/2026-08-20-altcanton-typed-code-ref-design.md` and its plan
- Sub-project 1, whose §14 holds the remaining backlog:
  `docs/superpowers/specs/2026-08-20-altcanton-guest-dispatch-codegen-design.md`
- Contract-author reference: `docs/contract-language.md`
