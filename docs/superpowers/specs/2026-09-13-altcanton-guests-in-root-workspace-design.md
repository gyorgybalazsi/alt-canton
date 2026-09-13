# Guest Crates in the Root Workspace — Design

**Goal:** make one rust-analyzer references query, as Claude Code runs it, return every reference
to a symbol that the guest crates use.
**Status:** proposed

**Evidence.** Throwaway spikes on 2026-09-13 measured the approach. Most ran on scratch copies of
`main` at `653ac77`; the proc-macro probe ran on `c503ee1`. Nothing they built is kept. The lint
warning locations, the LSP queries on today's layout and the host builds ran on the canonical
checkout at `172e7c6`. That commit was PR #137's head, and its code and `Cargo.lock` equal `653ac77`.
PRs #136 and #137 have since merged, as `ec0e1a6` and `c503ee1`.

**Revision.** A first version was checked by two fresh-context lenses, and a third lens checked the
repair. They returned 22 findings in total, and each was verified against the repository. The pilot then took four decisions: an explicit
members list, sequencing after PRs #137 and #136, and no dependency downgrade for any guest. The
fourth decision covers macro-expanded code: a documented rule instead of a Testing check. Two
measurements showed that no check could pass.

## Constraints

- rustc 1.98.1, cargo 1.98.1, cargo-component 0.21.1, just 1.58.0. `rust-toolchain.toml` does not
  change in this work.
- The implementation branch starts from `main` at `c503ee1` or later, which contains PRs #136 and
  #137. That commit is the base.
- Resolve the lockfile online. A failed `--offline` resolve rewrote three lockfile entries before it
  exited with an error.
- The root workspace `members` value is exactly `["crates/*", "example-contracts/counter",
  "example-contracts/iou", "example-contracts/disclosure-lib", "example-contracts/disclosure",
  "example-contracts/token-lib", "example-contracts/token", "example-contracts/market",
  "adversarial-guests/probes"]`. The root has no `exclude`.
- No guest manifest keeps a `[workspace]` table. No guest directory keeps a `Cargo.lock`.
- No new dependencies. The root `Cargo.lock` gains `counter-guest`, `disclosure-guest`, `iou-guest`,
  `market-guest`, `probes-guest`, `token-guest` and `wit-bindgen-rt 0.44.0`.
- No guest takes a dependency version lower than its own `Cargo.lock` holds on the base. For each
  shared package, the root lockfile moves to the highest version any guest lockfile holds.
- The six `.wasm` fixtures in `crates/altcanton-execution/tests/fixtures/` all change. They are built
  only at `/Users/gyorgybalazsi/alt-canton`, never in a worktree.
- Pass condition for lint: `just lint` exits 0 at exactly the base's warning locations. On `main`
  today there are seven: `crates/altcanton-execution/tests/conformance.rs:110`,
  `crates/altcanton-ledger/examples/demo.rs:5` and `:7`, `crates/altcanton-ledger/src/lib.rs:28`,
  `crates/altcanton-view/src/pipeline.rs:61` and `:508`, and
  `crates/altcanton-view/tests/e2e_multi_participant.rs:73`. Those seven were measured before PR
  #136 merged, so plan task 1 records the base's list before any change.
- Pass condition for the suite: five groups. The total pass count equals the base's. The workspace
  group gains exactly the count `just test-contracts` gives on the base. The other four groups keep
  the base's counts.
- No Docker test group runs while another session runs one.

## Approach

**The eight guest crates become members of the root workspace, listed by name.** Claude Code starts
rust-analyzer with no configuration, and rust-analyzer then loads the root workspace only. With the
guests as members, it holds one copy of `altcanton-contract`, so one query reaches every caller.

**Measured.** With the guests as root members, `findReferences` on `altcanton_contract::create`
returned 10 locations from the definition, from `counter/src/lib.rs:26` and from
`market/src/lib.rs:52`. The 10 are the definition plus all 9 calls. The server reported no warnings.
On `main` today, the same query from the definition returns 5 locations and misses 5 guest calls.

**What it costs.**
- The root lockfile gains seven entries and raises seven packages by one patch release. Host crates
  use the raised versions too.
- Workspace commands compile the guests for the host. All six component guests already link on
  macOS, measured one by one with `cargo build`.
- The lint recipe needs a separate `-D warnings` pass over the guests, because the workspace line
  cannot carry that flag.
- Adding a guest takes more edits than today. Every guest needs a `members` entry and a place in
  two `-p` lists. A component guest also needs a build line and a `cp` line in `build-contracts`.
