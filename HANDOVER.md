# Handover — alt-canton, 2026-08-21 (§14 items 4 and 5 done)

This branch is `feature/cross-package-authoring`, branched from `5f5fb77`. It implements §14
items 4 and 5 of the dispatch-codegen spec. The two prerequisites the pilot ordered before it landed
first, as PRs #31 and #32.

**Read the "Decisions taken while the pilot slept" section.** This sub-project ran autonomously after
the plan was verified, and every judgment call is listed there for you to overrule.

**It was then reviewed four times, and every round found something.** Round 1 found that the marker
change had silently broken guard 1. Round 2 found two defects that round 1's own fixes introduced —
a doc quoting a message the fix had replaced, and a doc naming three failure modes of which two were
not failures. Round 3 found no correctness bugs. Round 4 found that a claim repeated in four places
was false: the guards stop a crate declaring a *different* package, and nothing stops one declaring
the *same* package. Round 6 found no correctness bug, only seven documents contradicting each other or the tree. Round 7
found the sibling of round 1's and round 4's holes: `ListedIn` is writable by hand, so guard 4 could be
satisfied without listing anything, and **guard 1b** now asks whether every listed choice's
template has a row in `templates:`. Round 8 tightened it from a module comparison; round 9 showed the
remaining hole needs a hand-written marker and cannot be closed by any guard (issue #38). **Round 5 found the one that mattered most**: the flagship example built a
transaction Layer 1 rejects. `Transfer` created a token signed by its recipient, who authorizes
nothing at that point in the tree, so `validate` returned
`Unauthorized("create signatories: PartyId(\"bob\") not authorized")`. Four rounds had passed over it,
because every cross-package test asserted the shape of the tree and none ran `validate`.

**That is the lesson worth carrying.** A test that checks what the interpreter produced does not check
that the ledger would accept it. `crates/altcanton-execution/tests/validation.rs` had the pattern all
along and the new suite did not use it. Both directions now call `validate`.

**Re-reviewing after fixing is what caught rounds 2, 4 and 5**, and rounds 1 and 4 are the same shape
— the marker change removed an accidental protection, and the first fix closed only half of it.

## Where the project is

Layers 1 and 2 merged. Layer 3 sub-projects 3a (PR #13) and 3b (PR #17) merged. The guest-dispatch
work is now five sub-projects deep: codegen (PR #20), typed `CodeRef` (PR #22), the derived-name
surface (PR #26), the error channel (PR #29), and this one.

Three small pull requests landed tonight before it, in this order:

| PR | Merge | What |
|---|---|---|
| #31 | `07ae308` | Pin the toolchain to `1.97.1` and declare the wasm target |
| #32 | `06cbb80` | Make every `guest!` rejection a test, via `trybuild` |
| #33 | `5f5fb77` | Give the Layer 3 guide Cypher one source |

Together they closed issue #23. `main` sits at `5f5fb77`.

## What this sub-project built

**A package can now name another package's Rust types**, so an author can create and exercise across
a package boundary. §7.1 of the codegen spec claimed the host already routes per package, and nothing
tested it.

Four things changed.

1. **The imported package splits into two crates.** `example-contracts/token-lib` is a plain library
   holding the `token` package's `Token` and `Transfer`. `example-contracts/token` is the component
   that serves them and defines nothing. The split is forced, not chosen: a guest declaring
   `crate-type = ["cdylib", "rlib"]` does produce an rlib, and a second guest depending on it fails at
   link with fourteen duplicate WIT export symbols.
2. **`guest!`'s marker gained a type parameter.** `impl Listed for Token` in a crate that merely
   imports `Token` names a foreign trait and a foreign type, which the orphan rule rejects with
   `E0117`. The expansion now declares a local `AltcantonGuest` and writes
   `impl ListedIn<AltcantonGuest> for Token`. Guard 4 keeps checking type identity and starts working
   across crates. `Listed` is deleted.
   **Guard 1 had to be rewritten with it.** It compared each listed template against the *first*
   listed one, so the first was never checked — and the orphan rule had been covering that gap by
   accident. Removing the accident opened a hole: a crate could list only a foreign template and
   compile clean. Guard 1 now compares every listed template against `crate::__ALTCANTON_MODULE`,
   which states the rule instead of inheriting it. **Every crate invoking `guest!` therefore declares
   `module!`, including one whose templates all come from a library crate.** Review of PR #35 found
   this; `tests/ui/guard1_foreign_module_listed_first.rs` pins it.
3. **`example-contracts/market` crosses in both directions.** `Mint` creates a `Token`, and `Resell`
   exercises `Transfer` on one. `crates/altcanton-execution/tests/cross_package.rs` asserts the shape
   of both trees.
4. **A client builds commands from the same types** (§14 item 5). `Command::create` and
   `Command::exercise` derive the code ref and the choice name from the Rust type, so a submitter
   never writes them beside an untyped `serde_json::Value`.

## Verified state of this branch

Measure the suite in five groups, never one command.

| Group | This branch | `main` at `5f5fb77` |
|---|---|---|
| non-Docker workspace | **205 passed, 0 failed, 2 ignored** | 198, 0, 2 |
| `altcanton-store` | 13 passed | 13 |
| `altcanton-view` | 14 passed | 14 |
| `altcanton-ledger` | 6 passed | 6 |
| `just test-contracts` | **7 passed** | 4 |
| `cargo clippy --workspace --all-targets` | 0 errors, 7 warnings | the same 7 |

`just demo-layer3-up` ran and passed, against two fresh databases. Alice witnessed 4 of 5
transactions and bob 3 of 5, bob holds no `Private`, and both rejected `seq=4` naming the same
archived contract. `git status` was empty afterwards.

**The workspace group gains exactly seven**, all from `cross_package.rs`: two for item 4, two for
item 5, and three the two review rounds added — the defining package running the precondition, a call
into an unregistered package, and one module registered twice. The three new example crates sit outside the workspace, and every `trybuild`
case shares one `#[test]`, so neither moves a count.

## Decisions taken while the pilot slept

The pilot authorised autonomous execution and asked for §14 items 4 and 5. Everything below is a call
made without them, and every one is cheap to reverse.

1. **The plan was verified against the code first, and four defects were found and fixed rather than
   followed.** Its line references to `docs/contract-language.md` had shifted by PRs #32 and #33; a
   fourth line naming `Listed` had appeared that the plan and spec both said was three; the expected
   test-count arithmetic assumed each `trybuild` case is its own `#[test]` when all share one; and the
   baseline table was two merges stale.
2. **The new ui cases use the shared `#[path]` stand-in**, not the inline copy the plan's text asks
   for. That follows the pilot's own choice in PR #32 and keeps one mirror of `wit/contract.wit`.
3. **The foreign-`Tpl` gap was closed with a test, not the plan's fallback.** The plan expected a
   two-crate `trybuild` fixture to be needed and pre-authorised recording the error and filing an
   issue instead. Neither was needed: a hand-written `impl Template` declares `MODULE` directly, so a
   single-file case expresses it. See `guard4_choice_on_a_foreign_template.rs`.
4. **`market`'s test asserts one thing the plan did not ask for**: that `Token::MODULE` reads `token`
   from inside `market`. That is the fact the whole pattern rests on.
5. **The spike worktree was not deleted**, though Task 5 says to. It is irreversible and buys nothing
   tonight. `.claude/worktrees/spike+cross-package` is still there; delete it when you are satisfied
   the plan and spec travelled intact.
6. **§14 item 5 put its helper in `altcanton-execution`, not in `altcanton-contract` where the spec
   says.** The spec's placement is impossible without making every guest compile `altcanton-model`
   into wasm. See the next section for the three options and why this one was taken.

## §14 item 5, and the decision taken for it

Item 5 asked for typed client commands. `Command::create` and `Command::exercise` now derive the code
ref and the choice name from the Rust type, so a submitter never writes them beside an untyped
`serde_json::Value`.

Its premise was half stale. §14 says `Command::Create` carries a `String`; sub-project 2 had already
made it a typed `CodeRef`. What remained was the constructor.

**The helper does not go where §14 put it, and that was a judgment call.** §14 says
`altcanton-contract`. That crate does not depend on `altcanton-model`, so it cannot return a
`CodeRef`, and the three ways out are not equal:

| Option | Cost |
|---|---|
| A. Helper returning `(&'static str, &'static str, Value)` | No new edge, but the client still assembles the `CodeRef`, so the command is not really typed |
| B. Add `altcanton-model` to `altcanton-contract` | **Every guest compiles `altcanton-model` into wasm**, `sha2` included. Bigger fixtures, slower builds |
| C. Constructors on `Command` in `altcanton-execution`, which takes `altcanton-contract` | One new edge, host to authoring crate. No wasm cost, because the host is never compiled to wasm |

**C was taken.** B is the one with a real, recurring cost, and A does not deliver what item 5 asks
for. C is additive: `Command`'s variants stay public, so the untyped form still works and reverting
means deleting two functions and one dependency line.

Two tests build commands from `token-lib`'s types, which are the very types the `token` component
compiles. That sharing is what the library crate bought beyond the cross-package path itself.
Swapping `MODULE` and `NAME` inside the constructor fails the create test, naming both.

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
  dev-dependency creates.
- **`cargo clippy --workspace` does not reach the example crates**, because they sit outside the
  workspace. Three unused imports shipped through that gap. `just lint` now runs clippy in each of the
  seven example crates as well, and all seven are clean.
- **The toolchain is pinned** to `1.97.1` in `rust-toolchain.toml`, which also declares the
  `wasm32-wasip1` target. Bump it deliberately, in its own commit.
- **Keep `rust-src` out of the components list.** It changes the emitted `.wasm` bytes, because rustc
  then embeds a local sysroot path instead of the remapped `/rustc/<hash>/` form. Issue #30 carries
  the measurement. A developer who adds it locally silently changes the fixtures they build.
- **`altcanton-contract` is a path dependency of every guest crate.** Editing it changes all six
  `.wasm` fixtures, even for a guest whose own source never changed.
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

- **A test that cannot fail proves nothing, so prove it fails.** Every assertion this branch added was
  proved able to fail, one at a time, with the source restored and checked byte-identical afterwards.
  Guard removal turns exactly its own ui case red. Sabotaging `Mint` to create a `Listing` fails the
  create-direction test **on the code ref while the call still succeeds**, which is why the assertion
  had to be the routing one.
- **Never append a command after the one being measured.** `just build-contracts > log 2>&1; echo
  "EXIT=$?"` reports success whatever the recipe does.
- **An unchanged hash has two causes.** The build produced the same bytes, or the build never ran.
  Read the build log before reading the hash.
- **Conformance cannot detect a changed guest.** It re-runs the same fixture and compares the result
  against itself, so both sides change together.
- **State a measured number with the commit it was measured at.**
- **Verify a plan against the code before executing it.** This one was converged and carefully
  written, and it still carried four defects, all introduced by merges that landed after it.

## Environment quirks on this machine

- **The `dlc-attestor-stack` compose project was deleted by the pilot on 2026-08-21.** While it was
  cycling, the Docker suites failed with `WaitContainer(StartupTimeout)` — not assertion failures.
  Removing it made them pass at default parallelism.
- **The store and view suites start one Neo4j container per test.** Thirteen tests, thirteen
  containers, all booting at once at 80–120% CPU each. That survives an idle machine and fails on a
  busy one. `-- --test-threads=3` is the reliable fallback. This is a latent flake with no issue yet.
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
- **#34** — cross-package contract id derivation was never examined. Filed by this sub-project, and
  linked from the spec's §12.
- **#38** — `module!` is self-declared, so a crate writing `module!("token")` is part of package
  `token` to the compiler and may define choices on its templates. Until this work the orphan rule
  made that impossible; the marker change removes the restriction on purpose, because it is what lets
  a component serve a library crate's templates. The guards enforce consistency within a declaration,
  not authority over a package name. Same root cause as #37.
- **#41** — two components can carry divergent copies of one library crate. Rebuilding only the
  importer is **silent**: serde ignores unknown fields, so the defining component computes party sets
  from a stale payload shape and nothing errors. The split is what creates two copies.
- **#40** — `Command::exercise` drops `C::Tpl`, so nothing ties the target contract to the choice.
  It fails loudly today and stops doing so once two packages declare a choice with one name and
  compatible arguments.
- **#39** — nothing checks that a component lists every template its library crate defines. Add one to
  `token-lib` and forget it in `token`, and everything compiles and stays green.
- **#37** — nothing ties a registered module id to the package its component serves. A swapped path
  or a copy-pasted `module!` starts cleanly and turns a deployment fault into a contract-logic
  rejection. This work closed the two neighbouring cases — a module registered twice, and one not
  registered at all — and this is the third. Closing it needs a WIT export naming a component's
  package, so it is not a small change.
- **#36** — a non-finite `f64` becomes `null` on the way to the ledger, and the failure is reported as
  a precondition fault, blaming the contract author. Found while reviewing this sub-project's typed
  command constructors: two of the three failure modes their documentation named turned out not to
  be failures at all. The coercion predates this work and applies equally to the untyped path.

## Housekeeping

- This work is on `feature/cross-package-authoring`, branched from `5f5fb77`. Delete the branch
  after merging, as every merged branch tonight was.
- `.claude/worktrees/spike+cross-package` still exists. Its plan and spec now live in the tree.

## Artifacts

- **This sub-project:** `docs/superpowers/specs/2026-08-21-altcanton-cross-package-design.md` and
  `docs/superpowers/plans/2026-08-21-altcanton-cross-package.md`. Read the plan with the four
  verification defects above in mind.
- Sub-project 4: `docs/superpowers/specs/2026-08-21-altcanton-error-channel-design.md` and its plan
- Sub-project 3: `docs/superpowers/specs/2026-08-21-altcanton-template-identity-design.md` and its plan
- Sub-project 2: `docs/superpowers/specs/2026-08-20-altcanton-typed-code-ref-design.md` and its plan
- Sub-project 1, whose §14 holds the remaining backlog:
  `docs/superpowers/specs/2026-08-20-altcanton-guest-dispatch-codegen-design.md`
- Contract-author reference: `docs/contract-language.md`
