# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project Goal

`alt-canton` is an **alternative implementation of the Canton ledger model** built in **Rust**, using **Neo4j** as the underlying store. The Canton ledger model describes a multi-party, privacy-aware distributed ledger: contracts, parties, sub-transactions, and the causality/authorization rules that govern how transactions commit across participants. This project re-implements that model. From Layer 3 onward it runs as **independent OS processes** — participant nodes and a synchronizer — communicating over a **real gRPC transport**; that transport is deliberately minimal and local (plaintext localhost, no TLS/auth/service-discovery/production hardening). The focus remains the Canton **ledger model**, not a production networking stack.

The graph database choice is central: Canton's data (contracts, their creation/archival, exercise trees, and the causal ordering between them) is naturally a directed graph, and Neo4j is intended to make that structure explicit rather than encoding it in relational tables.

## Key Decisions

- **Multi-crate Cargo workspace** — thirteen focused crates under `crates/` rather than one, plus the eight guest crates as members. See Architecture Notes for what each owns.
- **`neo4rs` with a typed query layer** — Neo4j access goes through the `neo4rs` async driver, wrapped in a typed query layer so callers work with domain types rather than raw Cypher strings and untyped rows. Cypher is confined to that layer.

## Status

**Layers 1, 2 and 3 are built and merged.** Thirteen crates under `crates/`, eight guest crates, three layers, and a Layer 3 demo
that runs two participant processes against a real gRPC synchronizer. The payload encoding
went typed in PRs #48 and #49. The Solana ordering program and its test probe sit under `solana-programs/ordering/`, in a Cargo workspace of its own.

This file holds what stays true. No file in the repo holds the open work or what the last
session did. The history of a piece of work lives in its pull request's body and in
`CHANGELOG.md`. The sabotage table, which says which tests can fail, lives in
`docs/sabotage.md`.

## Commands

Verified, not aspirational. `cargo xtask` lists the full set, and `xtask/src/main.rs` holds it.
The alias lives in `.cargo/config.toml`, and cargo finds it only from inside the repository. Without
a `cd`, run `cargo run --manifest-path <repo>/Cargo.toml -p xtask -- <task>`. The task moves itself
to the repository root.

- Build: `cargo build --workspace`
- Lint: `cargo xtask lint` — clippy over the workspace, which includes the eight guest crates, plus a
  `-D warnings` pass over those eight and one over the Anchor programs.
- Guest fixtures: `cargo xtask build-contracts` — builds the six WASM components and copies them
  into `crates/altcanton-execution/tests/fixtures/`.
- Program fixtures: `cargo xtask build-program` — builds the ordering program and its test probe with Anchor and copies
  both `.so` files into `crates/altcanton-chain/tests/fixtures/`. It needs avm, anchor-cli 1.2.0 and
  Agave 4.2.2; the first run installs Agave itself.
- Layer 3 demo: `cargo xtask demo-layer3-up` for the gRPC ordering, or
  `cargo xtask demo-layer3-up solana` for the Solana one. Stop it with
  `pkill -f demo_layer3 && cargo xtask neo4j-layer3-stop`, and add
  `&& cargo xtask validator-stop` after a solana run.
- Sabotage table: no task regenerates it any more. `docs/sabotage.md` holds its last reading and
  says how to restore the task from git.

**Run the suite in seven groups, never one command.** Five need Docker, and running two
Docker groups at once produces `WaitContainer(StartupTimeout)` failures that read like code
faults. The sixth needs a Solana validator, and the seventh needs both:

```sh
cargo test --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger --exclude altcanton-participant
cargo test -p altcanton-participant -- --test-threads=1
cargo test -p altcanton-store -- --test-threads=3
cargo test -p altcanton-view  -- --test-threads=3
cargo test -p altcanton-ledger
cargo test -p altcanton-chain --test solana_orderer --test chain_reader -- --ignored
cargo test -p altcanton-participant --test chain_resume -- --ignored --test-threads=1
```

**The sixth group runs two binaries, each with its own validator, one after the other.**
`solana_orderer.rs` tests the submitter and `chain_reader.rs` the reader.

