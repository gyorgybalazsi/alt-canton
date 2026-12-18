# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project Goal

`alt-canton` is an **alternative implementation of the Canton ledger model** built in **Rust**, using **SurrealDB** as the underlying store. The Canton ledger model describes a multi-party, privacy-aware distributed ledger: contracts, parties, sub-transactions, and the causality/authorization rules that govern how transactions commit across participants. This project re-implements that model. From Layer 3 onward it runs as **independent OS processes** — participant nodes and a synchronizer — communicating over a **real gRPC transport**; that transport is deliberately minimal and local (plaintext localhost by default, with optional TLS since #317 A1 and optional JWT users and rights on the participant since A2; no service discovery or production hardening). The focus remains the Canton **ledger model**, not a production networking stack.

The graph database choice is central: Canton's data (contracts, their creation/archival, exercise trees, and the causal ordering between them) is naturally a directed graph, and SurrealDB's graph edges make that structure explicit rather than encoding it in relational tables. The store was Neo4j until the migration to SurrealDB, which followed `canton-event-graph-syncer`'s.

## Key Decisions

- **Multi-crate Cargo workspace** — fifteen focused crates under `crates/` rather than one, plus the sixteen guest crates as members. See Architecture Notes for what each owns.
- **The `surrealdb` client with a typed query layer** — store access goes through the `surrealdb` crate over WebSocket, wrapped in a typed query layer (`altcanton_store::script`) so callers work with domain types rather than raw SurrealQL strings and untyped rows. SurrealQL is confined to `altcanton-store` and `altcanton-view`, and every value in it is a bound parameter.

## Status

**Layers 1, 2 and 3 are built and merged.** The repo holds fifteen crates under `crates/`, sixteen
guest crates, and a Layer 3 demo. The demo runs two participant processes against a real gRPC
synchronizer. The Solana ordering program and its test probe sit under `solana-programs/ordering/`, in a Cargo workspace of its own.

This file holds what stays true. No file in the repo holds the open work or what the last
session did. The history of a piece of work lives in its pull request's body and in
`CHANGELOG.md`. The sabotage table, which says which tests can fail, lives in
`docs/sabotage.md`.

## How we work: shifts

Since 2026-12-05 the work runs in shifts. These are György's rules.

**Backlog**
- GitHub issues in this repo are the only backlog. A new idea from György becomes an issue. It
  never joins the running shift.
- Record dependencies with GitHub's "blocked by" / "blocking" relationships:
  `gh api -X POST repos/<owner>/<repo>/issues/<n>/dependencies/blocked_by -F issue_id=<blocker's id>`,
  where the id is the blocking issue's numeric `id` from the API, not its number. GitHub shows
  the "blocking" side on the other issue by itself.
- A task too complex for an issue's description gets a design document,
  `docs/design/<issue number>-<short-name>.md`, as its own PR in a day shift. The issue keeps a
  summary, the acceptance criteria and a link to the design. No implementation starts until
  György has merged the design.
- Grooming is allowed between shifts and while one runs: refine, split and prioritize issues, and
  add acceptance criteria. Claude may suggest a priority, but György sets it. A scope proposal
  follows his priorities, together with the dependencies.

**Shifts**
- Two shifts a day, in Budapest time: the night shift from 4 pm to 9 am and the day shift from
  9 am to 4 pm. György reviews at 9 am and 4 pm.
- Each shift is a GitHub milestone, created through the API
  (`gh api repos/<owner>/<repo>/milestones -f title=<name>`) and closed when the shift ends. A
  shift that spans several repos gets a milestone of the same name in each, closed together.
- Before each review, propose the next shift's scope, sized to fit the shift. György approves it.
- A proposal lists the non-standard permissions the shift needs beyond the standing allowlist, as
  exact permission rules. Apply them only after György approves them, and remove the
  shift-specific ones when the shift ends.
- A session that hits a permission prompt nobody approved does not wait on it. Mark the issue
  blocked, note why, and move on.
- A proposal also says whether György must keep his computer running (awake, with the Claude
  desktop app open) during the shift. A night shift needs it by default, so say explicitly when one
  does not, and when a day shift does.
- A night shift gets only well-specified issues with clear acceptance criteria, which need no
  question to György, because nobody is awake to answer one. Exploratory or judgment-heavy work
  goes to a day shift, and an issue labelled `design decision` counts as judgment-heavy.
- A day shift is not design-only. Besides its designs, fill it with well-specified builds, so
  the whole of 9 am to 4 pm is used.
- An approved scope is closed. Nothing is added to it, and only György can break it, because he
  sized his review time to the scope he approved. Urgency judged by Claude does not open it.

**Running a shift**
- Start every milestone issue that is not blocked by unfinished work and does not touch the same
  files, modules or branch as a running task. Hold back the rest until they are clear. One thread
  per issue is the default, because György asks a thread about its work; small related issues may
  share a thread, which is then titled after its current issue. A thread decides for itself
  whether to use subagents; independent review (one reviewer, two for a large high-risk PR) is the only
  required delegation.
- A session that hits a problem with its environment or its task, such as a missing tool, a
  credential that fails, a quota that runs out, or a tool that fails without an error, appends one
  line to the problem log, `shift-problems.md` in the project's memory, outside the repo. The
  end-of-shift summary lists what the log gained. Nobody is awake to hear about it at night, and
  the log shows which parts of the setup keep failing.
- Every thread's brief states when the shift ends, in Budapest time. Use the time that is left:
  finish, test and polish a PR rather than stop early, and do not start a PR that cannot be
  ready before the shift ends. An issue held back for that stays in the summary under what was
  descoped, and why.
- One PR per issue, linked to its issue and its milestone. The body names the issue on a line of
  its own near the top. `Closes #N` when merging the PR completes the issue. `Part of #N` when the
  issue stays open after it: a design document, whose issue stays open for its build, or one stage
  of a staged build. Never write `Refs #N` or "closes nothing". Of the two, only `Closes` links
  the PR in the issue's Development sidebar and closes the issue on merge; `Part of` only
  cross-references it in the issue's timeline. A closing keyword in a commit message closes its
  issue too, because the squash carries it to `main`: write one only in a PR that completes the
  issue.
- A PR body is short: what changed and why, how it was tested, and what György should look at
  closely. No long change log, no restated code. The sabotage rows and the `CHANGELOG.md` entry
  that "Working in this repo" asks for still go in.
- **A PR body answers the reviewer's questions before they are asked** (György, 2026-12-09, from
  the review of PR 365). Before the findings and sabotage tables it has four short sections:
  - **Problem.** What can go wrong today, and for whom, in plain terms. Lead with the problem,
    not with the design or issue the work came from.
  - **Idea.** How the change works, in one sentence, not only what it adds.
  - **Risk and where to look.** Whether the change is high-impact and why; the one function to
    read closely; the ways it could go wrong, and which test or sabotage row guards each.
  - **Canton and limits.** What matches Canton, naming the Canton file, and every departure. What
    the tests cannot catch, and why it holds today; file an issue where it does not.
  Say exactly what each key word means, in the code's sense ("input contract (a contract the
  transaction exercises or fetches)"). Jargon is fine, but explain it in brackets at first use
  ("the salt is free (the submitter can pick any salt)").
- A working thread is titled after its current work: `#<issue> <short name>`, such as
  `#42 Add retry to sync client`. A reused thread is renamed for its new work; where it cannot be
  renamed, start a new thread.