- All six fixtures change, so both test groups that read fixtures must run.

### Considered and rejected

- **Members as globs, `example-contracts/*`.** A leftover directory with no manifest under the glob
  broke every cargo command: `failed to load manifest for workspace member`, exit 101. A new guest
  would also join silently while the hardcoded `-p` lint list skips it. The explicit list ignores the
  leftover directory. An unlisted guest then fails loudly with `current package believes it's in a
  workspace when it's not`, exit 101.
- **Let five guests take lower dependency versions.** The pilot rejected it on 2026-09-13.
- **A separate guest workspace with a local rust-analyzer plugin.** Linking both workspaces gave two
  copies of `altcanton-contract`, so only the union of two queries was complete. Claude Code accepts
  `linkedProjects` only from a plugin, and the official `rust-analyzer-lsp` plugin would need
  disabling for this project.
- **A separate guest workspace with no plugin.** Claude Code's server would still load only the root
  workspace, so the LSP tool would see no change.
- **A project `rust-analyzer.toml` with `linkedProjects`.** rust-analyzer rejects the key there:
  `invalid config value: linkedProjects: unexpected field`.
- **No restructure, with a rule to also run `rg` over the guest directories.** References stay
  incomplete for every contract-API symbol, and the rule is prose. On 2026-09-13 an inventory of
  memory found 18 recorded search errors, several of them repeated after a written rule existed.

## Design

### 1. The workspace

**Root `Cargo.toml`.** Replace the two lines

```toml
members = ["crates/*"]
exclude = ["example-contracts", "adversarial-guests"]
```

with the `members` value in Constraints.

**Guest manifests.** Each of the eight manifests loses one comment and the `[workspace]` line after
it. The comment starts `# Its own workspace root, so cargo stops walking up.` and runs three lines.
Six manifests continue "Without this a guest built"; `disclosure-lib` and `token-lib` say "a crate
built" and wrap differently. Every other line stays, including the literal `edition = "2024"`.

The block kept a worktree build from reaching the root manifest's `exclude`. A member needs no such
guard: from `counter`, `token-lib` and `probes`, `cargo locate-project --workspace` printed the root
`Cargo.toml`. Testing check 2 covers all eight.

**Lockfiles.** Delete the eight guest `Cargo.lock` files. Resolve the root lockfile online. Then
raise each shared package to the highest version any guest lockfile held on the base, one
`cargo update -p <package> --precise <version>` per package. `cargo update` accepts `--precise` for
one package per invocation. Measured on `main` at `653ac77`, the raises are:

| Package | Root today | After |
|---|---|---|
| `bitflags` | 2.13.0 | 2.13.1 |
| `memchr` | 2.8.2 | 2.8.3 |
| `proc-macro2` | 1.0.106 | 1.0.107 |
| `quote` | 1.0.46 | 1.0.47 |
| `serde`, `serde_core`, `serde_derive` | 1.0.228 | 1.0.229 |

`cargo update -p serde --precise 1.0.229` moves `serde_core` and `serde_derive` with it. For
`bitflags`, name the 2.x version: `-p bitflags@2.13.0`. After the raises, no guest takes a version
lower than its own lockfile held. `counter`, `iou` and `probes` move up on six packages, and the
other five guests keep every version. PR #136 adds 16 lines to `Cargo.lock`, so plan task 1
recomputes this table on the base.

### 2. The justfile

| Recipe | Change |
|---|---|
| `lint` | The workspace line `cargo clippy --workspace --all-targets` stays. The eight `cd <guest> && cargo clippy --all-targets -- -D warnings` lines become one line: `cargo clippy -p counter-guest -p iou-guest -p disclosure-lib -p disclosure-guest -p probes-guest -p token-lib -p token-guest -p market-guest --all-targets -- -D warnings`. |
| `test-contracts` | The eight `cd <guest> && cargo test` lines become `cargo test -p counter-guest -p iou-guest -p disclosure-lib -p disclosure-guest -p probes-guest -p token-lib -p token-guest -p market-guest`. The recipe stays as a way to run the guest tests alone. It is no longer a suite group. |
| `test` | `test: test-contracts` becomes `test:`. Its `cargo test --workspace` line now runs the guest tests, so the dependency would run them twice. |
| `build-contracts` | The six `cd <guest> && cargo component build --release` lines stay. Each `cp` reads from the root `target/wasm32-wasip1/release/<name>_guest.wasm` instead of `<guest>/target/...`. |