**The seventh group needs a validator and Docker at once**, which is why no other group holds
it. It orders 1001 sequences, which took 22.6 s when measured on 2026-09-20, and applies them
through two Neo4j containers, one per participant.

**The validator group's tests are `#[ignore]`d**, so the workspace group compiles them and runs
none. It reports them as ignored. `--ignored` runs exactly those. The group needs
`solana-test-validator` 4.2.2 on PATH, and the harness refuses any other version.

**One validator runs per test binary, and a shell watchdog stops it.**
`crates/altcanton-chain/src/testing.rs`, behind that crate's `testing` feature, starts it once and
shares it, and a failed start fails every test with the same cause rather than
starting another. Each test isolates itself with a fresh relay key, because the counter's address
derives from that key. A static is never dropped, so a watchdog shell polls the test binary's pid,
and kills the validator and deletes its ledger after the binary exits. It ignores SIGINT, so a
Ctrl-C does not stop it first. Measured 2026-09-17: cleanup took 0.6 s after a normal exit, under
4 s after a `kill -9` of the binary, and 15 to 20 s after a SIGINT to the whole process group. After
a killed run, wait 30 s and check `pgrep -fl solana-test-validator`; the watchdog's own command
line also matches that pattern.

**The workspace group runs the eight guest crates' tests too.** `cargo xtask test-contracts` runs them
alone, and it is not a suite group.

**`altcanton-participant` runs at one thread.** Its `tests/apply_loop.rs` starts a Neo4j
container per test, and six tests now do. Left in the workspace group they run in parallel,
which is the startup-timeout failure above.

**Sum the counts with a whole-line pattern.** `rg -o '^test result: ok\. [0-9]+ passed'`.
An `awk` field split undercounts, because a crate runs several targets, and a quietly low
count looks exactly like tests that were lost.

**A test that spawns a child test binary inflates that sum, and nothing warns you.** A child
runs libtest too, so it prints its own `test result: ok. 1 passed` line, and with inherited
stdio that line joins the log the recipe above reads.
`compile_cache.rs`'s two-process cache test hit this and read 325 where the truth was 323.
Pipe a child's streams rather than inheriting them, and keep the output for the failure
message with `wait_with_output()`. To check a run for the fault, look for a result line whose
filtered count is not zero: `rg 'test result' <log> | rg -v '; 0 filtered out;'` must come
back empty. Keep the semicolons: a bare `0 filtered out` also matches `10 filtered out`.

## Working in this repo

- **Every `§N` in this repo names the 3d design spec**,
  `docs/superpowers/specs/2026-08-24-altcanton-3d-confirmation-mediator-design.md`, which runs
  `## 1.` to `## 20.`. **`Task N` names a plan.** Plans carry no §-numbered sections.
- **No CI exists**, and **Copilot review is unavailable** on this repo. Every quality claim rests
  on a local run whose output you paste.
- **The global Branch Protection rules cannot hold here.** GitHub refuses branch protection and
  rulesets on this free private repo, with a 403 for both. The only gate is a local `pre-push`
  hook in `~/.config/git/hooks-personal/`. It refuses a direct push to `main`, and
  `ALLOW_MAIN_PUSH=1` overrides it. No approvals, CI or signed commits exist.
- **A public interface is not gated here.** The global rule to ask before changing one does not
  apply, because nothing outside this repo consumes the code. Change the signature and fix every
  in-repo caller. Ask the pilot about scope, such as whether a sub-project is in or out. Revisit
  this rule when the code gains an outside consumer. The pilot decided this on 2026-08-22.
- **A docs-only PR merges with no `CHANGELOG.md` entry.** The CHANGELOG records what the software
  does differently, and a design amendment changes no behaviour. A PR that touches any crate
  gets an entry that names the crates, the defect, and the measurement behind the fix.
- **A squash merge builds its body from the branch's commit messages, not the PR body.** Each
  subject arrives `*`-prefixed. Every commit message therefore reaches `main`, closing keywords
  included, so write each one with care.
- **The build is reproducible at one path.** A forced rebuild of all six fixtures, with six
  `Creating component` lines proving it ran, produced identical bytes. **An unchanged hash has
  two causes** — a second `cargo xtask build-contracts` with no source change printed *zero* of those
  lines and the hashes matched, which measured nothing.
