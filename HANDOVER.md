# Handover — alt-canton, 2026-08-21 (error channel done; next is the cross-package test)

**Next task: §14 items 4 and 5 of the codegen spec.** Item 4 is a cross-package test, proving §7.1
rather than reading it. Item 5 is typed client commands, which needs a shared library crate holding
`Template` and `Choice` impls that a guest and a client both use. Both items need that same crate, so
one pattern serves both. Neither has a spec or a plan.

Item 4 got easier. A mis-routed cross-package call used to return an empty list from four exports.
It now returns a named error, so the test can assert something rather than an absence.

## Where the project is

Layers 1 and 2 merged. Layer 3 sub-projects 3a (PR #13) and 3b (PR #17) merged. No single
authoritative graph exists; each participant holds its own Neo4j store and its own projected sub-DAG.

The guest-dispatch work now has four sub-projects done:

- **1, dispatch codegen (PR #20).** Seven WIT exports come from one `templates:` list and one
  `choices:` list, via `altcanton_contract::guest!`.
- **2, the typed `CodeRef` (PR #22).** A code ref is two fields, not one `#`-joined string.
- **3, the derived-name surface (PR #26).** An author declares the module once per crate and never
  writes a template or choice name. Follow-up #27 closed by PR #28.
- **4, the error channel (this branch).** Five exports gained `result<…, string>`, and all seven now
  share one message convention.

## What sub-project 4 built

Five WIT exports gained an error channel. The four party-list exports return
`result<list<string>, string>`, and `consuming` returns `result<bool, string>`.

**The defect it fixes.** `run_exercise` calls `consuming` first, and that export returned a bare
`bool`. An unknown choice answered `false`, `controllers` returned an empty list, and the host
rejected with `Controllers on counter#Counter returned no parties`. The rejection was correct and it
named the wrong cause. A submitter reaches that path with a typo, because `run_exercise_command`
takes the choice as a `&str`.

**One convention now covers all seven exports.** The host names the export it called and the code ref
it called on. A guest message names only the cause. That changed two existing texts: `precond` no
longer claims `precondition failed` when the template is simply unknown, and `exercise_choice` no
longer passes the guest message through untouched.

```
Consuming on counter#Counter failed: no choice Ghost
Controllers on counter#Counter failed: missing field `other` at line 1 column 17
Precondition on counter#Nope failed: unknown template
Precondition on counter#Counter failed: count must be >= 0
```

**Four helpers stopped swallowing a decode failure.** `tpl_signatories`, `tpl_observers`,
`choice_controllers` and `choice_observers_of` now return `Result<Vec<Party>, String>`. An undecodable
argument used to produce the same misleading rejection as an unknown choice. The create path was
already safe, because `precond` runs first.

**No guest author writes anything new.** `counter`, `iou` and `disclosure` carry no source change at
all. Only their generated bindings moved. That is the payoff sub-project 1 was ordered first to buy.

## Verified state of this branch

Measure the suite in four groups, never one command. A single `cargo test --workspace` flakes on this
machine when another project's containers restart, and testcontainers then fails with
`PortNotExposed`.

| Group | This branch | `main` at `d5f6e65` |
|---|---|---|
| non-Docker workspace | **192 passed, 0 failed, 2 ignored** | 187, 0, 2 |
| `altcanton-store` | 13 passed | 13 |
| `altcanton-view` | 14 passed | 14 |
| `altcanton-ledger` | 6 passed | 6 |
| `just test-contracts` | 4 passed | 4 |
| `cargo clippy --all-targets` | 7 warnings | the same 7 |

The five new tests are one in `altcanton-contract` and four in `error_kinds.rs`.

**`just demo-layer3-up` ran on this branch and passed**, against two fresh databases. Alice witnessed
4 of 5 transactions and Bob 3 of 5. Bob does not hold `Private`, because he never witnessed its
creation. `Revealed` is active in both stores, and Bob's store shows one exercise event pointing at
no contract. Both nodes independently rejected `seq=4` and named the same already-archived contract.
`git status` stayed empty afterwards.

## A correction: the fixtures are reproducible

**Earlier handovers said the committed `.wasm` fixtures are "not reproducible with today's
toolchain". That is wrong.** The build is deterministic, and the **absolute build path** is the
variable.

Measured on 2026-08-21, in two steps. A pristine `git archive` of `d5f6e65`, built outside the repo
with no source change at all, reproduces none of the four committed hashes. A second
`just build-contracts` inside one worktree, with no source change between runs, reproduces its own
output exactly and leaves `git status` empty.

Two consequences:

- Compare a rebuilt fixture only against another build **at the same path**. Comparing against the
  committed bytes from a different checkout proves nothing, and it reads as a behavioural change when
  it is not.
- **Expect all four fixtures to churn on the first rebuild in the main checkout after this branch
  merges**, because these were built in a worktree. That is not a defect.

## Guest crates now build in a worktree

Each guest manifest gained an empty `[workspace]` table. The four guest crates sit outside the
workspace through the root manifest's `exclude` list, whose paths resolve against the real checkout.
A guest inside `.claude/worktrees/<name>/` therefore walked up, found the root manifest, and was
neither a member nor excluded. `cargo component build` failed with `current package believes it's in
a workspace when it's not`.

Before this, **no branch touching a guest could be built in a worktree at all.**

## Decisions the pilot took, so do not re-open them

- **Close the decode gap in the same sub-project** (2026-08-21), rather than filing it. A conceded
  gap gets closed.
- **Carry the guest manifest fix in the same pull request** (2026-08-21), because the work cannot
  build without it.
- **The host names the code ref and the guest message stays bare** (2026-08-21), extended to all
  seven exports rather than only the five new ones.
- The four `guest!` guards stay untested and `trybuild` is declined (PR #22's gate, issue #23).
- An empty module or name may decode from the wire until sub-project 3d (same gate).

## What this branch measured

- **A per-choice export cannot separate two faults.** An unknown template and an unknown choice reach
  the same fall-through, because the dispatch key is a triple. Both answer `no choice <name>`. Only
  the host's code ref prefix tells them apart. This is not a regression.
- **`probes` must keep answering `Ok(vec![])`, never `Err`.** `Mute` has to reach the host as an
  empty party set, because that is the fault `error_kinds.rs` measures. An error there would measure
  the new channel instead, and the test would pass for the wrong reason.
- **The Wasm cost does not track dispatch-arm count.** `counter` grew 1.2 KB, `disclosure` 0.7 KB and
  `iou` 5.8 KB, while `probes` shrank 1.6 KB. `iou` has the fewest arms and grew most. No explanation
  was measured, so none is offered. Do not read a fixture's size as a proxy for anything.

## The measurement discipline that keeps paying

- **Spike the load-bearing mechanism before the spec or plan**, in the shape it will really take. The
  spike for this sub-project found three things §14's one paragraph did not mention: the worktree
  build failure, the doubled code ref, and the decode gap.
- **A test that cannot fail proves nothing, so prove it fails.** Each of the four new host-side
  assertions was proved able to fail. Two ways worked well: revert one host wrapper, or restore the
  previous commit's fixture with the host code byte-identical. The second isolates a guest change
  exactly, and it needs no rebuild.
- **Never append a command after the one being measured.** `just build-contracts > log 2>&1; echo
  "EXIT=$?"` reports success whatever the recipe does. This cost a measurement: a failed fixture
  rebuild reported exit 0, and the unchanged hashes then read as "no behavioural change".
- **An unchanged hash has two causes.** The build produced the same bytes, or the build never ran.
  Read the build log before reading the hash.
- **Check the build finished before reading its output.** Three of four fixture hashes once matched
  the committed ones only because the recipe had not reached them yet.
- **Conformance cannot detect a changed guest.** It re-runs the same fixture and compares the result
  against itself, so both sides change together. Only a test reading the produced transaction covers
  guest behaviour.
- **State a measured number with the commit it was measured at.**

## Environment quirks on this machine

- **The `dlc-attestor-stack` containers are running again**, and `attestor-4` and `attestor-5` are in
  the documented exit-101 crash loop. It is a config bug, not flaky infrastructure: those two mount
  `it/attestor-config.docker.toml`, a pre-Arbitrum-cutover leftover with no `[dibtc_chain]` section.
  **The pilot said not to fix it.** While they loop, testcontainers can fail with `PortNotExposed`.
  Running `altcanton-store`, `altcanton-view` and `altcanton-ledger` as separate, sequential
  `cargo test -p` invocations worked on 2026-08-21 with the loop active.
- **A `cd` inside a `just` recipe leaks into the next shell command.** `just demo-layer3-up` left the
  working directory inside a guest crate, and a following bare `git status` reported "not a git
  repository". Use `git -C <path>` or absolute paths.
- A persisting shell `cd` between tool calls has cost real time generally. Use absolute paths.
- zsh eats `:e` in `git show "$rev:path"` as a history modifier, and it does not word-split an
  unquoted `for x in "a b c"`. Put multi-step shell work in a bash script file.
- A stray `crates/altcanton-execution/src/bindings.rs` appears when cargo-component resolves the host
  crate, which owns the shared WIT. `.gitignore` names that one path. A filename rule will not do:
  every real guest's `src/bindings.rs` is committed.
- `sleep` in a foreground Bash call is blocked. Use `run_in_background`.
- The Layer 3 demo leaves two Neo4j containers and a guide server on port 8474 running by design.
  `pkill -f demo_layer3` then `just neo4j-layer3-stop` clears both. Its container names and host ports
  are fixed, so two sessions cannot run it at once.
- **`just demo-layer3` appends to those databases.** `bootstrap()` only creates constraints and never
  clears data, so restart the containers for a clean run.

## Repo facts worth knowing before you touch anything

- **No CI exists.** No `.github/workflows`, and `gh pr checks` reports nothing. Every quality claim
  rests on a local run whose output you paste.
- **`altcanton-contract` is a path dependency of every guest crate.** Editing it changes all four
  `.wasm` fixtures, even for a guest whose own source never changed.
- **Never run `cargo clippy --fix` on `altcanton-contract`.** It rewrites `guest!`'s
  `crate::bindings` to `$crate::bindings`, which breaks every guest.
- **A green `cargo test -p altcanton-contract` does not prove the macro compiles in a guest.** The
  `bindings` module it expands against is a hand-written stand-in. Only `just build-contracts` catches
  drift from wit-bindgen's real output.
- **`cargo fmt --all --check` is not a gate**, and chasing its count is a mistake. The rule that
  matters: never reformat an existing line, and write a new line in the style of the file it joins.
- The Docker-backed suites are slow: `altcanton-view/tests/pipeline.rs` and
  `altcanton-store/tests/integration.rs` take about 125 seconds each. Always pass `-- --test-threads=1`.
- **The Layer 3 guide query is duplicated**, in `docs/demo-cypher.md` and in `demo_layer3.rs`'s guide
  slide. Nothing keeps them in step. Issue #23 records it.

## Housekeeping

- **This work is on `feature/error-channel`**, six commits from `d5f6e65`. Delete the branch after
  merging, as PRs #20, #22, #24, #26 and #28 were.
- Issue #23 stays open as the record of three accepted gaps. It is not a blocker.

## Artifacts

- **This sub-project:** `docs/superpowers/specs/2026-08-21-altcanton-error-channel-design.md` and
  `docs/superpowers/plans/2026-08-21-altcanton-error-channel.md`. The plan records the one correction
  execution produced, on fixture reproducibility.
- Sub-project 3: `docs/superpowers/specs/2026-08-21-altcanton-template-identity-design.md` and its plan
- Sub-project 2: `docs/superpowers/specs/2026-08-20-altcanton-typed-code-ref-design.md` and its plan
- Sub-project 1, whose §14 holds the remaining backlog:
  `docs/superpowers/specs/2026-08-20-altcanton-guest-dispatch-codegen-design.md`
- Contract-author reference: `docs/contract-language.md`
- Adversarial rig: `adversarial-guests/README.md`
- Graph queries and the Layer 3 demo walkthrough: `docs/demo-cypher.md`
- Theory: `docs/theory/ledger-model-foundations.md`