Three justfile comments become false and get rewritten:
- The `lint` comment says the guests "sit outside the workspace, so `cargo clippy --workspace` never
  reaches them". The new comment says the workspace line reaches them without `-D warnings`, and the
  second line holds them to it. Its last line says the seven warnings stand "and the README says so",
  and `README.md` never mentions warnings. The new comment points to `CLAUDE.md` instead.
- The `test-contracts` comment says the guests "sit outside the workspace, so `cargo test
  --workspace` does not reach them". The new comment says the workspace group runs them, and this
  recipe runs them alone.
- The `sabotage` comment says `cargo test -p` "cannot reach" the guests. The conclusion stays: the
  guests remain outside that table. The reason changes: the discovery command reads only
  `crates/*/src`, `crates/*/tests` and `crates/*/examples`.

### 3. Documentation

**`CLAUDE.md`.**
- Commands, the lint line.
  - Old: "clippy over the workspace **and** each of the eight crates outside it. `cargo clippy
    --workspace` does not reach the example contracts."
  - New: "clippy over the workspace, which includes the eight guest crates, plus a `-D warnings`
    pass over those eight."
- Suite: "Run the suite in six groups" becomes "Run the suite in five groups". The
  `just test-contracts` line leaves the block. One sentence says the workspace group runs the guest
  tests, and `just test-contracts` runs them alone.
- Three lines count the workspace's crates. On `main` at `c503ee1` they are `CLAUDE.md:13`, `:18` and
  `:239`, and each says "thirteen". Each will say that its count covers `crates/`, and that the eight
  guest crates are members too.
- "Working in this repo" gains one bullet. The guests are root workspace members, listed by name, so
  rust-analyzer's references reach them. A new guest needs a `members` entry and a place in the
  `lint` and `test-contracts` `-p` lists. A component guest also needs its lines in
  `build-contracts`. Without the `members` entry, cargo refuses to build the guest.
- The same bullet states one limit. `findReferences` returns nothing for a call that macro output
  makes, from a `macro_rules!` body or from a proc macro such as `#[derive(Payload)]`. For such a
  symbol, search the macro's source for the name. Then list the invocation sites with an anchored
  pattern, such as `rg -n '^altcanton_contract::guest!' --glob '*.rs'` or
  `rg -n 'derive\(.*Payload' --glob '*.rs'`.

**`docs/contract-language.md`, lines 307–313.**
- The guest tests sentence.
  - Old: "`just test-contracts` runs them, because the guests sit outside the workspace and
    `cargo test --workspace` does not reach them."
  - New meaning: `cargo test --workspace` runs the guest tests, and `just test-contracts` runs them
    alone.
- The guest manifest sentence.
  - Old: "`Cargo.toml` for a guest is standalone (excluded from the workspace)".
  - New meaning: a guest is a root workspace member, listed by name, with no `[workspace]` table and
    no lockfile. A new guest needs its own `members` entry and a place in two `-p` lists. A component
    guest also needs its lines in `build-contracts`.

**`CHANGELOG.md`.** One entry under `Changed` in `[Unreleased]`.

**Unchanged.** `adversarial-guests/README.md` stays; its line 44 remains true. `HANDOVER.md` stays;
it is rewritten per piece of work.

### 4. Sequencing and coordination

1. PRs #137 and #136 merged on 2026-09-13, as `c503ee1` and `ec0e1a6`. #136 changed `Cargo.lock`,
   `CLAUDE.md`, `HANDOVER.md` and the suite counts.
2. Plan task 1 records the base: its warning locations, its suite counts and its lockfile raises.
3. The implementation branch lives in `/Users/gyorgybalazsi/alt-canton`, not in a worktree. The
   fixture build must run at that path.
4. Before any Docker group runs, ask the `solana-execute` session for a window with no Docker group
   of its own. Run only after it confirms.
5. The second Solana branch adds `just build-program` and a seventh test group. Both edit the
   justfile and the suite list. Whichever branch merges second resolves the conflict.

## Testing

Run the checks in this order.

| # | Check | Passes when |
|---|---|---|
| 1 | Lockfile | `cargo metadata --locked --format-version 1` exits 0. Against the base, the root `Cargo.lock` gains exactly the seven entries in Constraints and raises exactly the packages plan task 1 recorded. `find example-contracts adversarial-guests -name Cargo.lock` prints nothing. |
| 2 | Workspace root | `cargo locate-project --workspace --message-format plain` prints the root `Cargo.toml` from all eight guest directories, in the canonical checkout and in a worktree. |
| 3 | Host build | `cargo build --workspace` exits 0. |
| 4 | Lint | `just lint` exits 0, at exactly the base's warning locations. |
| 5 | Fixtures | At the canonical path, run `find example-contracts adversarial-guests -maxdepth 2 -type d -name target -prune -exec rm -rf {} +` and `rm -rf target/wasm32-wasip1`, then `just build-contracts`. It prints six `Creating component` lines. `git diff --stat -- crates/altcanton-execution/tests/fixtures/` names all six files. `strings crates/altcanton-execution/tests/fixtures/*.wasm \| rg '/Users/'` prints nothing. Commit the six fixtures. Control: `rm -rf target/wasm32-wasip1`, rebuild, see six `Creating component` lines again, and `git status --short -- crates/altcanton-execution/tests/fixtures/` prints nothing. |
| 6 | Suite | The five groups run one at a time, each followed directly by `echo $?`. The counts meet the pass condition in Constraints. `grep 'test result' <log> \| grep -v '0 filtered out'` prints nothing. |
| 7 | Success criterion | The Claude Code LSP tool's `findReferences` on `crates/altcanton-contract/src/lib.rs:97:8` returns the definition plus every call plan task 1 lists by hand. With the design applied to a
scratch copy of `653ac77`, that was 10 locations. The same query at `example-contracts/counter/src/lib.rs:26:27` returns the same set. |

Why check 5 deletes the per-guest `target/` directories: in the canonical checkout, all six old
`<guest>/target/wasm32-wasip1/release/<name>_guest.wasm` files exist and equal the committed
fixtures. A `cp` line left on its old path would copy the old fixture, and nothing else would fail.
Both deletions use `find` and a separate `rm`. Under zsh, a glob that matches nothing aborts the
whole `rm -rf` command, and nothing is deleted. The same applies to `ls` in check 1. The `/Users/` scan
keeps PR #137's claim true. `rust-src` embeds a local path only when a guest
compiles std code with a panic location. A fixture without such a path therefore carries no bytes
from `rust-src`.

`just sabotage` does not run. It mutates the `create_args` and `exercise_args` helpers under
`crates/*`, never a fixture, and its discovery does not reach the guests.

**When a check fails.**
- Check 1 shows any other lockfile change: re-resolve online from a clean tree, then compare again.
- Check 4 shows a new warning location: stop and report it. Do not accept an extra location.
- Check 5 names fewer than six fixtures: stop. A `cp` line still reads an old per-guest path.
- Check 5 finds a `/Users/` path: stop. A guest now compiles std code with a panic location, and
  `rust-src` embeds its local path.
- Check 6 fails a test after the fixture rebuild: the restructure changed behaviour, and the
  debugging rules apply. Never commit the old fixtures back to get a green run.
- Check 6 counts differ from the pass condition: read which crate's result line moved before drawing
  any conclusion. A test that spawns a child test binary inflates the sum.

## Open questions and accepted gaps

- **Follow-up, owned by the pilot:** a dependency upgrade after this work merges. The targeted form
  is `cargo update -p wasip2 -p libredox`, which reaches only non-host targets. The general form is
  `cargo update`, which moves guest dependencies and therefore the fixtures.
- **Assigned to plan task 1:** the base's warning locations, suite counts and lockfile raises, and
  check 2 in a worktree.
- **Measured, and accepted by the pilot on 2026-09-13:** `findReferences` does not return calls that
  macro output makes, whatever the workspace layout. On a scratch copy with this design
  applied, `altcanton_contract::count_pair` (`crates/altcanton-contract/src/guest.rs:31`) returned
  its definition, the `lib.rs:2` re-export and three unit-test calls. It returned none of its three
  uses in the `guest!` body (`guest.rs:300`, `:312`, `:319`), and none of the five guests that
  expand `guest!`. `party_strings` behaved the same way. A proc macro behaves the same way: on
  `c503ee1`, `PayloadField::to_leaf` (`payload.rs:87`) returned its definition, five hand-written
  impls and five unit-test calls. It returned none of the 22 `#[derive(Payload)]` sites in the guests.
  The pilot accepted the `macro_rules!` result; the proc-macro result extends it and needs the pilot's
  confirmation. The disposition is the `CLAUDE.md` rule in Design §3, not a check.
- **Caveat for the PR description:** each existing checkout keeps its old `<guest>/target/`
  directories after the switch. Check 5 deletes them on the canonical checkout. Other checkouts
  should delete them locally with
  `find example-contracts adversarial-guests -maxdepth 2 -type d -name target -prune -exec rm -rf {} +`.