- **`altcanton-contract` is a path dependency of every guest**, so editing it moves fixtures for
  guests whose own source never changed. Adding `From<&str> for PartyId` moved all six. The guests
  also resolve from the root `Cargo.lock`, so updating a package they depend on, such as `serde`,
  can move them too.
- **`rust-src` and `rust-analyzer` are in the components list, for the LSP tool.** rustup
  installs both with the pin, so a bump carries them to every machine.
- **`rust-src` moves a fixture only under one condition.** The guest must compile inlined std
  code that can panic, such as `str::split`. rustc then embeds the local std path instead of
  `/rustc/<hash>/`. Today's six guests compile none, so their bytes do not change. Issue #30
  carries the measurement.
- **The demo rebuilds the fixtures, silently.** `cargo xtask demo-layer3-up` runs `cargo xtask
  build-contracts` as its second-to-last step. At this checkout's path, under the pin, the
  rebuild reproduces the committed bytes. Six modified `.wasm` files after a demo run mean the
  path, the pin, the root `Cargo.lock` or the guest source differs from the commit's. Restore them
  with `git checkout -- crates/altcanton-execution/tests/fixtures/`. Never commit them.
- **Never run `cargo clippy --fix` on `altcanton-contract`.** It rewrites `guest!`'s
  `crate::bindings` to `$crate::bindings`, which breaks every guest.
- **A green `cargo test -p altcanton-contract` does not prove the macro compiles in a guest.**
  Only `cargo xtask build-contracts` catches drift from wit-bindgen's real output.
- **The guest crates are root workspace members, listed by name.** rust-analyzer's references
  then reach every guest: one `findReferences` on `altcanton_contract::create` returns all its
  calls. A new guest needs a `members` entry in the root `Cargo.toml` and an entry in `GUESTS` in
  `xtask/src/main.rs`, which `lint` and `test-contracts` read. A component guest also needs a row
  in `COMPONENTS`, which `build-contracts` reads. Without
  the `members` entry, cargo refuses to build the guest.
- **`findReferences` misses calls that `guest!` and `#[derive(Payload)]` make.** The global
  `CLAUDE.md` gives the rule. Here, the anchored patterns are
  `rg -n '^altcanton_contract::guest!' --glob '*.rs'` and `rg -n 'derive\(.*Payload' --glob '*.rs'`.
- **`guest!`'s rejections are tested.** `crates/altcanton-contract/tests/ui/` holds one case per
  rejection, all sharing one `#[test]`. Regenerate with `TRYBUILD=overwrite cargo test -p
  altcanton-contract --test compile_fail`, and **read the diff**. In PR #49 every change was
  a line-number shift: no message changed and no case gained a second error, which is what says
  each case still isolates its own guard.
- **`#[derive(Payload)]` implements `ToPayload` *and* `ChoiceResult`**, and both declare
  `from_leaves`. A bare `T::from_leaves` is an E0034 ambiguity on every derived type. Qualify it.
- **The two `scalar_to_bolt` copies are still duplicated**, and they differ in style. Both gained
  a `Timestamp` arm. Spec §19.1 decision 1 covers the dedup.
- **Logging is `tracing`, and the stream is JSON on stderr.** `RUST_LOG` selects the level and
  the default is `info`, so an unconfigured run reports what each node did as well as what went
  wrong. A node that says nothing did nothing. Each binary builds its own subscriber inline in
  `main`; there is no shared helper, and the three copies are identical.
- **The demo's narration is stdout; the events are stderr.** In a terminal the two interleave.
  `cargo xtask demo-layer3-up 2>/dev/null` reads the story alone; `1>/dev/null` reads the events alone.
- **A span is a convenience, not a guarantee of identity. The field is the guarantee.** Every
  event that has a node in scope carries `node` as a field of its own — at every level, not
  only WARN and ERROR — `altcanton-view`'s included, which is why `ParticipantStore` holds the node it belongs to. A filter that names
  targets disables every target it does not name: under `RUST_LOG=altcanton_view=debug` the
  apply loop's span is not recorded at all, and an event relying on it arrives anonymous.
  `altcanton-view/tests/pipeline.rs` pins exactly that case.