- Every PR gets an independent review by a fresh reviewer that did not write the code, and its
  findings are addressed. No ultra review. The review follows these rules:
  - **Brief the reviewer from the sources, not the author.** Give it the issue's acceptance
    criteria, the design document if one exists, and the diff. Leave out the author's summary of
    what was done, so the reviewer does not adopt the author's story.
  - **The reviewer answers a fixed checklist**, besides its own findings: Does each acceptance
    criterion have a test? Does every bug fix have a test that fails without the fix? Is every
    departure from Canton named in the PR? Are the error, restart and concurrency paths covered?
    For each guard it suspects is untested, it deletes the guard and names the test that fails,
    or reports that none does. It checks every comment the diff adds or changes against the code.
    Where the diff touches a file in `formal/model/README.md`'s mapping table, it asks whether the
    model changed with it, or the PR says why the model does not see the change.
    (György, 2026-12-10, from a blind re-review of PRs 386, 410 and 234: proven gaps beat
    suspected ones, and one miss sat under a new comment that said the opposite of the code.)
  - **Re-check a blocker only when its fix changes code the finding did not name.** A fix
    confined to the named code is confirmed by its test, where it has one, and CI. Any other fix
    gets a second quick look, reading only the fix.
  - **A large high-risk PR gets a second independent reviewer, on Fable** (a subagent with model
    `fable`), briefed exactly as the first. High risk means consensus or mediator logic, crypto or
    keys, or a change to an on-disk or wire format. Large means it adds a new protocol rule, check
    or format, or changes more than about 200 lines outside tests. A second model misses
    different things than a second copy of the first: in the 2026-12-10 comparison of larger PRs
    each side found real issues the other did not, while on PR 440, a 60-line lock fix, Fable
    added one finding for 165k tokens (György, 2026-12-11). **A small high-risk fix keeps one
    reviewer, on the session's own model**, whose checklist adds: what did this change remove or
    weaken, and which remaining check now guards it? Name the test that pins that check. Every
    other PR keeps one reviewer, on the session's own model.
  - **The PR body lists the findings and their status**, and each reviewer with its model and
    token count (the Agent tool's `subagent_tokens`, re-checks included), so review cost can be
    compared across PRs.
- **The PR body also records the thread's own token use for the build**, beside the reviewer
  table: the tokens the working session spent on the issue (code, tests, CI fixes), its model,
  and how the number was obtained. Where the session cannot measure it, the body says so in
  those words rather than guessing (György, 2026-12-11).
- Watch each PR's CI until it passes, and fix failures.
- György merges every PR, because he reviews each one. Claude does not merge.
- An issue that gets stuck or grows much bigger than expected goes back to the backlog with a
  note saying why. Scope can shrink, never grow.
- If the shift's work finishes early, stop. Grooming and the next proposal are fine; new work is
  not. Finishing and polishing a PR the shift already started is not new work.

**At the end of each shift**, write György a short summary:
- what is done, organised by thread: one bullet per working thread, led by a link to that
  thread, then its PRs with links, each PR's review findings and its CI status, so he can ask
  that thread about its work;
- what was descoped, and why;
- anything you were unsure about;
- the problems the shift logged;
- token use: each thread's build tokens and review tokens by model, as its PR bodies record
  them, then the shift's totals, noting any thread that could not measure its build;
- the next shift's scope proposal.

No session's logs cover a whole shift, because each thread runs in its own container, so the
totals are the sum of what the threads record. György reads the plan's limit on its usage page.

## Commands

Verified, not aspirational. `just` lists the full set. The root `justfile` holds it, and its
longer recipes live in `scripts/tasks.nu`, in Nushell, as in the canton-event-graph-demo repo. Both
need `just` and `nu` (0.117 or newer) on PATH. just finds the `justfile` from any folder inside the
repository, and without a `cd`, run `just --justfile <repo>/justfile <task>`. Every recipe runs
from the repository root.

- Build: `cargo build --workspace`
- Lint: `just lint` — clippy at `-D warnings` over the workspace, which includes the sixteen guest
  crates, and over the Anchor programs.
- Guest fixtures: `just build-contracts` — builds the ten `no_std` WASM components for
  `wasm32-unknown-unknown` with plain `cargo build` (no `cargo component`), with the toolchain's
  `wasm-component-ld` as the linker and `overflow-checks` on, and copies them into
  `crates/altcanton-execution/tests/fixtures/`. It builds `counter` once more with
  `overflow-checks` off, as `counter_unchecked.wasm`, which `tests/overflow.rs` expects to trap
  all the same, because `Int` checks in its own code.
- Program fixtures: `just build-program` — builds the ordering program and its test probe with Anchor and copies
  both `.so` files into `crates/altcanton-chain/tests/fixtures/`. It needs avm, anchor-cli 1.2.0 and
  Agave 4.2.2; the first run installs Agave itself.
- Network demo (Layer 3): `just demo-network-up` for the gRPC ordering, or
  `just demo-network-up solana` for the Solana one. It opens a SurrealDB Explorer window on
  alice's and on bob's database first (`DEMO_EXPLORER=0` skips them). Stop everything with
  `just demo-stop`: Ctrl-C reaches neither SurrealDB's container nor the Solana validator.
- Piece 2a demo: `just demo-multidomain-up`, one participant against two gRPC synchronizers
  on alice's database, or `just demo-multidomain-up solana` against two counters on one
  validator. Its steps 4 and 5 are piece 2c's: a contract reassigned from one domain to the other
  by hand, then exercised where it arrived. Its step 7 is the router's: one command whose inputs
  sit on both domains, which moves one input before ordering on the other domain. It opens an
  explorer on alice's database. Stop it with `just demo-stop`.
- Piece 6 demo: `just demo-multihost-up`, gRPC only. One external party on three participants
  (`p1`, `p2`, `p3`, each with its own database) at 2 of 3. `p3` loads no guest component, so it
  rejects dave's view and is outvoted: the contract commits on `p1` and `p2`, and `p3` logs a
  `discarded a view` warning. It opens an explorer on each of the three databases.
- Ticket demo: `just demo-tickets-up`, gRPC only. The `ticket` guest (Cash, TicketOffer,
  TicketAgreement, ported from canton-event-graph-demo's Daml) on three participants, `bank`,
  `organizer` and `buyer`, one party each, playing three purchases. It runs the explorer's ticket
  query, in alt-canton's shapes (`template_name`, not `template.entity_name`), on each store, and
  fails unless `bank` sees no purchase and the other two see all three. `just demo-tickets-up auth`
  runs it with TLS and `unsafe-hmac256` tokens (issue #317, Q6), keys under `.demo/auth/`, one user
  per party, and first checks three refusals.
- Tokens (issue #317): `just token <secret file> <user> [<audience>]` prints an hour's HS256 token
  for a node under `--auth unsafe-hmac256=<secret file>`.
- Party management (issue #315): `just parties allocate <admin-url> [<hint>] [--domain <id>]`,
  `list`, `get` or `id`, against a participant's `--admin-listen` address, which serves
  `PartyManagementService` and #315 P3's `PackageManagementService` and nothing else. Under
  `--auth` every call there needs a `ParticipantAdmin` user's token (issue #415);
  `--token-file <path>` sends one, to `just parties` and `just packages` alike.
- Pruning (issue #254): `just prune <url> <offset>`, `just prune-safe <url>
  [<before-or-at-micros>]` and `just prune-no-wait get|set|reset ...`, against a participant's
  `--listen` address, which serves `PruningService`; under `--auth` every call needs a
  `ParticipantAdmin` user's token (issue #415), and `--token-file <path>` sends it.
- Explorer: `just explorer <database>` opens SurrealDB Explorer's Canton view on one demo
  database. It installs the release `explorer_tag` in `scripts/tasks.nu` pins into `.demo/`
  (gitignored), and writes each window's `config.toml` under `.demo/explorer/<database>/`.
- Docs: `just docs` builds the mdBook under `docs/book/` into `docs/book/book/`, and
  `just docs serve` previews it at http://localhost:3000. Both need `mdbook` 0.4 on PATH.
  `.github/workflows/docs.yml` builds it on a pull request and publishes it to GitHub Pages from
  `main`. `just check-links` (`scripts/check-doc-links.nu`), which that workflow runs first, fails on
  a relative Markdown link, or a link to this repository's `main`, that names no tracked file. A chapter describes the system as it behaves; change it in the PR that changes the behaviour.
  Link between chapters with plain relative Markdown links (`[Topology](../pieces/topology.md)`),
  never `[[wikilinks]]`: the same folder opens as an Obsidian vault, and only plain links work in
  mdBook, on GitHub and in Obsidian at once. Link to source with absolute GitHub URLs.
- Proofs (issue #474): `just verify [<name part>]` runs the Kani proofs in the `proofs.rs` of
  `altcanton-contract`, `altcanton-model` and `altcanton-validation`, compiled only under
  `cfg(kani)`. It needs `cargo install --locked kani-verifier@0.68.0` and `cargo kani setup`
  (which installs Kani's own nightly; the pin does not apply). CI's `kani proofs` job runs it and
  is not required. A proof's formula grows with everything it reaches: a `format!` or a recursive
  walk can turn a one-second proof into one that never ends, so prove a rule split from its
  message, as `checks::ledger_time_within` is. The book's "What the proofs prove" lists each
  proof, its bound and what is not proven; change it in the PR that adds or changes a proof.
- Model (issue #477): `just model [ci|full]` checks the Quint model of the confirmation protocol in
  `formal/model/`: every configuration and sabotage row in its README's tables, failing when a row
  comes out other than expected. `ci`, the default and CI's `model check` job (not required), takes
  about twenty-five minutes; `full` about an hour. It needs `bun` and Java 17 or newer. Quint is
  installed with Bun from `formal/model/bun.lock`, never npm. Run one `quint verify` at a time:
  each starts a server on port 8822.
  `just model-conformance` (issue #499, CI's `model conformance` job, not required) replays
  random traces of the model's `agree`, `spend3`, `multi` and `multi3` through the mediator's
  `Aggregator` and each participant's `LockRegistry` (`altcanton-sync`'s
  `tests/model_conformance.rs`, `#[ignore]`d because it needs `quint` on PATH, which
  `formal/model/bin/quint` provides), and fails when their state differs from the model's after
  any step.
- Source bundles: `cargo run -p altcanton-bundle -- pack <guest-crate> <out-dir>` writes a guest's
  bundle and prints its source id, and `verify <bundle> <component.wasm>` rebuilds it and fails
  unless the bytes match. `verify` fetches the vendored crates again, from cargo's cache or the
  registry, and refuses a bundle whose pin, workspace manifest, cargo config or lockfile is not
  what `pack` writes from the tool's own checkout. It also refuses a bundle whose
  `altcanton-contract`, `altcanton-contract-macros` or WIT differs from the files the tool's
  `build.rs` recorded, another crate that takes their names, a file outside every member crate,
  and any build script or proc macro that `cargo metadata` finds in the publisher's crates. So a tool
  verifies only bundles packed at the same `Cargo.lock`, pin and platform crates. CI's `fixtures` job packs and verifies all ten components. A pack
  vendors the registry sources, about 55 MB, and takes about 20 s.
- Sabotage table: no task regenerates it any more. `docs/sabotage.md` holds its last reading and
  says how to restore the task from git.

**Run the suite in seven groups, never one command.** Five start SurrealDB servers, and the
grouping dates from Neo4j, when two Docker groups at once produced `WaitContainer(StartupTimeout)`
failures. It is kept so a run's counts compare with earlier runs'. The sixth needs a Solana
validator, and the seventh needs both:

```sh
cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger --exclude altcanton-participant
cargo test -p altcanton-participant -- --test-threads=1
cargo test -p altcanton-store -- --test-threads=3
cargo test -p altcanton-view  -- --test-threads=3
cargo test -p altcanton-ledger
cargo test -p altcanton-chain --test solana_orderer --test chain_reader -- --ignored
cargo test -p altcanton-participant --test chain_resume --test chain_multidomain -- --ignored --test-threads=1
```

**The sixth group runs two binaries, each with its own validator, one after the other.**
`solana_orderer.rs` tests the submitter and `chain_reader.rs` the reader.

**The seventh group needs a validator and the `surreal` program at once**, which is why no other
group holds it. `chain_resume.rs` orders 1001 sequences and applies them through two SurrealDB
servers, one per participant. `chain_multidomain.rs` runs one participant against two counters on one validator,
each counter an `altcanton_sync::testing::ChainDomain` (behind that crate's `testing` feature), and
restarts it to resume both domains from their own cursors.

**The validator group's tests are `#[ignore]`d**, so the workspace group compiles them and runs
none. It reports them as ignored. `--ignored` runs exactly those. The group needs
`solana-test-validator` 4.2.2 on PATH, and the harness refuses any other version.

**One validator runs per test binary, and a shell watchdog stops it.**
`crates/altcanton-chain/src/testing.rs`, behind that crate's `testing` feature, starts it once and
shares it, and a failed start fails every test with the same cause rather than
starting another. One failure is retried inside that start: a validator whose log reports a port
already in use is stopped, and another launches on fresh ports, up to three times (issue #194). Each test isolates itself with a fresh relay key, because the counter's address
derives from that key. A static is never dropped, so a watchdog shell polls the test binary's pid,
and kills the validator and deletes its ledger after the binary exits. It ignores SIGINT, so a
Ctrl-C does not stop it first. Cleanup can take 20 s after a SIGINT to the whole process group, so
after a killed run, wait 30 s and check `pgrep -fl solana-test-validator`; the watchdog's own command
line also matches that pattern.

**The workspace group runs the sixteen guest crates' tests too.** `just test-contracts` runs them
alone, and it is not a suite group.

**The store tests need the `surreal` program, not Docker.** `altcanton_store::testing::TestServer`,
behind that crate's `testing` feature, starts `surreal start ... memory` on a free port per test and
kills it on drop. It finds the program on PATH, or at `SURREAL_BIN`, and panics naming both when
neither holds it. The binary is in the `surrealdb/surrealdb:v4.1.0` image at `/surreal`, where CI
takes it from, because the v4.1.0 GitHub release has no Linux tarball. `pause()` stops the server
with SIGSTOP, so a query hangs rather than being refused, and resumes it on drop.

**`altcanton-participant` runs at one thread.** Several tests in its `tests/apply_loop.rs` time
their waits against a paused store, and parallel tests skew those times.

**Sum the counts with a whole-line pattern.** `rg -o '^test result: ok\. [0-9]+ passed'`.
An `awk` field split undercounts, because a crate runs several targets, and a quietly low
count looks exactly like tests that were lost.

**A test that spawns a child test binary inflates that sum, and nothing warns you.** A child
runs libtest too, so it prints its own `test result: ok. 1 passed` line, and with inherited
stdio that line joins the log the recipe above reads. `compile_cache.rs`'s two-process test
is the example. Pipe a child's streams rather than inheriting them, and keep the output for the failure
message with `wait_with_output()`. To check a run for the fault, look for a result line whose
filtered count is not zero: `rg 'test result' <log> | rg -v '; 0 filtered out;'` must come
back empty. Keep the semicolons: a bare `0 filtered out` also matches `10 filtered out`.

## Working in this repo

- **The Quint model follows the protocol code** (issue #477). A PR that changes a file in the
  right-hand column of `formal/model/README.md`'s mapping table (the participant's apply and
  confirm paths, the lock registry, the mediator, the sequencer's record time) changes the model
  in the same PR, or says in its body why the model does not see the change. The model checks
  the design, not the Rust. That table, and `just model-conformance` for the `Aggregator` and the
  `LockRegistry` (issue #499), are the links between the two: run it on such a PR.
- **Every `§N` in this repo names the 3d design spec**,
  `docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`, which runs
  `## 1.` to `## 20.`. **`Task N` names a plan.** Plans carry no §-numbered sections.
- **CI runs five of the seven groups.** `.github/workflows/ci.yml` builds the workspace, runs
  clippy at `-D warnings` as a gate, and runs the five local groups against a `surreal` binary
  it downloads, on every pull request and every push to `main`. A second job, `fixtures`,
  deletes the top-level guest fixtures, runs `just build-contracts` from a clean target, and fails
  if a committed fixture comes back different or not at all, if a new one appears, if anything
  else in the tree changed, or if a component guest never compiled. `hostile/` is never
  rebuilt, so the job does not check it. The two Solana groups stay
  manual. `.github/workflows/docs.yml` builds the book on a pull request and publishes it from
  `main`. **Copilot review is unavailable** on this repo. A claim about the Solana groups still
  rests on a local run whose output you paste.
- **`main` is protected by a ruleset, since the repository went public on 2026-12-04.** A change
  lands through a pull request, squash-merged, with no approvals required. The ruleset requires two
  checks, `build / clippy / five local test groups` and `guest fixtures reproduce`, and blocks
  force pushes and deleting `main`. A PR of only Markdown and `docs/` files, except
  `docs/demo-surrealql.md`, plus the docs workflow and `scripts/check-doc-links.nu`, skips both jobs, and GitHub counts a skipped job
  as passed. Signed commits are not required. The local `pre-push` hook in
  `~/.config/git/hooks-personal/` still refuses a direct push to `main`, and `ALLOW_MAIN_PUSH=1`
  overrides the hook only; the ruleset refuses that push anyway.
- **A public interface is not gated here.** The global rule to ask before changing one does not
  apply, because nothing outside this repo consumes the code. Change the signature and fix every
  in-repo caller. Ask the pilot about scope, such as whether a sub-project is in or out. Revisit
  this rule when the code gains an outside consumer.
- **A docs-only PR merges with no `CHANGELOG.md` entry.** The CHANGELOG records what the software
  does differently, and a design amendment changes no behaviour. A PR that touches any crate
  gets an entry that names the crates, the defect, and the measurement behind the fix.
- **A squash merge builds its body from the branch's commit messages, not the PR body.** Each
  subject arrives `*`-prefixed. Every commit message therefore reaches `main`, closing keywords
  included, so write each one with care.
- **The build is reproducible across hosts and paths.** A forced rebuild of the guest fixtures produces
  identical bytes on Linux and on a Mac, at any checkout path, because `build-contracts` strips
  them: unstripped, the mangled symbol names carry a per-crate hash that follows the host. **An unchanged hash has two causes**: the build reproduced, or it never ran.
  Count the `Compiling <name>-guest v` lines first. Zero lines means the hashes measured nothing.
- **`build-contracts` and `altcanton-bundle` build one recipe, in two copies.** Both remap
  `CARGO_HOME`'s registry (the bundle remaps its `vendor/` to the same path), remap the `rust-src`
  sysroot to `/rustc/<commit>`, strip symbols and turn `overflow-checks` on. Change one and change
  the other, or CI's bundle step fails. Without the sysroot remap, `alloc/src/string.rs` keeps its
  rustup path in the counter's bytes.
- **`altcanton-contract` is a path dependency of every guest**, so editing it moves fixtures for
  guests whose own source never changed. The guests
  also resolve from the root `Cargo.lock`, so updating a package they depend on, such as `serde`,
  can move them too.
- **Dependabot PRs.** `.github/dependabot.yml` opens weekly grouped PRs for the root Cargo
  workspace, GitHub Actions and `rust-toolchain.toml`. A bump that moves a guest fixture fails CI's
  `guest fixtures reproduce` check. To finish one, check out its branch, run
  `just build-contracts`, commit the changed fixtures, and push; CI's fixtures job and its bundle
  step then confirm. Once you push, Dependabot stops rebasing the PR, so resolve a later lockfile
  conflict by hand (`@dependabot recreate` would drop the fixture commit). A toolchain bump moves
  every fixture, and also needs the forced rebuild on a Mac to match bytes, a local `just lint`
  (CI's clippy skips the Anchor workspace, which runs under the same pin), and `just build-program`:
  `cargo-build-sbf` compiles with its own rustc, so the `.so` files must come back unchanged, and
  the run checks that Anchor's IDL step still builds under the new pin.
  The root entry ignores `solana-*` and `litesvm`, pinned exactly to Agave 4.2.2, and
  `solana-programs/ordering/` has no entry: bump both by hand, with the pins, and run the two
  Solana groups. A security PR against the Anchor workspace can still arrive, because security
  updates read the dependency graph; CI checks nothing there, so run `just build-program` and
  `just lint` on it, and keep the pins.
- **`rust-src` and `rust-analyzer` are in the components list, for the LSP tool.** rustup
  installs both with the pin, so a bump carries them to every machine.
- **`rust-src` would move every fixture, so `build-contracts` remaps it.** A guest that compiles
  inlined std code that can panic, such as `String`'s, embeds the std path. With `rust-src`
  installed that is the local sysroot, not `/rustc/<hash>/` (issue #30). Every guest does so since
  #226's panic handler, and CI's `fixtures` job caught it: the runner's bytes differed by 4 to 8
  bytes. `build-contracts` remaps the sysroot's `lib/rustlib/src/rust` to `/rustc/<commit>`, the
  path rustc writes without `rust-src`.
- **The demo rebuilds the fixtures, silently.** `just demo-network-up` runs `just
  build-contracts` as its second-to-last step. Under the pin, the rebuild reproduces the
  committed bytes. Modified `.wasm` files after a demo run mean the pin, the root
  `Cargo.lock` or the guest source differs from the commit's. Restore them
  with `git checkout -- crates/altcanton-execution/tests/fixtures/`. Never commit them.
- **`altcanton-contract` generates the WIT bindings, once, for every guest** (the SDK fold, S3 of
  the contract boilerplate design). `guest!` exports through `$crate::bindings`, so a guest has
  no `bindings.rs` and no wit-bindgen dependency. The crate's own unit tests use the stand-in
  `src/bindings.rs` instead, so a green `cargo test -p altcanton-contract` does not prove the
  macro compiles in a guest; only `just build-contracts` catches drift from wit-bindgen's real
  output for `wasm32`.
- **A guest's crate root forbids `unsafe_code`** (B7). `check-guests`, which `lint`,
  `test-contracts` and `build-contracts` run, and `altcanton-bundle verify` refuse a guest whose
  root lacks `#![forbid(unsafe_code)]` among its opening single-line attributes and comments, or
  whose source names `macro_export`. rustc does not report the lint inside another crate's macro:
  that is why `guest!`'s generated `unsafe` passes, and why a guest library may not export a macro
  of its own, which could carry `unsafe` past the attribute.
- **Never run `cargo clippy --fix` on `altcanton-contract`.** It rewrites `guest!`'s
  `crate::__ALTCANTON_MODULE` to `$crate::__ALTCANTON_MODULE`, which breaks every guest: the
  constant lives in the guest crate, where `module!` declares it.
- **The guest crates are root workspace members, by glob** (`example-contracts/*`,
  `adversarial-guests/*`), so rust-analyzer's references reach every guest. **A guest registers
  itself** in its own `Cargo.toml`: `[package.metadata.altcanton]` with `guest = true`, which
  `test-contracts` reads through `cargo metadata`, and for a component `fixture = "<name>"`, which
  `build-contracts` and CI's `fixtures` job read. `lint`, `test-contracts` and `build-contracts`
  all fail on a crate in either folder without `guest = true`, a cdylib guest without `fixture`,
  or two components sharing a fixture name. The glob reaches one level down only.
- **`findReferences` misses calls that `guest!` and `#[derive(Payload)]` make.** The global
  `CLAUDE.md` gives the rule. Here, the anchored patterns are
  `rg -n '^altcanton_contract::guest!' --glob '*.rs'` and `rg -n 'derive\(.*Payload' --glob '*.rs'`.
- **`guest!`'s rejections are tested.** `crates/altcanton-contract/tests/ui/` holds one case per
  rejection, all sharing one `#[test]`. Regenerate with `TRYBUILD=overwrite cargo test -p
  altcanton-contract --test compile_fail`, and **read the diff**. Expect line-number shifts only.
  A changed message, or a case with a second error, means a case no longer isolates its guard.
  The `author_*` cases on an impl are the exception: their second error is rustc's E0046 for the
  items the refused attribute did not add, and `compile_fail.rs` says why.
- **A body calls the ledger through typed methods on `dyn Ledger`** (`l.create`, `l.fetch`,
  `l.exercise`, `l.archive`). The trait's own methods are the raw `*_payload` calls the host
  implements, named apart so method lookup always finds the typed one. A guest that implements
  `Ledger` by hand, as `probes` does, implements those.
- **`MockLedger` is a convenience, not the authority.** It lives behind `altcanton-contract`'s
  `testing` feature, which a guest takes as a dev-dependency only, so no component carries it.
  It applies the interpreter's authorization and precondition rules natively, and checks no
  vetting, privacy or resource limits beyond the exercise depth. `altcanton-execution/tests/mock_parity.rs` runs one set of
  scenarios both ways; a rule changed in the interpreter changes there too.
- **`#[derive(Payload)]` implements `ToValue`, `FromValue`, `MapKey` and `PayloadType`, and for a
  struct `PayloadRecord` too**, which `Template` and `Choice` require. `PayloadType` describes the
  type for the `schema()` export under its crate's `module!` and version, so **every crate that
  derives a payload declares `module!`**, a test file included. A template or a choice is
  therefore a named struct, never an enum. Its generated code names `::altcanton_contract`
  absolutely, so a guest cannot shadow it. `tests/derive_roundtrip.rs` runs the generated code.
- **A guest's kinds are strict, so a host test's fixture must match them.** A `Party` field
  reads only `Value::Party` and a `ContractId` field only `Value::ContractId`, never
  `Value::Text`. An `fm!` literal such as `"owner" => "alice"` is text, and a guest refuses it.
- **One projection serves both writers.** `altcanton-store::script` holds `fieldmap_to_value`,
  and `altcanton-view` calls it, so a new kind's
  projection goes in one place. `fieldmap_canon` validates before it encodes, so no writer stores
  bytes the strict read refuses. Spec §19.1 decision 1 asked for
  that dedup, and the SurrealDB port made it.
- **A write is one SurrealQL script, run as `BEGIN … COMMIT`.** The server discards the whole
  script on the first failing statement, a `THROW` included, so no rollback-on-error path exists to
  forget. `Script` binds every value as a parameter and names records by natural key:
  `created:⟨contract id⟩`, `transaction:[domain, offset]`, `exercised:[domain, offset, idx]`.
  Every edge's id is `[in, out]`, under a unique `in, out` index, and `consumes` is unique on `out`
  alone, so a second archival of one contract fails at the store. Write `consumes` with
  `relate_once`, never with `IGNORE`, which would swallow that failure.
- **Every store call is bounded by `CALL_TIMEOUT`, 30 s.** A killed server refuses the connection
  and the call fails at once, but a frozen one leaves it waiting forever without the bound.
  `with_timeout` shortens it for a test, and `a_call_to_a_frozen_store_fails_at_its_bound` pins it.
- **Logging is `tracing`, and the stream is JSON in a log file, as Canton's is** (issue #363).
  `RUST_LOG` selects the file's level and the default is `info`, so an unconfigured run reports
  what each node did as well as what went wrong. A node that says nothing did nothing. stderr
  carries WARN and up (`--log-level-stderr`, or `LOG_LEVEL_STDERR`, Canton's `LOG_LEVEL_STDOUT`).
  The file is `log/synchronizer.log` or `log/<id>.log` under the working folder (`--log-file`),
  and a demo's is `.demo/log/<demo>.log`; it rolls daily, gzips the rolled file and keeps 12
  (`--log-rolling`, `--log-compress`, `--log-keep`). The two node binaries and the four participant
  demos call `logging::init` and hold what it returns for the whole of `main`. A test that starts
  a node binary passes `--log-file` into a temporary folder, or the run leaves `log/` in the
  crate's folder, and CI's `No file left in the checkout` step fails (issue #403). That step
  lists ignored files too, because `.gitignore` hides `crates/*/log/` from a plain `git status`.
  `altcanton-sync` and `altcanton-participant` each hold a copy of `logging.rs`, because neither may depend on the other, and
  `the_two_copies_of_the_logging_module_agree` keeps them identical.
- **A node never waits on its stderr reader or its disk** (issues #62 and #363). `logging` writes
  each sink through its own lossy background queue of 16,384 lines: a reader that stops draining
  a pipe, or a disk that stalls, loses events, never ordering, applies or requests, and a WARN
  `events dropped: the stderr reader fell behind` or `... the log file writer fell behind`
  reports the sink's running total once there is room. Canton never drops; this does. A test that installs its own synchronous writer
  brings the stall back, which is fine for a test and wrong for a binary.
- **The demo's narration is stdout; the events are in `.demo/log/<demo>.log`.** stderr carries
  only WARN and up beside the story. `LOG_LEVEL_STDERR=info just demo-network-up` puts the whole
  stream back in the terminal.
- **A span is a convenience, not a guarantee of identity. The field is the guarantee.** Every
  event that has a node in scope carries `node` as a field of its own — at every level, not
  only WARN and ERROR — `altcanton-view`'s included, which is why `ParticipantStore` holds the node it belongs to. A filter that names
  targets disables every target it does not name: under `RUST_LOG=altcanton_view=debug` the
  apply loop's span is not recorded at all, and an event relying on it arrives anonymous.
  `altcanton-view/tests/pipeline.rs` pins exactly that case.
- **All three identity spans — `sequencer`, `participant`, `submit` — are `error_span!`,
  deliberately. Do not lower them.** A span's level says when it should be *recorded*, and a
  node's identity is significant whenever anything is, so no *level* filter drops one.
- **The default cuts `surrealdb` to WARN, and must not cut it further.** A driver's INFO lines are
  about its connection, not the ledger, and cutting to WARN keeps every warning the client raises.
  The directive applies only when `RUST_LOG` is unset, so the variable stays authoritative.
- **Two lines can reach stderr without being JSON.** A config error, a synchronizer whose
  mediator stopped, or a participant whose subscription ended (issue #61), leaves `main` with an `Err`, and Rust's `Termination` writes `Error: <Debug>`
  itself. An unparseable `RUST_LOG` makes
  `from_env_lossy` print `ignoring ...` and then run at the default, so a typo'd level shows
  neither events nor a machine-readable reason.
- **A test that captures events sets `set_global_default`, so it gets a file to itself.** That is
  why `sequencer_events.rs`, `apply_events.rs` and `submission_events.rs` each hold one test.
  `altcanton-view`'s gate test uses the thread-local `set_default` instead, so it can live beside
  the other pipeline tests.
- **The repository is Apache-2.0, and `NOTICE` names Canton.** Parts of this project
  reimplement logic derived from Canton, which is Apache-2.0 itself. **The rule is reimplement,
  never port**, and every derivation names the Canton file, the symbol, and the date its source
  was read. **A decision whose reason is absent from Canton's code is not adopted here at all.**
  §2 of the 3d design carries the policy in full.
- **`cargo fmt --all --check` is not a gate.** Never reformat an existing line, and write a new
  line in the style of the file it joins.
- **A guest is `no_std`, and the host links no WASI.** `altcanton-execution::admission` refuses at
  load any component that imports anything but `alt:contract/ledger` (and its type aliases), or
  uses floats, SIMD, threads, GC or the component model's async builtins. `wasm32-wasip3` cannot link a
  `no_std` guest, because its startup object needs wasi-libc. `tests/fixtures/hostile/std_counter.wasm`
  is `counter` built with std at e74638b, kept as the real-world refusal; never rebuild it.
  `hostile/counter_without_agreement.wasm` is `counter` as main built it at e064c5d, before the
  `agreement` export, kept as the component an older WIT produced; never rebuild it either.
  `hostile/counter_without_self.wasm` is `counter` as main built it at f82628e, before
  `exercise-choice` took `cid` (#284); never rebuild it. `hostile/counter_without_schema.wasm` is
  `counter` as main built it at 063eb1e, before the `version` and `schema` exports (#332, U1
  and U2); never rebuild it. `hostile/counter_without_interfaces.wasm` is `counter` as main built
  it at e731bbb, before the interface exports (#264, I-2); never rebuild it.
- **A guest's limits are per transaction.** `altcanton-execution::limits` holds the transaction's
  shared fuel, node, memory and deadline budget; a store charges its fuel after every call.
  `tests/guest_limits.rs` drives each through a probe choice, so a regression fails a test.
- **The wasm compilation cache is on, process-wide, and its directory is wasmtime's default.**
  `ComponentRegistry::new` (`altcanton-execution::host`) compiles every guest through one cache,
  shared across the process behind a `OnceLock`. Over the six fixtures, a cold run took 1.476 s
  and a warm one 57.0 ms, at `1af24a1` on Darwin arm64. `just build-contracts` rewrites every fixture's bytes, so it
  makes the next run cold again.
- **The registry is keyed by package, and a component names its own module.** `ComponentRegistry`
  maps each package id to its component, and each configured module to the package its new
  contracts are created under. An existing contract runs the package it recorded, never the one
  its module maps to today, so a contract whose build is not loaded fails `MissingModule` naming
  the package. At load the registry calls each component's `module()` export and refuses one
  configured under another module's name. A test that seeds a contract by hand names its build
  with `altcanton_execution::testing::fixture_package(module)`.
- **A contract id is authenticated, so a test cannot make one up** (the ledger time design, L3
  and L4, stage T3). An id commits to the contract's salt, creation time, package, code ref,
  arguments and parties, and every recipient recomputes each input's id and refuses a mismatch as
  `contract_id`. A test that declares an input by hand builds it with
  `altcanton_validation::testing::authentic`, and names it by the id that returns, not by a string
  like `5#0`. A test that interprets a view a confirmer checks runs the interpreter
  `with_ledger_time` the envelope's, or check 2 refuses every create as stamped at the wrong time.
- **A domain's topology says which build a new create runs** (code identity part 3). A
  `VettedPackage { participant, module, package, version, source }` topology mapping, co-signed by the participant,
  says it runs that build; it may vet several builds of one module, and loads each with its own
  `--component module=path`. A new create runs the build its submitting participant vetted most
  recently for the module, and a recipient resolves the same way through the **sender's**
  vettings at the request's sequence (`Interpreter::with_vetted`, which also refuses a build whose
  own `version()` is not its vetting's; `with_packages` checks no version). Without vettings the registry
  creates under a module's one configured build and refuses a module with several. Every view
  must run only packages each informee's host vetted, or it is rejected as `unvetted_package`,
  and the submitter checks the same before ordering. A test that submits through a participant
  starts from `altcanton_execution::testing::vet_fixtures(topology)`, which vets every fixture for
  every member; `just topology <url> add vet <participant> <module> <bundle-dir>` orders one.
  The builds a registry loads for one module must form a lineage (#332 U3,
  `schema::check_lineage`): each an upgrade of the one below it, and two at one version only
  with equal schemas, as `counter` and `counter_unchecked` are. A test that needs another build
  of a module patches `counter.wasm`'s data at equal length (`package_id.rs`'s `patched`) rather
  than adding a guest. `token-1-1` (fixture `token_1_1`) is the one exception: `token` 1.1.0,
  with an optional `memo` appended to `Token` and an `Annotate` choice, which
  `tests/upgrade.rs` needs as a real upgrade.
- **An existing contract can run under another build of its module** (#332 U4 and U5,
  `altcanton_execution::upgrade`). `Interpreter::with_targets` names the build; the host
  translates the stored argument from the creation build's schema to the target's (an absent
  optional field reads as `None`; a field the target lacks is dropped only when `None`), then
  reruns the target's precondition, signatories and observers against the recorded ones. A
  failure is `ExErr::Upgrade`, which aborts the transaction and which a confirmer reports as
  `upgrade_validation`. The id is authenticated before the translation (T3). Until U6 carries
  the target in the request, only tests set one.
- **An interface is a module of its own, and its values are host handles** (#264, I-2,
  `altcanton_execution::interp::run_interface_exercise`). An interface module's component lists
  `interfaces:` and their choices and no template; a template's component lists `instances:`.
  The schema (`altcanton-schema-v3`, which adds each interface's `requires`) carries both, and
  the registry refuses at load an instance whose view or method types differ, deep, from a
  loaded build of its interface module, or which lacks an instance its interface requires
  (`schema::check_instance`). The decoder refuses a schema with templates and interfaces both
  (I-3), and the lineage check refuses an interface module whose later build changes an
  interface (`TriedToUpgradeIface`) and a template build that drops an instance
  (`MissingImplementation`). An exercise or fetch through an interface checks the target's
  build declares the instance before any interface code runs, resolves the interface's build as
  a create's is (a confirmer reruns the recorded one, which with vettings must be the one the
  sender's vettings resolve to, #432), and records both on the action; the recorded interface
  build joins the vetting check's packages (I8). An
  `Iface` is a `u32` naming an entry of `InterpCtx`'s handle table, numbered per store: `this` is
  0 and each `fetch-interface` or `cast-interface` (`to_required`, `from_requiring`) answers the
  next, so a confirmer's core sees the numbers the
  submitter's run saw, and any number the store was not given traps. Whether a method is an
  update is read from the interface build's schema, never from the guest; an update method
  that fails aborts the transaction, since its actions sit in the caller's frame.
  `tests/interfaces.rs` and `tests/interface_upgrades.rs` pin the rules, and
  `adversarial-guests/iface-probe` breaks each. A test that needs another build of an interface
  module patches `asset.wasm` as `interface_upgrades.rs` does: its version sits in two strings.
  `MockLedger` needs `.with_instance::<T, dyn I>()` for each instance a test reaches, and is
  laxer than the host in the three ways its documentation lists.
- **A vetting names the source bundle its package was rebuilt from** (the overflow guarantee
  design, O2). `VettedPackage` carries `source`, a `SourceId`, which the topology key and the
  participant sign, the wire requires at 32 bytes, and the store keeps. The fold refuses an
  all-zero source (`MissingSource`, O-Q5), and a removal must name the active vetting's source.
  `vet <participant> <module> <bundle-dir> [<package>]` rebuilds the bundle through
  `altcanton_bundle::vetting`, loads the result as the module, so admission and `module()` are
  checked, refuses a rebuild to any package but the one named, and orders nothing on a failure. `vet <participant> <module> <hex|file.wasm> <source-hex>` is the bypass the design
  accepts. Tests and demos vet the fixtures with `altcanton_execution::testing::fixture_source`, a
  stand-in that names no real bundle.
- **`altcanton-validation` carries the view tree.** A `View`'s `inputs` are the core's own.
  Its `inputs_deep` are the subtree's — its own `inputs` plus every subview's, deduplicated by
  contract id. Re-interpreting a core runs the whole subtree below it, so conformance uses
  `inputs_deep`, not `inputs`.
- **A commit subject in this repository runs to about 70 characters, not the 50 a generic guide
  gives.** Measured subjects cluster at 50–70 characters. Recent subjects carry no `fix:`/`docs:`
  prefix.
- **`altcanton-validation` owns the view hash, and `altcanton-model` owns the byte convention under
  it.** `canon.rs` holds the length-prefixed writer `ids.rs` set the convention for, and every hash
  in the project goes through it. Two implementations that disagree there compute different view
  hashes, and every participant then rejects every view.
- **A domain separator carries no length prefix**, so `DS ‖ body` names one domain only while no
  separator is a prefix of another. The bodies are attacker-influenced and the separators are not,
  so the twenty-two constants in `hash.rs`, with `crypto.rs`'s `FINGERPRINT_DS` and `ids.rs`'s `TX_SEED_DS`, `CID_DS`, `SEED_DS`, `SALT_DS` and `SOURCE_DS`, are the whole guarantee.
  `no_domain_separator_is_a_prefix_of_another` checks them, and a new separator has to pass it.
- **A party a topology hosts is `name::fingerprint`, and only the fold checks it** (K12).
  `Topology::from_pairs` and `Topology::parse` build a genesis without the fold, so Layer 1 tests
  and genesis fixtures keep plain names. A fixture that folds a `Hosting` or a `PartyKey` needs
  the full id, under the key that creates the party: the host's member key for a local party,
  the party's own key for an external one. `just topology` completes a plain name the same way.
- **The root hash covers the submitters.** §6.3 lists eight things a view holds and the submitters
  are not among them, so §9's checks 5 and 6 read them off the envelope. Binding them into the root
  hash is what makes reading them safe. **It covers the ledger time too** (the ledger time design,
  L2), under `altcanton-root-v2`. A reassignment carries no ledger time, so its root is its own
  form under `altcanton-reassign-root-v1`, and an `InformeeTree` with no `ledger_time` is a
  reassignment's: the mediator recomputes whichever form the tree's presence selects.
- **Authorization is Canton's one-level rule, since 2026-11-30.** The submitters authorize the root
  actions. An exercise's consequences are authorized by its target's signatories and its actors,
  and by nothing inherited from above. `authorization.rs` (Layer 1) and the interpreter both
  follow it, and the interpreter checks as it goes, so conformance (check 3) rejects an internally
  unauthorized subtree. Check 6 (`grounding.rs`) holds only Canton's gap rule, as Canton's
  `AuthorizationValidator` does: for a top below the root, no required authorizer of the top's
  action may be hosted here. It reads no store, no spine step and no declared informee list.
- **`altcanton-sync` depends on `altcanton-validation` and `altcanton-model`.** §10 has the
  mediator recompute every view hash it is given, so the dependency is what that check needs.
- **The workspace carries no clippy warnings**, and `just lint` and CI both hold it there at
  `-D warnings`. The four that stood in `altcanton-ledger`, `altcanton-view` and
  `altcanton-execution`'s tests were nested `if`s, collapsed on 2026-11-30.
- **A crate's own `--lib` unit tests cannot use `altcanton-testkit`**, because that crate depends
  on `altcanton-validation`. A crate inside that dependency, pulling its own dev-dependency back
  in, builds two distinct copies of itself. A fake store built against one copy does not satisfy
  the other's trait. An integration test under `tests/`, a separate compilation unit, escapes it.
  `consistency.rs` sets the precedent of a local fake; `locks.rs`'s own `mod tests` follows it.
- **Never `use altcanton_chain::Orderer;` in a file that calls a generated gRPC client's `submit`
  on an owned client.** Method syntax finds the trait's `&self` method at the `&` autoref step,
  before the generated `&mut self` one, and the call fails with E0061. Name the trait by its full
  path there instead: `altcanton_chain::Orderer::submit(&client, sender, envelopes)`.
- **The Anchor programs are a Cargo workspace of their own, on purpose.** Anchor's release
  profile can live only in a workspace root, and in the root it changes every guest's release
  build. The comment in `solana-programs/ordering/Cargo.toml` gives the full reason. Its
  `Cargo.lock` is committed beside it.
- **The `.so` fixtures reproduce byte for byte on this machine**, across checkout paths and
  across `cargo-build-sbf` 4.1.0 and 4.3.0, under one `CARGO_HOME`.
  **An unchanged hash has two causes here too**: read the `Compiling altcanton-ordering v` line
  before the hash, with the `v`, because the probe's name also matches without it.
- **`anchor build` rewrites `declare_id!`** when `Anchor.toml` does not name the program and
  `target/deploy` holds no keypair, and `--ignore-keys` does not stop it. That is why
  `Anchor.toml` keeps the address, and why `the_three_copies_of_the_program_address_agree` exists.
- **avm installs a Solana CLI per project**, from `Anchor.toml`'s `[toolchain] solana_version`.
  Without that pin, Anchor 1.2.0 gets Solana 3.1.10. **Never run `anchor` outside
  `solana-programs/ordering`**: it switches the machine's active Solana to 3.1.10. `just
  build-program` switches it back, and puts Agave's bin directory on PATH itself.
- **The program's errors are numbered by declaration order**, from 6000, and the tests pin the
  numbers. A new variant goes at the end of `OrderingError`.
- **`scripts/tasks.nu` holds a fourth copy of the ordering program's address**, which
  `just solana-validator` preloads. `the_four_copies_of_the_program_address_agree` reads that file too.
- **`just self-test` checks the scripts' one parser**, the `lsof` reading behind `just surreal`'s
  refusal of a loopback-only listener on port 8000. No suite group runs it.
- **The program's LiteSVM tests run in the workspace group.** They need no validator and no Docker.
- **At `--ticks-per-slot 8` a slot takes about 73 ms, not the 50 ms the design derived.** One
  submit took 2.39 to 2.73 s from call to finalized sequence, and a send that never reached the
  cluster expired after 11.1 to 12.4 s, over five runs on this machine. A loaded machine reads at the top of both ranges.
- **`getSignaturesForAddress` with `until` keeps the counter's order within a slot.** The RPC
  documentation defines no order within a slot, so this is Agave 4.2.2's behaviour. The reader still sorts each pass by sequence, and a hidden order stops it with
  `ReadError::Gap` rather than letting it skip one. An `until` signature the ledger does not hold
  answers error -32020, which the reader reports as `ReadError::LedgerGone`.

## The measurement discipline that keeps paying

- **A conceded gap needs a disposition**: a fix, a test proving it acceptable, or a named accept.
  A gap that changes the design goes to the pilot.
- **A test that cannot fail proves nothing, so prove it fails.** A disabled read arm can drop a
  leaf with no error at all.
- **Write a sabotage row only where the edit that reddens a test is not obvious, and run every
  row you write.** A row on paper settles nothing. Three kinds need a row:
  - **A row the plan predicts green.** It claims that a gap is untested.
  - **A row that settles a claim.** Examples: a hash field that is load-bearing or redundant, an
    assertion that may be a control, or two guards on one condition.
  - **A row over a comparison boundary.** Flip `>` to `>=`. Issue #154 is a boundary no row
    covered.
- **For every other test, ask whether another check enforces the same condition.** If one does,
  deleting either check leaves every test green. Issue #159 is an example.
- **The PR body lists the rows and what each one reddened.**
- **A round-trip test proves nothing about a field whose fixture value equals what a
  dropped-field bug would produce.** A boolean fixed at one value, a `None`, an empty vec, a zero,
  an enum arm no fixture reaches, and a message the fixture never builds all hide a dropped field.
  **Ask what a fixture's every value is, not only which types it names.**
  - **Every singular `bytes` field is self-defending.** `hash_of` and `seed_of` demand exactly
    32 bytes, so a dropped hash fails `CodecError::BadHashLength` before any comparison runs.
  - **A `repeated bytes` field is not.** A dropped field decodes to an empty `Vec`, and `hash_of`
    then runs zero times. Only a non-empty fixture catches it.

## Architecture Notes

**Workspace layout.** Fifteen crates under `crates/`, roughly by layer. The sixteen guest crates are workspace members too, and this table does not list them:

| Crate | Owns |
|---|---|
| `altcanton-model` | The transaction tree, `FieldMap`, contract-id derivation, party ids (`name::fingerprint`, piece 5's K12: `fingerprint`, `PartyId::split`), `canon` (the canonical byte convention every hash goes through), `value` (a payload `Value`, its canonical encoding, the strict decoder and `validate`) and `topology` (a domain's topology ledger: `Member`, `Hosting`, `PartyKey`, `VettedPackage`, `DomainParameters` and `DomainKey` transactions folded into a history that `hosts`, `parties_of`, `members`, `party_keys` (A4b: a key set with a threshold), `owner_member` (A4b: the member that created a local party), `vets`, `vetted_modules`, `ledger_time_tolerance`, `reconciliation_interval` and `topology_key` read as of a sequence, with the fold's checks and `consent`, the keys each transaction needs co-signed), `domain` (`DomainId`, the configured name of one ordering authority), `schema` (#332 U1–U2: a build's `Version` and the strict decoder of its `schema()` export, whose types are `altcanton-contract`'s `schema::Ty`; U3: `check_upgrade` and `check_lineage`, Canton's upgrade rules), and `crypto` (#285 A1–A2: `SigningScheme`, the scheme-tagged `PublicKey` and `Signature`, and the scheme-bound `Fingerprint`; `altcanton-validation::signature::verify` dispatches on the scheme; stage B's ML-DSA-65, RustCrypto's `ml-dsa`, lives in that file alone, with the scheme-agnostic `SigningKey`). A3's `signing_schemes` domain parameter is in `topology`, and its `testing` feature adds `Topology::fold_unchecked`, for a test that wants in one step a state the fold reaches only through several. No I/O. |
| `altcanton-validation` | Layer 1: consistency, authorization, projection. Also 3d's view tree (`view`, `decompose`, `seeds`) and its wire-facing half: `hash` (the four field hashes and the view hash), `spine` (the inclusion spine and §9's check 1), `checks` (§9's checks 4, 5 and 7, piece 5-2's check 0: the request signature and the sender hosting every submitter, and the ledger time design's L5, `check_ledger_time`), `signature` (piece 5-2: the hashes a request, a response, a verdict and a settlement notice are signed over, each binding its domain), `grounding` (§9's check 6), `locks` (the in-flight lock registry and §9's check 8), `informee` (the mediator's tree and its shape checks), `reason` (§7.2's closed reason-code set), `topology` (piece 3: the hash a domain's topology key signs, the ed25519 check, and the broadcast rule before the fold; piece 5: the co-signature check against `consent`), `testing` (behind the `testing` feature: deterministic member keys and signed fixtures for tests), `commitment` (the ACS commitments design's pure half: `LtHash16Blake3`, the per-party and per-participant digests, the record-time grid, period matching and the check a received commitment passes), and `batch` (the Solana ordering design's per-member Merkle commitment, with a salted leaf for every configured member, and its delivery proofs). It carries payloads and reads one in a single place, where `seeds` hashes a create's arguments to re-derive its id. |
| `altcanton-contract` | The contract-author surface: `Template`, `Choice`, `Ledger`, the payload traits, `guest!`. Compiled into every guest, so it stays small and must **never** depend on `altcanton-model`. |
| `altcanton-contract-macros` | `#[template]`, `#[choice]`, `#[derive(Payload)]`. |
| `altcanton-execution` | Layer 2: the Wasmtime host, the interpreter, and `wire.rs`, the trust boundary. Owns `wit/contract.wit`. |
| `altcanton-store` | SurrealDB connection (`StoreConfig`, `SurrealStore`), schema, the `Script` query layer, commit and snapshot reads, and `testing::TestServer` behind the `testing` feature. |
| `altcanton-view` | Layer 3: a participant's project → validate → apply pipeline, and piece 3's topology store: a `TopologyTransaction` node per accepted transaction, written with the watermark, and `rebuild_topology`. |
| `altcanton-proto` | The protobuf wire and its codec. Decoding is the untrusted path. This crate depends on `altcanton-validation`, because its confirmation codec maps that crate's types. |
| `altcanton-chain` | The `Orderer` trait, which assigns a sequence to a batch of envelopes, its error type, and its implementation for the synchronizer's gRPC client. `altcanton-sync` implements it for `SequencerHandle`. The Solana ordering design puts a chain behind the same trait. It holds the ordering program's address and the program's LiteSVM tests, which load the committed `.so`. `altcanton_chain::relay` holds what the Solana ordering design's relay and its members agree on: the bytes each one signs, the member-key map, and the wire's conversions to the batch commitment. `altcanton_chain::solana` holds the Solana submitter, `SolanaOrderer`, and `initialize`. It exists apart from `altcanton-sync` and `altcanton-participant` because both need it and neither may depend on the other. |
| `altcanton-sync`, `altcanton-participant` | The synchronizer and participant processes, and the Layer 3 demo. `altcanton-participant::wallet` and the `altcanton-wallet` binary are an external party's wallet: it recomputes the root hash `Prepare` answers with and signs it for `Execute`. `altcanton-sync::mediator` holds the informee tree's checks, the aggregation, the deadlines and the verdict. `altcanton-sync::relay` holds the Solana ordering design's relay service: it writes a batch to disk before it signs a receipt, serves a member its own leaf and the broadcast leaf, keeps the members' acknowledgements, deletes orphans and compacts ordered batches behind the prune point (#128). `altcanton-sync::on_chain::start` starts a chain domain: the counter, the mediator reading the chain, and the relay. The binary's `--ordering solana` and `altcanton_sync::testing::ChainDomain` both call it. |
| `altcanton-ledger`, `altcanton-testkit` | `validate_and_commit`; proptest generators and a fake store. |
| `altcanton-auth` | Issue #317's API authentication. Stage A2 adds `jwt` (the four verifiers and Canton's audience-based token), `layer` (the tower layer that verifies every call's token before any service sees it) and `rights` (the rights, Canton's containments and `authorize`); the participant's `auth` and `users` modules hold the rights cache and the user service. Stage A3 adds `admin`, the synchronizer's admin token: under `--auth`, `TopologyAdmin` alone admits a token whose user is an `--admin-user`, and the sequencer and relay on the same port take none. Stage A1 holds TLS: the listener's config (TLS 1.3 only, the client CA required on every call or only by `AdminGate` on the admin service), the handshake loop `tls::serve` runs, and the client's `endpoint`, where TLS follows the URL's scheme. Its `rustls` provider is named, never the process default, because `ring` and `aws-lc-rs` both resolve here. |
| `altcanton-bundle` | The overflow guarantee design's O2: a guest's source bundle (its path crates, the WIT, a pruned lockfile, vendored registry sources, the toolchain pin), its `SourceId`, and the offline rebuild that must reproduce the published component byte for byte. The `altcanton-bundle` binary packs, builds and verifies one. |

**Confirmation's three modules.** `altcanton_validation::confirmation` holds the model types,
`altcanton_proto::confirmation` holds the codec, and `altcanton_proto::confirmation_proto` holds
the wire types. The codec imports the model's names bare and reaches the wire's through
`use crate::confirmation_proto as conf;`. A bare-imported wire type is the mistake this convention
prevents.

**The payload boundary.** A payload is a code ref, an optional choice name, and its fields as
one value, whose root is a record. A choice's result is one value too. WIT has no recursive
types, so a value crosses as an arena: a list of nodes, root first, each child after its parent.
`altcanton_model::arena` holds the one shape check (a child after its parent, every node named
exactly once, depth 100, keys once) and builds the value without recursion, and both `wire.rs`
and the client codec map their node types onto it. `altcanton-contract` keeps a copy for the
guest side, because it must never depend on the model. After the shape, `wire.rs` runs
`altcanton_model::value::validate` (every name an identifier, depth 100, 1 MiB, 100,000 nodes,
storable timestamps and dates), rejects a reserved top-level name, and compares the code ref a
caller claims against the one it resolved. The client's protobuf `Value` is the same arena, not
a recursive message, because prost's decoder stops at a recursion limit of 100. A peer's payload
is canonical bytes, run through the strict decoder (`value::decode_fields`).

**A stored payload is its canonical bytes, with a projection beside them.** `created` holds
`create_arguments_canon` and `exercised` holds `choice_argument_canon`, and every read decodes
those strictly. `create_arguments` and `choice_argument` are the projection, in
canton-event-graph-syncer's shapes, for queries and the explorer; nothing reads them back. The
projection stops at `PROJECTION_LEVELS` (64) of nesting, because SurrealDB 4.1.0 never answers
a write of a bound parameter nested 99 levels deep (4.0.1: about 97), and that hang would stop the node.

**Where identity is checked, and where it deliberately is not.** A payload names the type it
came from. Compare that against an independently resolved name wherever both exist — a client
command, a guest's nested exercise, and `fetch`. Two places correctly do not: `create` is an
import, so the payload is the only source; and an export receives a payload the host built from
the code ref it is passing, so comparing them compares a value with itself.

**Storage topology.** No single authoritative graph
exists. Each participant process owns its own SurrealDB database. It stores only the
sub-DAG its hosted parties witness, which is its parties' projection of the
ledger. The global ledger is the union of those projections, and no process holds
it. Layers 1 and 2 assumed one shared graph, so read their docs with that in
mind.

**A participant reads one stream per domain, configured by `--domain` blocks.** A command line
with no `--domain` is the one domain `default`. Every `SequencedMessage` carries the domain that
ordered it, and a stream delivering another domain's stamp stops the node.

**The router picks a request's domain, as Canton's does** (`altcanton-participant::router`, the
router design of 2026-12-03). After interpretation it ranks the domains that host every
submitter on this node and every informee somewhere, by `--priority` first, then by the
reassignments each needs, then by id, and reassigns the inputs that sit elsewhere before ordering.
**Those reassignments are separate, earlier commits**, not part of the transaction, and nothing
rolls them back. A named domain pulls every input to it. An external submitter is never the party
that moves a contract (G6).

**A participant's store is per domain inside.** Each ordering authority numbers
from 0, so the watermark is `counter:['applied_seq', domain]`, a transaction's
record id is `[domain, offset]`, and `transaction` and `created` records carry
`domain`. Layer 1 writes the domain `local`. Offsets compare only within one
domain. `domain` is a reserved payload name.

**A participant's configuration names its database.** `--store-uri` is a `ws://` URL,
`--store-ns` defaults to `altcanton`, `--store-db` and `--store-user` to the node's id, and
`--store-pass` is required. The store signs in as a database user, which `just surreal`
defines for the demos.

`altcanton-view` owns a participant's store and the project → validate → apply
pipeline. It reuses `altcanton-store` for the connection, the schema, the `Script` layer
and snapshot reads, so both layers write the same record and edge shapes.

## Reference

For Canton ledger model semantics, the authoritative source is the Daml/Canton documentation and the Canton ledger model spec. Prefer grounding domain decisions in those definitions over ad hoc interpretations.

**Read Canton's documentation at https://docs.canton.network**, which the project's network
settings allow. Add `.md` to a page's URL for plain text, as in
`https://docs.canton.network/global-synchronizer/reference/security-configuration.md`. The older
docs.digitalasset.com is blocked from cloud sessions, so never report the documentation as
unreachable on that account: read the same page on docs.canton.network. For Canton's code, use a
blob-less sparse clone of `digital-asset/canton`.
