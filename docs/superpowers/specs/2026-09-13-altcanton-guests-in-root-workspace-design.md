# Guest Crates in the Root Workspace — Design

**Goal:** make one rust-analyzer references query, as Claude Code runs it, return every reference
to a symbol that the guest crates use.
**Status:** proposed

**Evidence.** Two throwaway spikes on 2026-09-13 measured the approach. Both ran on scratch copies of
`main` at `653ac77`, and nothing they built is kept. The remaining measurements ran on the canonical
checkout at `172e7c6`, which has the same code as `main`. They cover the LSP queries on today's
layout, the lint warning locations, the host builds and the lockfile comparison.

## Constraints

- rustc 1.98.1, cargo 1.98.1, cargo-component 0.21.1, just 1.58.0. `rust-toolchain.toml` does not
  change in this work.
- The implementation branch starts from a `main` that contains PR #137.
- No new dependencies. The root `Cargo.lock` gains exactly seven entries and loses none:
  `counter-guest 0.1.0`, `disclosure-guest 0.1.0`, `iou-guest 0.1.0`, `market-guest 0.1.0`,
  `probes-guest 0.1.0`, `token-guest 0.1.0` and `wit-bindgen-rt 0.44.0`.
- Resolve the lockfile online. A failed `--offline` resolve rewrote three lockfile entries before it
  exited with an error.
- The root workspace `members` value is exactly
  `["crates/*", "example-contracts/*", "adversarial-guests/probes"]`. The root has no `exclude`.
- No guest manifest keeps a `[workspace]` table. No guest keeps a `Cargo.lock`.
- The six `.wasm` fixtures in `crates/altcanton-execution/tests/fixtures/` change. They are built
  only at `/Users/gyorgybalazsi/alt-canton`, never in a worktree.
- `just lint` exits 0 at exactly these seven warning locations:
  `crates/altcanton-execution/tests/conformance.rs:110`, `crates/altcanton-ledger/examples/demo.rs:5`
  and `:7`, `crates/altcanton-ledger/src/lib.rs:28`, `crates/altcanton-view/src/pipeline.rs:61` and
  `:508`, and `crates/altcanton-view/tests/e2e_multi_participant.rs:73`.
- The suite runs in five groups and totals 673 passed, 0 failed, 5 ignored. The workspace group
  counts 522, `altcanton-participant` 99, `altcanton-store` 18, `altcanton-view` 28 and
  `altcanton-ledger` 6.
- No Docker test group runs while another session runs one.

## Approach

**The eight guest crates become members of the root workspace.** Claude Code starts rust-analyzer
with no configuration, and rust-analyzer then loads the root workspace only. With the guests as
members, it holds one copy of `altcanton-contract`, so one query reaches every caller.

**Measured.** With the guests as root members, `findReferences` on `altcanton_contract::create`
returned 10 locations from the definition, from `counter/src/lib.rs:26` and from
`market/src/lib.rs:52`. The 10 are the definition plus all 9 calls. The server reported no warnings.
On `main` today, the same query from the definition returns 5 locations and misses 5 guest calls.

**What it costs.**
- The root lockfile gains seven entries. Every guest drops at least one dependency by one patch
  release, to a version the root lockfile already pins.
- Workspace commands compile the guests for the host. All six component guests already link on
  macOS, measured one by one with `cargo build`.
- The lint recipe needs a separate `-D warnings` pass over the guests, because the workspace line
  cannot carry that flag.
- All six fixtures change, so both test groups that read fixtures must run.

### Considered and rejected

- **A separate guest workspace with a local rust-analyzer plugin.** Linking both workspaces gave two
  copies of `altcanton-contract`, so only the union of two queries was complete. Claude Code accepts
  `linkedProjects` only from a plugin, and the official `rust-analyzer-lsp` plugin would need
  disabling for this project. It costs more parts and delivers less than the chosen approach.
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