- **All three identity spans — `sequencer`, `participant`, `submit` — are `error_span!`,
  deliberately. Do not lower them.** A span's level says when it should be *recorded*, and a
  node's identity is significant whenever anything is, so no *level* filter drops one. Three
  review rounds found anonymous events because these spans sat lower.
- **The default cuts `neo4rs` to WARN, and must not cut it further.** That target talks at INFO
  about its connection pool — eight lines per demo run about pool sizes and new connections, none
  of them about the ledger. Cutting to WARN drops those and keeps every warning it raises,
  including the two that matter: a store URI's embedded credentials being ignored, and its path
  being ignored. An earlier revision used `neo4rs=error` and lost both. The directive applies only
  when `RUST_LOG` is unset, so the variable stays authoritative.
- **Two lines can reach stderr without being JSON.** A config error, or a synchronizer whose
  mediator stopped, leaves `main` with an `Err`, and Rust's `Termination` writes `Error: <Debug>`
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
- **The wasm compilation cache is on, process-wide, and its directory is wasmtime's default.**
  `ComponentRegistry::new` (`altcanton-execution::host`) compiles every guest through one cache,
  shared across the process behind a `OnceLock`. The design measured a cold run at 1346 ms over
  the six fixtures and a warm one at 55 ms, at `703c1ee`. This branch reproduced the same shape
  at its own commit. It measured 1.476 s cold and 57.0 ms warm, over the six fixtures, at
  `1af24a1` on Darwin 25.5.0 arm64. `cargo xtask build-contracts` rewrites every fixture's bytes, so it
  makes the next run cold again.
- **`altcanton-validation` now carries the view tree.** A `View`'s `inputs` are the core's own.
  Its `inputs_deep` are the subtree's — its own `inputs` plus every subview's, deduplicated by
  contract id. Re-interpreting a core runs the whole subtree below it, so conformance uses
  `inputs_deep`, not `inputs`.
- **A commit subject in this repository runs to about 70 characters, not the 50 a generic guide
  gives.** Measured across 180 recent subjects: they span 21–75 characters, clustered at 50–70.
  Recent subjects also drop the `fix:`/`docs:` conventional-commit prefixes older ones carry.
- **`altcanton-validation` owns the view hash, and `altcanton-model` owns the byte convention under
  it.** `canon.rs` holds the length-prefixed writer `ids.rs` set the convention for, and every hash
  in the project goes through it. Two implementations that disagree there compute different view
  hashes, and every participant then rejects every view.
- **A domain separator carries no length prefix**, so `DS ‖ body` names one domain only while no
  separator is a prefix of another. The bodies are attacker-influenced and the separators are not,
  so the ten constants in `hash.rs` are the whole guarantee.
  `no_domain_separator_is_a_prefix_of_another` checks them, and a new separator has to pass it.
- **The root hash covers the submitters.** §6.3 lists eight things a view holds and the submitters
  are not among them, so §9's checks 5 and 6 read them off the envelope. Binding them into the root
  hash is what makes reading them safe.
- **Check 6 grounds a party against ancestor views the recipient holds in full.** It never grounds
  against a spine step. A step carries `informee_hash`, and nothing reads a party out of a hash.
  The check concedes for a party this participant does not host. §18.6 bounds that concession.
- **`altcanton-sync` depends on `altcanton-validation` and `altcanton-model` now.** §10 has the
  mediator recompute every view hash it is given, so the dependency is what that check needs.
- **`altcanton-sync`'s own clippy gate cannot use `--all-targets`.**
  `cargo clippy -p altcanton-sync --all-targets -- -D warnings` builds that crate's tests. Those
  tests dev-depend on `altcanton-participant`, which depends on `altcanton-ledger` and
  `altcanton-view`. Both carry the seven pre-existing warning locations this repo already had. The
  gate that holds is `cargo clippy -p altcanton-sync -- -D warnings`, plus the workspace-wide
  location count.
- **A crate's own `--lib` unit tests cannot use `altcanton-testkit`**, because that crate depends
  on `altcanton-validation`. A crate inside that dependency, pulling its own dev-dependency back
  in, builds two distinct copies of itself. A fake store built against one copy does not satisfy
  the other's trait. An integration test under `tests/`, a separate compilation unit, escapes it.
  `consistency.rs` sets the precedent of a local fake; `locks.rs`'s own `mod tests` follows it.
- **Never `use altcanton_chain::Orderer;` in a file that calls a generated gRPC client's `submit`
  on an owned client.** Method syntax finds the trait's `&self` method at the `&` autoref step,
  before the generated `&mut self` one, and the call fails with E0061. Name the trait by its full
  path there instead: `altcanton_chain::Orderer::submit(&client, sender, envelopes)`. Measured on
  `sequencing_grpc.rs` and `apply_loop.rs` while planning the first Solana branch.
- **The Anchor programs are a Cargo workspace of their own, on purpose.** Anchor's release
  profile can live only in a workspace root. In the root it changes every guest's release build,
  and it moved `counter_guest.wasm`'s bytes when measured on 2026-09-15. No crate there shares a
  symbol with the root workspace, and its `Cargo.lock` is committed beside it.
- **The `.so` fixtures reproduce byte for byte on this machine.** Three checkout paths, and
  `cargo-build-sbf` 4.1.0 and 4.3.0, gave one hash, measured 2026-09-15 under one `CARGO_HOME`.
  **An unchanged hash has two causes here too**: read the `Compiling altcanton-ordering v` line
  before the hash, with the `v`, because the probe's name also matches without it.
- **`anchor build` rewrites `declare_id!`** when `Anchor.toml` does not name the program and
  `target/deploy` holds no keypair, and `--ignore-keys` does not stop it. That is why
  `Anchor.toml` keeps the address, and why `the_three_copies_of_the_program_address_agree` exists.