with

```toml
members = ["crates/*", "example-contracts/*", "adversarial-guests/probes"]
```

`probes` is named explicitly. `adversarial-guests/` also holds a `README.md`, and the explicit entry
is the form the spike measured.

**Guest manifests.** Each of the eight manifests loses this block and nothing else:

```toml
# Its own workspace root, so cargo stops walking up. Without this a guest
# built from a git worktree finds the repo's root manifest, which excludes
# this path only relative to the real checkout.
[workspace]
```

The block kept a worktree build from reaching the root manifest's `exclude`. A member needs no such
guard: from `counter`, `token-lib` and `probes`, `cargo locate-project --workspace` printed the root
`Cargo.toml`. Testing check 2 covers all eight. Every other
line stays, including the literal `edition = "2024"`.

**Lockfiles.** Delete the eight guest `Cargo.lock` files. Resolve the root lockfile online. The
guests then take the root's pinned versions. Each guest's lockfile was compared with the root
`Cargo.lock` at `172e7c6`:

| Guests | Dependencies that drop one patch release |
|---|---|
| `counter`, `iou`, `probes` | `memchr 2.8.3 → 2.8.2` |
| `disclosure-lib`, `token-lib` | `proc-macro2 1.0.107 → 1.0.106`, `quote 1.0.47 → 1.0.46`, and `serde`, `serde_core`, `serde_derive 1.0.229 → 1.0.228` |
| `disclosure`, `token`, `market` | the five above, plus `bitflags 2.13.1 → 2.13.0` |

`wit-bindgen-rt 0.44.0` enters the root lockfile at the version the guests already use.

### 2. The justfile

| Recipe | Change |
|---|---|
| `lint` | The workspace line `cargo clippy --workspace --all-targets` stays. The eight `cd <guest> && cargo clippy --all-targets -- -D warnings` lines become one line: `cargo clippy -p counter-guest -p iou-guest -p disclosure-lib -p disclosure-guest -p probes-guest -p token-lib -p token-guest -p market-guest --all-targets -- -D warnings`. |
| `test-contracts` | The eight `cd <guest> && cargo test` lines become `cargo test -p counter-guest -p iou-guest -p disclosure-lib -p disclosure-guest -p probes-guest -p token-lib -p token-guest -p market-guest`. The recipe stays as a way to run the guest tests alone. It is no longer a suite group. |
| `build-contracts` | The six `cd <guest> && cargo component build --release` lines stay. Each `cp` reads from the root `target/wasm32-wasip1/release/<name>_guest.wasm` instead of `<guest>/target/...`. |

Three justfile comments become false and get rewritten:
- The `lint` comment says the guests "sit outside the workspace, so `cargo clippy --workspace` never
  reaches them". The new comment says the workspace line reaches them without `-D warnings`, and the
  second line holds them to it.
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
- "Working in this repo" gains one bullet. The guests are root workspace members, so
  rust-analyzer's references reach them: one query returned every call to
  `altcanton_contract::create`. A guest with its own `[workspace]` table or lockfile splits them
  again.

**`docs/contract-language.md`, lines 306–312.**
- The guest tests sentence.
  - Old: "`just test-contracts` runs them, because the guests sit outside the workspace and
    `cargo test --workspace` does not reach them."
  - New meaning: `cargo test --workspace` runs the guest tests, and `just test-contracts` runs them
    alone.
- The guest manifest sentence.
  - Old: "`Cargo.toml` for a guest is standalone (excluded from the workspace)".
  - New meaning: a guest is a root workspace member, with no `[workspace]` table and no lockfile.
    The `example-contracts/*` entry picks up a new example guest. A new adversarial guest needs its
    own `members` entry.

**`CHANGELOG.md`.** One entry under `Changed` in `[Unreleased]`.

**Unchanged.** `adversarial-guests/README.md` stays; its line 44 remains true. `HANDOVER.md` stays;
it is rewritten per piece of work, and its 673 is the baseline for the suite check.