- **avm installs a Solana CLI per project**, from `Anchor.toml`'s `[toolchain] solana_version`.
  Without that pin, Anchor 1.2.0 gets Solana 3.1.10. **Never run `anchor` outside
  `solana-programs/ordering`**: it switches the machine's active Solana to 3.1.10. `cargo xtask
  build-program` switches it back, and puts Agave's bin directory on PATH itself.
- **The program's errors are numbered by declaration order**, from 6000, and the tests pin the
  numbers. A new variant goes at the end of `OrderingError`.
- **`cargo xtask` builds itself before it runs**, so it waits whenever another cargo process or
  rust-analyzer holds the lock on `target/`. On an unchanged tree the build takes 0.3 s. After an
  edit to the root `Cargo.toml`, rust-analyzer re-checks the whole workspace and the wait ran to
  minutes, measured 2026-09-18.
- **The program's LiteSVM tests run in the workspace group.** They need no validator and no Docker.
- **At `--ticks-per-slot 8` a slot takes about 73 ms, not the 50 ms the design derived.** One
  submit took 2.39 to 2.73 s from call to finalized sequence, and a send that never reached the
  cluster expired after 11.1 to 12.4 s. Measured 2026-09-17 and 2026-09-18 on this machine, over
  five runs. A loaded machine reads at the top of both ranges.
- **`getSignaturesForAddress` with `until` keeps the counter's order within a slot.** Six orders
  submitted at once landed in one slot. A reader resumed after any one of them received exactly the
  rest. The RPC documentation defines no order within a slot, so this is Agave 4.2.2's behaviour,
  measured 2026-09-19. The reader still sorts each pass by sequence, and a hidden order stops it with
  `ReadError::Gap` rather than letting it skip one. An `until` signature the ledger does not hold
  answers error -32020, which the reader reports as `ReadError::LedgerGone`.

## The measurement discipline that keeps paying

- **A conceded gap needs a disposition** — a fix, a test proving it acceptable, or a named
  accept. The payload-encoding plan's eleven defects each got one, and the three that changed
  the design went to the pilot.
- **Review after the code, as well as verifying the plan before it.** Verification reads a
  document; review executes the thing. On PR #49 they found different classes, and review found
  five defects the verification pass could not have.
- **A test that cannot fail proves nothing, so prove it fails.** The timestamp read arm is the
  case worth remembering: with it disabled the leaf vanishes and *nothing errors*.
- **Write a sabotage row only where the edit that reddens a test is not obvious, and run every
  row you write.** A row on paper settles nothing. Plan 3.1 wrote and ran 54 rows in 68 runs, and
  every row went red or green as the plan predicted. Three kinds need a row:
  - **A row the plan predicts green.** It claims that a gap is untested. Plan 3.1 predicted seven
    such rows, and they named four untested crash-consistency steps before the code existed.
  - **A row that settles a claim.** Examples: a hash field that is load-bearing or redundant, an
    assertion that may be a control, or two guards on one condition.
  - **A row over a comparison boundary.** Flip `>` to `>=`. On 2026-09-19, cargo-mutants found
    `resolve`'s expiry boundary unpinned, and no row had covered it. That is issue #154.
- **For every other test, ask whether another check enforces the same condition.** If one does,
  deleting either check leaves every test green. `resolve`'s Finalized guard is an example:
  `sequence_of` also reads at finalized, so the guard can become `true` unnoticed. Issue #159
  carries it.
- **The PR body lists the rows and what each one reddened.**
- **An unchanged hash has two causes**, and PR #49 hit the second one. Read the build log
  before reading the hash.
- **Never append a command after the one being measured.**
- **Proving a claim can show that its consumer is wrong.** On 3d, obligation 3 proved that a
  view's confirming parties equal the authorization scope increment. The proof succeeded and
  then showed the check consuming it quantified over the wrong set. **Name a claim before you
  argue it**, because "the lemma holds and its caller does not" is only sayable about a claim
  with a name.
- **A gap-finding pass converges when the finds change character, not when they stop.** Fifteen
  rounds on the 3d design ran contradictions, then gaps, then refinements. Past that point a
  reader cannot tell a real finding from a plausible one, and the next real defect comes from a
  compiler.
- **Stage new files by name.** `git status --short | grep -v '^??'` drops untracked files, so a
  new test file goes missing while every edited file is staged. It happened on PR #49: a commit
  described a test file it did not contain.
- **A round-trip test proves nothing about a field whose fixture value equals what a
  dropped-field bug would produce.** PR A's most expensive lesson, and it produced five defects:
  a codec arm no fixture reached (`CoreKind::Fetch`); `CountedResponse.approve` where the only
  fixture was `false`; `ViewResponse.reason` where the only fixture was `None`;
  `ViewResponse.approve` where every fixture was `true`; `Create.observers` where the only
  fixture was an empty vec. Each was invisible to sabotage until its fixture carried both states.
  The one exception worth remembering: **every singular `bytes` field is self-defending
  regardless of fixture**, because `hash_of` and `seed_of` demand exactly 32 bytes, so a dropped
  hash fails `CodecError::BadHashLength` before any comparison runs. **A `repeated bytes` field
  does not share that exception.** Decoding maps `hash_of` over each element in the list. A
  dropped field decodes to an empty `Vec`, and `hash_of` then runs zero times. Only a non-empty
  fixture catches a dropped `repeated bytes` field.
- **A zero is the same trap as an empty vec, and so is a message the fixture never builds.** The
  review pass after PR A's code found two more instances of the bullet above. `conf::Subview`
  reached neither encoder nor decoder, because `envelope_for` sends a maximal view whole and the
  fixture's maximal view had no subviews. Every `Anchor` in that fixture also read `{0, 0}`, and
  a dropped `uint32` decodes back to zero. **Ask what a fixture's every value is, not only which
  types it names.** A field whose fixture value is the type's default proves nothing, whatever
  the type.

## Architecture Notes

**Workspace layout.** Thirteen crates under `crates/`, roughly by layer. The eight guest crates are workspace members too, and this table does not list them:

| Crate | Owns |
|---|---|
| `altcanton-model` | The transaction tree, `FieldMap`, contract-id derivation, `canon` (the canonical byte convention every hash goes through) and `topology` (the party-to-participant map). No I/O. |
| `altcanton-validation` | Layer 1: consistency, authorization, projection. Also 3d's view tree (`view`, `decompose`, `seeds`) and its wire-facing half: `hash` (the four field hashes and the view hash), `spine` (the inclusion spine and §9's check 1), `checks` (§9's checks 4, 5 and 7), `grounding` (§9's check 6), `locks` (the in-flight lock registry and §9's check 8), `informee` (the mediator's tree and its shape checks), `reason` (§7.2's closed reason-code set), and `batch` (the Solana ordering design's per-member Merkle commitment, with a salted leaf for every configured member, and its delivery proofs). It carries payloads and reads one in a single place, where `seeds` hashes a create's arguments to re-derive its id. |
| `altcanton-contract` | The contract-author surface: `Template`, `Choice`, `Ledger`, the payload traits, `guest!`. Compiled into every guest, so it stays small and must **never** depend on `altcanton-model`. |
| `altcanton-contract-macros` | `#[template]`, `#[choice]`, `#[derive(Payload)]`. |
| `altcanton-execution` | Layer 2: the Wasmtime host, the interpreter, and `wire.rs`, the trust boundary. Owns `wit/contract.wit`. |
| `altcanton-store` | Neo4j connection, graph schema, commit and snapshot reads. |
| `altcanton-view` | Layer 3: a participant's project → validate → apply pipeline. |
| `altcanton-proto` | The protobuf wire and its codec. Decoding is the untrusted path. This crate depends on `altcanton-validation`, because its confirmation codec maps that crate's types. |
| `altcanton-chain` | The `Orderer` trait, which assigns a sequence to a batch of envelopes, its error type, and its implementation for the synchronizer's gRPC client. `altcanton-sync` implements it for `SequencerHandle`. The Solana ordering design puts a chain behind the same trait. It holds the ordering program's address and the program's LiteSVM tests, which load the committed `.so`. `altcanton_chain::relay` holds what the Solana ordering design's relay and its members agree on: the bytes each one signs, the member-key map, and the wire's conversions to the batch commitment. `altcanton_chain::solana` holds the Solana submitter, `SolanaOrderer`, and `initialize`. It exists apart from `altcanton-sync` and `altcanton-participant` because both need it and neither may depend on the other. |
| `altcanton-sync`, `altcanton-participant` | The synchronizer and participant processes, and the Layer 3 demo. `altcanton-sync::mediator` holds the informee tree's checks, the aggregation, the deadlines and the verdict. `altcanton-sync::relay` holds the Solana ordering design's relay service: it writes a batch to disk before it signs a receipt, and serves a member its own leaf and the broadcast leaf. |
| `altcanton-ledger`, `altcanton-testkit` | `validate_and_commit`; proptest generators and a fake store. |

**Confirmation's three modules.** `altcanton_validation::confirmation` holds the model types,
`altcanton_proto::confirmation` holds the codec, and `altcanton_proto::confirmation_proto` holds
the wire types. The codec imports the model's names bare and reaches the wire's through
`use crate::confirmation_proto as conf;`. A bare-imported wire type is the mistake this convention
prevents.

**The payload boundary.** A payload is a code ref, an optional choice name, and a flat list of
named scalar leaves. A guest builds its own leaves, so the host validates what arrives:
`crates/altcanton-execution/src/wire.rs` rejects an empty leaf name, a dot, and a duplicate,
and compares the code ref a caller claims against the one it resolved. Payloads do not nest.

**Where identity is checked, and where it deliberately is not.** A payload names the type it
came from. Compare that against an independently resolved name wherever both exist — a client
command, a guest's nested exercise, and `fetch`. Two places correctly do not: `create` is an
import, so the payload is the only source; and an export receives a payload the host built from
the code ref it is passing, so comparing them compares a value with itself.

**Storage topology (settled in Layer 3, 3b).** No single authoritative graph
exists. Each participant process owns its own Neo4j database. It stores only the
sub-DAG its hosted parties witness, which is its parties' projection of the
ledger. The global ledger is the union of those projections, and no process holds
it. Layers 1 and 2 assumed one shared graph, so read their docs with that in
mind.

`altcanton-view` owns a participant's store and the project → validate → apply
pipeline. It reuses `altcanton-store` for the Neo4j connection, the graph schema,
and snapshot reads, so both layers write the same node and edge shapes.

## Reference

For Canton ledger model semantics, the authoritative source is the Daml/Canton documentation and the Canton ledger model spec. Prefer grounding domain decisions in those definitions over ad hoc interpretations.