### 4. Sequencing and coordination

1. PR #137 merges first. This work's `CLAUDE.md` edits sit near #137's lines.
2. The implementation branch lives in `/Users/gyorgybalazsi/alt-canton`, not in a worktree. The
   fixture build must run at that path.
3. Before the four Docker groups run, ask the `solana-execute` session for a window with no Docker
   group of its own. Run them only after it confirms.
4. The second Solana branch adds `just build-program` and a seventh test group. Both edit the
   justfile and the suite list. Whichever branch merges second resolves the conflict. This work does
   not wait for it.

## Testing

Run the checks in this order.

| # | Check | Passes when |
|---|---|---|
| 1 | Lockfile | `cargo metadata --locked --format-version 1` exits 0. Against the base, the root `Cargo.lock` gains exactly the seven entries in Constraints and loses none. |
| 2 | Workspace root | `cargo locate-project --workspace --message-format plain` prints the root `Cargo.toml` from all eight guest directories, in the canonical checkout and in a worktree. |
| 3 | Host build | `cargo build --workspace` exits 0. |
| 4 | Lint | `just lint` exits 0, at exactly the seven warning locations in Constraints. |
| 5 | Fixtures | Delete `target/wasm32-wasip1`, then run `just build-contracts` at the canonical path. It prints six `Creating component` lines. Commit the six fixtures. Control: delete `target/wasm32-wasip1` again, rebuild, and `git status --short -- crates/altcanton-execution/tests/fixtures/` prints nothing. |
| 6 | Suite | The five groups run one at a time, each followed directly by `echo $?`. The totals match Constraints. `grep 'test result' <log> \| grep -v '0 filtered out'` prints nothing. |
| 7 | Success criterion | The Claude Code LSP tool's `findReferences` on `crates/altcanton-contract/src/lib.rs:97:8` returns 10 locations. The same query at `example-contracts/counter/src/lib.rs:26:27` returns the same 10. |

`just sabotage` does not run. It mutates the `create_args` and `exercise_args` helpers under
`crates/*`, never a fixture, and its discovery does not reach the guests.

**When a check fails.**
- Check 1 shows any other lockfile change: re-resolve online from a clean tree, then compare again.
- Check 4 shows a new warning location: stop and report it. Do not accept an eighth location.
- Check 6 fails a test after the fixture rebuild: the restructure changed behaviour, and the
  debugging rules apply. Never commit the old fixtures back to get a green run.
- Check 6 counts differ from Constraints: read which crate's result line moved before drawing any
  conclusion. A test that spawns a child test binary inflates the sum.

## Open questions and accepted gaps

- **Pending the pilot's confirmation:** every guest drops one or more dependencies by one patch
  release, as the table in Design §1 lists. The pilot accepted this on 2026-09-13 for five guests.
  The self-review then found that `counter`, `iou` and `probes` also drop `memchr 2.8.3 → 2.8.2`.
- **Follow-up, owned by the pilot:** a dependency upgrade after this work merges. The targeted form
  is `cargo update -p wasip2 -p libredox`, which reaches only non-host targets. The general form is
  `cargo update`, which moves guest dependencies and therefore the fixtures.
- **Assigned to the plan's first task:** whether the workspace clippy line still shows exactly seven
  warning locations with the guests as members, and check 2 in a worktree. Neither spike measured
  them.
- **Caveat for the PR description:** each existing checkout keeps its old `<guest>/target/`
  directories after the switch. Nothing uses them. Delete them locally with
  `rm -rf example-contracts/*/target adversarial-guests/*/target`.
- **Pending the pilot's decision:** references into code that `guest!` or `#[derive(Payload)]`
  expands are not measured. The success criterion uses a direct call, so it does not cover macro
  output. Either accept that, or add a Testing check on one symbol that only macro output calls.
