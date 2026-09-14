# Guest Crates in the Root Workspace — Implementation Plan

**Goal:** the eight guest crates become root workspace members, so one rust-analyzer references
query returns every call to a contract-API symbol.
**Architecture:** the root `Cargo.toml` lists the eight guests by name, and the guests lose their
own `[workspace]` tables and lockfiles. The root `Cargo.lock` gains the guests and raises seven
packages. The justfile's `lint`, `test`, `test-contracts` and `build-contracts` recipes follow the
new layout, the six `.wasm` fixtures are rebuilt, and the docs say what changed.
**Spec:** `docs/superpowers/specs/2026-09-13-altcanton-guests-in-root-workspace-design.md`
(approved 2026-09-13, merged as `5478ead`).
**Execution:** relay — five tasks in order, each run by a fresh agent in the canonical checkout.
Each task consumes the tree the task before it left, so no two run together. **Some steps belong to
the main session**, because a relay agent has no LSP tool and cannot list or message other
sessions. There are four: the Docker window before Task 5, both LSP checks in Task 5, and the final
report, which reads the relay agent's logs under `/private/tmp/claude-501/`.

**Revision.** Two fresh-context lenses reviewed the first version and returned 28 findings. All were
verified against the tree, and each is fixed below.

## Preconditions

1. **This plan is on `main`.** Task 1 branches from `origin/main`, and every later relay agent reads
   the plan from its path in that tree. Merge the plan's pull request first.
2. **No other session runs Docker test groups** when Task 5 starts. The main session checks this.

## Global Constraints

- rustc 1.98.1, cargo 1.98.1, cargo-component 0.21.1, just 1.58.0. `rust-toolchain.toml` does not
  change.
- **The base is `main` at `5478ead`.** Task 1's guard proves that no file this plan reads or edits has
  changed since then. A merged plan pull request passes the guard, because it touches only
  `docs/superpowers/plans/`.
- **Work only in `/Users/gyorgybalazsi/alt-canton`, never in a worktree.** Fixture bytes depend on
  the build path.
- **Every path argument is absolute, and no path argument holds a shell variable.** This includes
  git's file arguments: `git -C /Users/gyorgybalazsi/alt-canton add /Users/gyorgybalazsi/alt-canton/justfile`,
  never `git -C /Users/gyorgybalazsi/alt-canton add justfile`. No command uses `cd`, and no `for`
  loop runs over paths. The permission checker cannot resolve a `cd` or a variable, fails closed,
  and prompts, and a prompt stalls unattended work.
- **Only allowlisted commands.** The repo's rules allow `git`, `gh`, `cargo`, `just`, `python3`,
  `find`, `rg`, `sed`, `mkdir`, `docker`, `awk`, `cat`, `wc` and `printf`. The pilot's user-level
  rules add `grep` and `sort`. `rm`, `tar` and `echo` are not allowed: delete with
  `find … -exec rm -rf {} +`, extract with `python3`, and print with `printf`.
- **Read an exit code in the same command.** Write `cargo … > <log> 2>&1; printf 'exit=%s\n' $?` as one
  command. A separate command starts a fresh shell, where `$?` is always 0, so the check would pass
  whatever cargo did.
- **Every `git status --short` expectation ignores one line, `?? .claude/worktrees/`.** Other
  sessions create worktrees there, and the directory is not gitignored. Any other line is a failure.
- **Never put two globs in one command.** Under zsh, one unmatched glob aborts the whole command.
- **Edit by text, not by line number.** Earlier edits in the same file shift later lines. Each edit
  below names the exact text to find. Use the Edit tool with that text.
- **Commit with a message file.** Use `git -C /Users/gyorgybalazsi/alt-canton commit -F - <<'EOF'`,
  and end every message with the `Co-Authored-By` and `Claude-Session` lines that your session's
  attribution instructions give. No message may put an issue reference such as `#30` after any form
  of `close`, `fix` or `resolve`, even in a negated sentence. GitHub closes the issue at merge, and a
  squash builds its message from the commits.
- Resolve the lockfile online. A failed `--offline` resolve rewrites lockfile entries before it
  exits with an error.
- The root workspace has 13 members on the base and 21 after Task 1.
- No new dependencies. Against the base, the root `Cargo.lock` adds exactly `counter-guest 0.1.0`,
  `disclosure-guest 0.1.0`, `iou-guest 0.1.0`, `market-guest 0.1.0`, `probes-guest 0.1.0`,
  `token-guest 0.1.0` and `wit-bindgen-rt 0.44.0`. It raises exactly `bitflags 2.13.0→2.13.1`,
  `memchr 2.8.2→2.8.3`, `proc-macro2 1.0.106→1.0.107`, `quote 1.0.46→1.0.47`, and `serde`,
  `serde_core` and `serde_derive 1.0.228→1.0.229`. Every other entry stays identical, except that 14
  dependency lists name `bitflags 2.13.1` instead of `bitflags 2.13.0`. Measured on a scratch copy of
  `5478ead`.
- `just lint` exits 0 at exactly these seven warning locations, measured at `5478ead`. The command
  `rg -o -- '--> [^ ]+' <log> | sort -u` prints exactly:

  ```text
  --> crates/altcanton-execution/tests/conformance.rs:110:5
  --> crates/altcanton-ledger/examples/demo.rs:5:5
  --> crates/altcanton-ledger/examples/demo.rs:7:5
  --> crates/altcanton-ledger/src/lib.rs:28:9
  --> crates/altcanton-view/src/pipeline.rs:508:9
  --> crates/altcanton-view/src/pipeline.rs:61:9
  --> crates/altcanton-view/tests/e2e_multi_participant.rs:73:5
  ```

- **Suite counts on the base: 688 passed.** They are 528 workspace, 100 `altcanton-participant`, 28
  `altcanton-view`, 18 `altcanton-store`, 6 `altcanton-ledger` and 8 `just test-contracts`.
  `HANDOVER.md` records them at `2199508`, `7064d66` and `1b11cf4`, not at `5478ead`. `7064d66` has
  the same code as `5478ead`. `2199508` differs only in three `altcanton-sync` files, which
  `HANDOVER.md` describes as comments and assertion messages. The three groups measured at `1b11cf4`
  depend on neither changed crate. **After this work: five groups, 688 passed — 536 workspace, 100,
  28, 18 and 6.**
- The six fixtures in `crates/altcanton-execution/tests/fixtures/` all change, and none contains the
  bytes `/Users/`.

## Decisions taken while planning

These are mine, taken while the pilot was away. Each is measured, and each is overturnable.

- **The guest lint line carries `--no-deps`.** Without it, `altcanton-contract` becomes a lint
  target under `-D warnings` too, because it is now a workspace member. Measured on a scratch copy
  of `5478ead` with the design applied: a warning injected into `altcanton-contract` failed the
  plain guest line (exit 101) and passed with `--no-deps` (exit 0). A warning injected into
  `counter` failed the `--no-deps` line (exit 101). The spec holds only the guests to `-D warnings`.
- **One `sed -i '' '6,10d'` edits all eight manifests.** BSD sed applies line addresses per file:
  measured on two test files, each lost exactly its lines 6–10. All eight manifests have the same
  layout at `5478ead`: three comment lines, `[workspace]` on line 9, and a blank line 10.
- **`wit-bindgen-rt` is pinned to 0.44.0.** The six component manifests ask for `"0.44"`, so an
  online resolve would take any newer 0.44.x release.
- **The worktree form of check 2 uses a `git archive` copy** extracted under
  `/Users/gyorgybalazsi/alt-canton/.claude/worktrees/`. Cargo's walk-up reads directories, not git
  metadata, so the copy exercises the same path as a worktree.
- **The spec's "record the base" is a guard.** The base values were measured before this plan was
  written, and Task 1 proves they still apply.

---

### Task 1: the guests join the root workspace

**Files:**
- Modify: `/Users/gyorgybalazsi/alt-canton/Cargo.toml` (the `members` and `exclude` lines)
- Modify: the eight guest manifests —
  `/Users/gyorgybalazsi/alt-canton/example-contracts/counter/Cargo.toml`,
  `/Users/gyorgybalazsi/alt-canton/example-contracts/iou/Cargo.toml`,
  `/Users/gyorgybalazsi/alt-canton/example-contracts/disclosure-lib/Cargo.toml`,
  `/Users/gyorgybalazsi/alt-canton/example-contracts/disclosure/Cargo.toml`,
  `/Users/gyorgybalazsi/alt-canton/example-contracts/token-lib/Cargo.toml`,
  `/Users/gyorgybalazsi/alt-canton/example-contracts/token/Cargo.toml`,
  `/Users/gyorgybalazsi/alt-canton/example-contracts/market/Cargo.toml`,
  `/Users/gyorgybalazsi/alt-canton/adversarial-guests/probes/Cargo.toml`
- Delete: the `Cargo.lock` beside each of those eight manifests
- Modify: `/Users/gyorgybalazsi/alt-canton/Cargo.lock`

**Interfaces:**
- Consumes: `origin/main`, containing this plan, with Task 1's guard passing.
- Produces: branch `feature/guests-in-root-workspace`. The packages `counter-guest`, `iou-guest`,
  `disclosure-lib`, `disclosure-guest`, `probes-guest`, `token-lib`, `token-guest` and
  `market-guest` are root workspace members, and guest builds land in
  `/Users/gyorgybalazsi/alt-canton/target/`.

- [ ] **Guard the base.**

  ```sh
  git -C /Users/gyorgybalazsi/alt-canton fetch origin
  git -C /Users/gyorgybalazsi/alt-canton diff --stat 5478ead origin/main -- /Users/gyorgybalazsi/alt-canton/Cargo.toml /Users/gyorgybalazsi/alt-canton/Cargo.lock /Users/gyorgybalazsi/alt-canton/justfile /Users/gyorgybalazsi/alt-canton/rust-toolchain.toml /Users/gyorgybalazsi/alt-canton/crates /Users/gyorgybalazsi/alt-canton/example-contracts /Users/gyorgybalazsi/alt-canton/adversarial-guests /Users/gyorgybalazsi/alt-canton/CLAUDE.md /Users/gyorgybalazsi/alt-canton/CHANGELOG.md /Users/gyorgybalazsi/alt-canton/docs/contract-language.md
  git -C /Users/gyorgybalazsi/alt-canton status --short
  ```

  The `diff` must print nothing. If it prints anything, **stop and report**: the expected values and
  the text anchors below may be stale. `status` must print nothing.

- [ ] **Create the branch.**

  ```sh
  git -C /Users/gyorgybalazsi/alt-canton switch -c feature/guests-in-root-workspace origin/main
  ```

- [ ] **Record the failing state.**

  ```sh
  find /Users/gyorgybalazsi/alt-canton/example-contracts /Users/gyorgybalazsi/alt-canton/adversarial-guests -name Cargo.lock
  cargo locate-project --workspace --message-format plain --manifest-path /Users/gyorgybalazsi/alt-canton/example-contracts/counter/Cargo.toml
  rg -n '^\[workspace\]$' /Users/gyorgybalazsi/alt-canton/example-contracts/counter/Cargo.toml /Users/gyorgybalazsi/alt-canton/example-contracts/iou/Cargo.toml /Users/gyorgybalazsi/alt-canton/example-contracts/disclosure-lib/Cargo.toml /Users/gyorgybalazsi/alt-canton/example-contracts/disclosure/Cargo.toml /Users/gyorgybalazsi/alt-canton/example-contracts/token-lib/Cargo.toml /Users/gyorgybalazsi/alt-canton/example-contracts/token/Cargo.toml /Users/gyorgybalazsi/alt-canton/example-contracts/market/Cargo.toml /Users/gyorgybalazsi/alt-canton/adversarial-guests/probes/Cargo.toml
  ```

  Expected: `find` prints eight lockfile paths. `locate-project` prints
  `/Users/gyorgybalazsi/alt-canton/example-contracts/counter/Cargo.toml`, the guest's own manifest.
  `rg` prints eight lines, each ending `:9:[workspace]`. If any line is not `:9:`, stop: the `sed`
  step below would delete the wrong lines.

- [ ] **Edit the root manifest.** In `/Users/gyorgybalazsi/alt-canton/Cargo.toml`, replace

  ```toml
  members = ["crates/*"]
  exclude = ["example-contracts", "adversarial-guests"]
  ```

  with

  ```toml
  members = [
      "crates/*",
      "example-contracts/counter",
      "example-contracts/iou",
      "example-contracts/disclosure-lib",
      "example-contracts/disclosure",
      "example-contracts/token-lib",
      "example-contracts/token",
      "example-contracts/market",
      "adversarial-guests/probes",
  ]
  ```

- [ ] **Edit the eight guest manifests.**

  ```sh
  sed -i '' '6,10d' /Users/gyorgybalazsi/alt-canton/example-contracts/counter/Cargo.toml /Users/gyorgybalazsi/alt-canton/example-contracts/iou/Cargo.toml /Users/gyorgybalazsi/alt-canton/example-contracts/disclosure-lib/Cargo.toml /Users/gyorgybalazsi/alt-canton/example-contracts/disclosure/Cargo.toml /Users/gyorgybalazsi/alt-canton/example-contracts/token-lib/Cargo.toml /Users/gyorgybalazsi/alt-canton/example-contracts/token/Cargo.toml /Users/gyorgybalazsi/alt-canton/example-contracts/market/Cargo.toml /Users/gyorgybalazsi/alt-canton/adversarial-guests/probes/Cargo.toml
  git -C /Users/gyorgybalazsi/alt-canton diff --numstat -- /Users/gyorgybalazsi/alt-canton/example-contracts /Users/gyorgybalazsi/alt-canton/adversarial-guests
  rg -n '^\[workspace\]|Its own workspace root' /Users/gyorgybalazsi/alt-canton/example-contracts /Users/gyorgybalazsi/alt-canton/adversarial-guests --glob Cargo.toml
  ```

  Expected: `--numstat` prints eight lines, each starting `0	5`, which means five lines deleted and
  none added. `rg` prints nothing. `counter/Cargo.toml` now reads, from the top:

  ```toml
  [package]
  name = "counter-guest"
  version = "0.1.0"
  edition = "2024"

  [lib]
  crate-type = ["cdylib"]
  ```

- [ ] **Delete the guest lockfiles.**

  ```sh
  git -C /Users/gyorgybalazsi/alt-canton rm -q /Users/gyorgybalazsi/alt-canton/example-contracts/counter/Cargo.lock /Users/gyorgybalazsi/alt-canton/example-contracts/iou/Cargo.lock /Users/gyorgybalazsi/alt-canton/example-contracts/disclosure-lib/Cargo.lock /Users/gyorgybalazsi/alt-canton/example-contracts/disclosure/Cargo.lock /Users/gyorgybalazsi/alt-canton/example-contracts/token-lib/Cargo.lock /Users/gyorgybalazsi/alt-canton/example-contracts/token/Cargo.lock /Users/gyorgybalazsi/alt-canton/example-contracts/market/Cargo.lock /Users/gyorgybalazsi/alt-canton/adversarial-guests/probes/Cargo.lock
  ```

- [ ] **Resolve and raise the root lockfile.** `--precise` takes one package per invocation. Run each
  line as its own command; the lines that print `exit=` read their own cargo's exit code.

  ```sh
  cargo metadata --format-version 1 --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml > /private/tmp/claude-501/task1-resolve.json; printf 'exit=%s\n' $?
  cargo update --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p wit-bindgen-rt --precise 0.44.0
  cargo update --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p memchr --precise 2.8.3
  cargo update --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p proc-macro2 --precise 1.0.107
  cargo update --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p quote --precise 1.0.47
  cargo update --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p serde --precise 1.0.229
  cargo update --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p bitflags@2.13.0 --precise 2.13.1
  cargo metadata --locked --format-version 1 --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml > /private/tmp/claude-501/task1-locked.json; printf 'exit=%s\n' $?
  ```

  Both `exit=` lines print `exit=0`. The `serde` update moves `serde_core` and `serde_derive` with it.

- [ ] **Watch it pass.**

  ```sh
  find /Users/gyorgybalazsi/alt-canton/example-contracts /Users/gyorgybalazsi/alt-canton/adversarial-guests -name Cargo.lock
  cargo locate-project --workspace --message-format plain --manifest-path /Users/gyorgybalazsi/alt-canton/example-contracts/counter/Cargo.toml
  cargo locate-project --workspace --message-format plain --manifest-path /Users/gyorgybalazsi/alt-canton/example-contracts/iou/Cargo.toml
  cargo locate-project --workspace --message-format plain --manifest-path /Users/gyorgybalazsi/alt-canton/example-contracts/disclosure-lib/Cargo.toml
  cargo locate-project --workspace --message-format plain --manifest-path /Users/gyorgybalazsi/alt-canton/example-contracts/disclosure/Cargo.toml
  cargo locate-project --workspace --message-format plain --manifest-path /Users/gyorgybalazsi/alt-canton/example-contracts/token-lib/Cargo.toml
  cargo locate-project --workspace --message-format plain --manifest-path /Users/gyorgybalazsi/alt-canton/example-contracts/token/Cargo.toml
  cargo locate-project --workspace --message-format plain --manifest-path /Users/gyorgybalazsi/alt-canton/example-contracts/market/Cargo.toml
  cargo locate-project --workspace --message-format plain --manifest-path /Users/gyorgybalazsi/alt-canton/adversarial-guests/probes/Cargo.toml
  cargo metadata --no-deps --offline --format-version 1 --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml | python3 -c 'import json,sys; print(len(json.load(sys.stdin)["workspace_members"]))'
  ```

  Expected: `find` prints nothing. Each `locate-project` prints
  `/Users/gyorgybalazsi/alt-canton/Cargo.toml`. The member count prints 21.

- [ ] **Compare the lockfile with the base, strictly.**

  ```sh
  git -C /Users/gyorgybalazsi/alt-canton show 5478ead:Cargo.lock > /private/tmp/claude-501/base-Cargo.lock
  python3 - /private/tmp/claude-501/base-Cargo.lock /Users/gyorgybalazsi/alt-canton/Cargo.lock <<'PY'
  import sys, tomllib
  base = {(p["name"], p["version"]): p for p in tomllib.load(open(sys.argv[1], "rb"))["package"]}
  new = {(p["name"], p["version"]): p for p in tomllib.load(open(sys.argv[2], "rb"))["package"]}
  raised = {("bitflags","2.13.0"):"2.13.1", ("memchr","2.8.2"):"2.8.3", ("proc-macro2","1.0.106"):"1.0.107", ("quote","1.0.46"):"1.0.47", ("serde","1.0.228"):"1.0.229", ("serde_core","1.0.228"):"1.0.229", ("serde_derive","1.0.228"):"1.0.229"}
  added = {("counter-guest","0.1.0"), ("disclosure-guest","0.1.0"), ("iou-guest","0.1.0"), ("market-guest","0.1.0"), ("probes-guest","0.1.0"), ("token-guest","0.1.0"), ("wit-bindgen-rt","0.44.0")}
  sets_ok = set(base) - set(new) == set(raised) and set(new) - set(base) == added | {(n, v) for (n, _), v in raised.items()}
  def norm(dep):
      parts = dep.split(" ")
      if len(parts) >= 2 and (parts[0], parts[1]) in raised:
          parts[1] = raised[(parts[0], parts[1])]
      return " ".join(parts)
  changed = []
  for key, p in base.items():
      if key in raised:
          continue
      q = new.get(key)
      p2 = dict(p)
      if "dependencies" in p:
          p2["dependencies"] = [norm(d) for d in p["dependencies"]]
      if q != p2:
          changed.append(key)
  print("sets match:", sets_ok)
  print("other entries changed:", changed)
  PY
  ```

  Expected: `sets match: True` and `other entries changed: []`. This script was run against the
  lockfile this procedure produced on a scratch copy of `5478ead`, and it printed exactly that. With
  one unrelated checksum altered, it named the altered entry.

  **If it prints anything else:** restore the root lockfile with
  `git -C /Users/gyorgybalazsi/alt-canton checkout origin/main -- /Users/gyorgybalazsi/alt-canton/Cargo.lock`,
  run the resolve-and-raise step once more, and compare again. **Stop and report after a second
  mismatch.**

- [ ] **Build the workspace.**

  ```sh
  cargo build --workspace --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml > /private/tmp/claude-501/task1-build.log 2>&1; printf 'exit=%s\n' $?
  ```

  Expected: `exit=0`. This exact command has not been run with the guests as members. Each of the six
  component guests linked on macOS when built alone, so a failure here is new information. Stop and
  report it.

- [ ] **Commit.**

  ```sh
  git -C /Users/gyorgybalazsi/alt-canton add /Users/gyorgybalazsi/alt-canton/Cargo.toml /Users/gyorgybalazsi/alt-canton/Cargo.lock /Users/gyorgybalazsi/alt-canton/example-contracts/counter/Cargo.toml /Users/gyorgybalazsi/alt-canton/example-contracts/iou/Cargo.toml /Users/gyorgybalazsi/alt-canton/example-contracts/disclosure-lib/Cargo.toml /Users/gyorgybalazsi/alt-canton/example-contracts/disclosure/Cargo.toml /Users/gyorgybalazsi/alt-canton/example-contracts/token-lib/Cargo.toml /Users/gyorgybalazsi/alt-canton/example-contracts/token/Cargo.toml /Users/gyorgybalazsi/alt-canton/example-contracts/market/Cargo.toml /Users/gyorgybalazsi/alt-canton/adversarial-guests/probes/Cargo.toml
  git -C /Users/gyorgybalazsi/alt-canton status --short
  ```

  Expected `status`: `M Cargo.lock`, `M Cargo.toml`, eight `M` guest manifests and eight `D` guest
  lockfiles, all staged, and nothing else. Then commit with the subject
  `Make the eight guest crates root workspace members`, using the message-file form in Global
  Constraints.

- [ ] **Check the worktree case (spec check 2).**

  ```sh
  mkdir -p /Users/gyorgybalazsi/alt-canton/.claude/worktrees/ws-check
  git -C /Users/gyorgybalazsi/alt-canton archive --format=tar HEAD | python3 -c "import sys, tarfile; tarfile.open(fileobj=sys.stdin.buffer, mode='r|').extractall('/Users/gyorgybalazsi/alt-canton/.claude/worktrees/ws-check')"
  cargo locate-project --workspace --message-format plain --manifest-path /Users/gyorgybalazsi/alt-canton/.claude/worktrees/ws-check/example-contracts/counter/Cargo.toml
  cargo locate-project --workspace --message-format plain --manifest-path /Users/gyorgybalazsi/alt-canton/.claude/worktrees/ws-check/example-contracts/iou/Cargo.toml
  cargo locate-project --workspace --message-format plain --manifest-path /Users/gyorgybalazsi/alt-canton/.claude/worktrees/ws-check/example-contracts/disclosure-lib/Cargo.toml
  cargo locate-project --workspace --message-format plain --manifest-path /Users/gyorgybalazsi/alt-canton/.claude/worktrees/ws-check/example-contracts/disclosure/Cargo.toml
  cargo locate-project --workspace --message-format plain --manifest-path /Users/gyorgybalazsi/alt-canton/.claude/worktrees/ws-check/example-contracts/token-lib/Cargo.toml
  cargo locate-project --workspace --message-format plain --manifest-path /Users/gyorgybalazsi/alt-canton/.claude/worktrees/ws-check/example-contracts/token/Cargo.toml
  cargo locate-project --workspace --message-format plain --manifest-path /Users/gyorgybalazsi/alt-canton/.claude/worktrees/ws-check/example-contracts/market/Cargo.toml
  cargo locate-project --workspace --message-format plain --manifest-path /Users/gyorgybalazsi/alt-canton/.claude/worktrees/ws-check/adversarial-guests/probes/Cargo.toml
  find /Users/gyorgybalazsi/alt-canton/.claude/worktrees -maxdepth 1 -type d -name ws-check -prune -exec rm -rf {} +
  ```

  Expected: each `locate-project` prints
  `/Users/gyorgybalazsi/alt-canton/.claude/worktrees/ws-check/Cargo.toml`. Delete only `ws-check`;
  any other directory under `.claude/worktrees/` belongs to another session.

---

### Task 2: the `test`, `test-contracts` and `lint` recipes

**Files:**
- Modify: `/Users/gyorgybalazsi/alt-canton/justfile` — the `test`, `test-contracts` and `lint`
  recipes with their comments, and two lines of the `sabotage` comment

**Interfaces:**
- Consumes: Task 1's member package names.
- Produces: `just lint` holds the guests to `-D warnings` through one `-p` list. `just test` no longer
  depends on `test-contracts`.

- [ ] **Record the failing state.**

  ```sh
  just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton --dry-run lint 2>&1 | rg -c '^cd '
  just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton --dry-run test 2>&1 | rg -c '^cd '
  ```

  Expected: `8`, then `8`. Both recipes still enter each guest directory.

- [ ] **Replace the three recipes.** In `/Users/gyorgybalazsi/alt-canton/justfile`, find the block that
  starts with the line `# Run the full workspace test suite (needs Docker for the integration tests)`
  and ends with the line `    cd example-contracts/market && cargo clippy --all-targets -- -D warnings`.
  Replace the whole block, both lines included, with exactly:

  ```just
  # Run the full workspace test suite (needs Docker for the integration tests)
  test:
      cargo test --workspace

  # Run the guest crates' own tests on the host target, alone. The guests are root workspace
  # members, so `cargo test --workspace` runs these tests too. Each one pins the code refs the host
  # registers. `token-lib` and `disclosure-lib` are plain libraries rather than components, and they
  # are where their packages' templates live; `token` and `market` are the components that cross the
  # package boundary, and `disclosure` is the component the Layer 3 demo drives. A new guest needs its
  # own `-p` here and in `lint`.
  test-contracts:
      cargo test -p counter-guest -p iou-guest -p disclosure-lib -p disclosure-guest -p probes-guest -p token-lib -p token-guest -p market-guest

  # Format check + clippy (note: fmt is not enforced repo-wide; see README)
  #
  # The workspace line reaches the eight guest crates, but it cannot carry `-D warnings`: seven
  # warnings stand there on purpose, and the `altcanton-sync` clippy note in CLAUDE.md counts them.
  # The second line holds the guests to `-D warnings`, so this recipe fails on a new guest warning.
  # Three unused imports once shipped from a guest when no lint line reached the guests, and
  # `cargo clippy` exits 0 on warnings. `--no-deps` keeps the flag off `altcanton-contract`, which the
  # guests depend on and which the workspace line already lints.
  lint:
      cargo clippy --workspace --all-targets
      cargo clippy --no-deps -p counter-guest -p iou-guest -p disclosure-lib -p disclosure-guest -p probes-guest -p token-lib -p token-guest -p market-guest --all-targets -- -D warnings
  ```

- [ ] **Replace two lines of the `sabotage` comment.** Find these two lines:

  ```just
      # `example-contracts/` is deliberately out of scope — those crates sit outside the workspace, so
      # `cargo test -p` cannot reach them, and `just test-contracts` covers them separately.
  ```

  Replace them with:

  ```just
      # `example-contracts/` is deliberately out of scope. The discovery below reads only `crates/*`,
      # and `just test-contracts` covers the guests separately.
  ```

- [ ] **Watch it pass.**

  ```sh
  just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton --dry-run test 2>&1
  cargo metadata --no-deps --offline --format-version 1 --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml | python3 -c '
  import json, re, sys
  meta = json.load(sys.stdin)
  guests = sorted(p["name"] for p in meta["packages"] if "/crates/" not in p["manifest_path"])
  just = open("/Users/gyorgybalazsi/alt-canton/justfile").read()
  def plist(recipe):
      m = re.search(r"^" + re.escape(recipe) + r":\n((?:    .*\n)+)", just, re.M)
      return sorted(re.findall(r"-p ([a-z0-9-]+)", m.group(1))) if m else None
  print("guests:", guests)
  print("lint -p list matches:", plist("lint") == guests)
  print("test-contracts -p list matches:", plist("test-contracts") == guests)'
  just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton test-contracts > /private/tmp/claude-501/task2-tc.log 2>&1; printf 'exit=%s\n' $?
  rg -o '^test result: ok\. [0-9]+ passed' /private/tmp/claude-501/task2-tc.log | awk '{s+=$4} END {print s}'
  just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton lint > /private/tmp/claude-501/task2-lint.log 2>&1; printf 'exit=%s\n' $?
  rg -o -- '--> [^ ]+' /private/tmp/claude-501/task2-lint.log | sort -u
  ```

  Expected: the `test` dry run prints only `cargo test --workspace`. The script lists the eight guests
  and prints `True` twice; it was tested against a justfile with `token-lib` dropped from `lint`,
  and it printed `False` for that line. `test-contracts` exits 0 and sums to 8. `lint` exits 0, and
  its locations are exactly the seven lines in Global Constraints.

- [ ] **Cover both paths of the guest lint line.** A guest warning must fail `lint`; a warning in
  `altcanton-contract` must not.

  ```sh
  printf '\npub fn __lint_probe_guest() { let unused_in_guest = 1; }\n' >> /Users/gyorgybalazsi/alt-canton/example-contracts/counter/src/lib.rs
  just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton lint > /private/tmp/claude-501/task2-lint-guest.log 2>&1; printf 'exit=%s\n' $?
  rg -c 'error: unused variable: `unused_in_guest`' /private/tmp/claude-501/task2-lint-guest.log
  git -C /Users/gyorgybalazsi/alt-canton checkout -- /Users/gyorgybalazsi/alt-canton/example-contracts/counter/src/lib.rs
  printf '\npub fn __lint_probe_contract() { let unused_in_contract = 1; }\n' >> /Users/gyorgybalazsi/alt-canton/crates/altcanton-contract/src/lib.rs
  just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton lint > /private/tmp/claude-501/task2-lint-contract.log 2>&1; printf 'exit=%s\n' $?
  git -C /Users/gyorgybalazsi/alt-canton checkout -- /Users/gyorgybalazsi/alt-canton/crates/altcanton-contract/src/lib.rs
  git -C /Users/gyorgybalazsi/alt-canton status --short
  ```

  Expected: the first `exit=` line is not `exit=0`, and `rg -c` prints at least 1. The second `exit=` line is `exit=0`.
  `status` prints only ` M justfile`.

- [ ] **Commit.**

  ```sh
  git -C /Users/gyorgybalazsi/alt-canton add /Users/gyorgybalazsi/alt-canton/justfile
  ```

  Commit with the subject `Lint and test the guests as workspace members`, using the message-file
  form in Global Constraints.

---

### Task 3: `build-contracts` and the six fixtures

**Files:**
- Modify: `/Users/gyorgybalazsi/alt-canton/justfile` — the `build-contracts` recipe
- Modify: `/Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures/counter.wasm`,
  `iou.wasm`, `probes.wasm`, `disclosure.wasm`, `token.wasm` and `market.wasm` in that directory

**Interfaces:**
- Consumes: Task 1's shared `target/`, and Task 2's justfile.
- Produces: six fixtures built from the new layout, committed.

- [ ] **Delete the stale per-guest build output.** All six old
  `<guest>/target/wasm32-wasip1/release/<name>_guest.wasm` files equal the committed fixtures, so a
  `cp` left on an old path would pass silently.

  ```sh
  find /Users/gyorgybalazsi/alt-canton/example-contracts /Users/gyorgybalazsi/alt-canton/adversarial-guests -maxdepth 2 -type d -name target -prune -exec rm -rf {} +
  find /Users/gyorgybalazsi/alt-canton/target -maxdepth 1 -type d -name wasm32-wasip1 -prune -exec rm -rf {} +
  find /Users/gyorgybalazsi/alt-canton/example-contracts /Users/gyorgybalazsi/alt-canton/adversarial-guests /Users/gyorgybalazsi/alt-canton/target -maxdepth 2 -type d \( -name target -o -name wasm32-wasip1 \)
  ```

  The last `find` prints only `/Users/gyorgybalazsi/alt-canton/target`.

- [ ] **Watch the old recipe fail.**

  ```sh
  just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton build-contracts > /private/tmp/claude-501/task3-red.log 2>&1; printf 'exit=%s\n' $?
  rg -n 'No such file' /private/tmp/claude-501/task3-red.log
  ```

  Expected: non-zero, and a line reading
  `cp: example-contracts/counter/target/wasm32-wasip1/release/counter_guest.wasm: No such file or directory`.
  The `counter` build itself succeeds first, into the root `target/`.

- [ ] **Replace the `build-contracts` recipe.** Find the block that starts with the line
  `# Build the example-contract WASM components and copy them into the execution crate's test fixtures.`
  and ends with the line
  `    cp example-contracts/market/target/wasm32-wasip1/release/market_guest.wasm crates/altcanton-execution/tests/fixtures/market.wasm`.
  Replace it with exactly:

  ```just
  # Build the example-contract WASM components and copy them into the execution crate's test fixtures.
  # The guests are root workspace members, so each build lands in the root `target/`.
  build-contracts:
      rustup target add wasm32-wasip1
      cd example-contracts/counter && cargo component build --release
      mkdir -p crates/altcanton-execution/tests/fixtures
      cp target/wasm32-wasip1/release/counter_guest.wasm crates/altcanton-execution/tests/fixtures/counter.wasm
      cd example-contracts/iou && cargo component build --release
      cp target/wasm32-wasip1/release/iou_guest.wasm crates/altcanton-execution/tests/fixtures/iou.wasm
      cd adversarial-guests/probes && cargo component build --release
      cp target/wasm32-wasip1/release/probes_guest.wasm crates/altcanton-execution/tests/fixtures/probes.wasm
      cd example-contracts/disclosure && cargo component build --release
      cp target/wasm32-wasip1/release/disclosure_guest.wasm crates/altcanton-execution/tests/fixtures/disclosure.wasm
      cd example-contracts/token && cargo component build --release
      cp target/wasm32-wasip1/release/token_guest.wasm crates/altcanton-execution/tests/fixtures/token.wasm
      cd example-contracts/market && cargo component build --release
      cp target/wasm32-wasip1/release/market_guest.wasm crates/altcanton-execution/tests/fixtures/market.wasm
  ```

  These `cd` lines run inside `just`, one recipe line at a time, so they never reach the permission
  checker.

- [ ] **Watch it pass, from scratch.**

  ```sh
  find /Users/gyorgybalazsi/alt-canton/target -maxdepth 1 -type d -name wasm32-wasip1 -prune -exec rm -rf {} +
  just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton build-contracts > /private/tmp/claude-501/task3-build.log 2>&1; printf 'exit=%s\n' $?
  rg -c 'Creating component' /private/tmp/claude-501/task3-build.log
  git -C /Users/gyorgybalazsi/alt-canton diff --stat -- /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures
  python3 -c 'import sys; [print(p.rsplit("/", 1)[1], open(p, "rb").read().count(b"/Users/")) for p in sys.argv[1:]]' /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures/counter.wasm /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures/iou.wasm /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures/probes.wasm /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures/disclosure.wasm /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures/token.wasm /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures/market.wasm
  git -C /Users/gyorgybalazsi/alt-canton status --short
  find /Users/gyorgybalazsi/alt-canton/example-contracts /Users/gyorgybalazsi/alt-canton/adversarial-guests -name Cargo.lock
  ```

  Expected: `exit=0`. `rg -c` prints `6`. `diff --stat` names all six `.wasm` files. The
  `python3` line prints six lines, each ending ` 0`; a mistyped path raises an error rather than
  printing nothing. `status` prints ` M justfile` and the six ` M` fixtures, and nothing else. A
  changed `src/bindings.rs` there means `cargo component` regenerated a committed file, which is a
  reason to stop. The last `find` prints nothing.

  **Stop on:** fewer than six fixtures in `diff --stat`, which means a `cp` still reads an old path;
  or any count above 0, which means a guest now compiles std code with a panic location.

- [ ] **Run the execution crate's tests on the new fixtures.** They need no Docker.

  ```sh
  cargo test -p altcanton-execution --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml > /private/tmp/claude-501/task3-exec.log 2>&1; printf 'exit=%s\n' $?
  ```

  Expected: `exit=0`. A failure is a behaviour change: apply the debugging rules in the pilot's CLAUDE.md,
  and never commit the old fixtures back.

- [ ] **Commit.**

  ```sh
  git -C /Users/gyorgybalazsi/alt-canton add /Users/gyorgybalazsi/alt-canton/justfile /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures/counter.wasm /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures/iou.wasm /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures/probes.wasm /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures/disclosure.wasm /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures/token.wasm /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures/market.wasm
  ```

  Commit with the subject `Build the fixtures from the root target and rebuild all six`, using the
  message-file form in Global Constraints.

- [ ] **Control: the committed fixtures reproduce.**

  ```sh
  find /Users/gyorgybalazsi/alt-canton/target -maxdepth 1 -type d -name wasm32-wasip1 -prune -exec rm -rf {} +
  just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton build-contracts > /private/tmp/claude-501/task3-control.log 2>&1; printf 'exit=%s\n' $?
  rg -c 'Creating component' /private/tmp/claude-501/task3-control.log
  git -C /Users/gyorgybalazsi/alt-canton status --short
  ```

  Expected: `exit=0`; `6`; `status` prints nothing.

---

### Task 4: the documentation

**Files:**
- Modify: `/Users/gyorgybalazsi/alt-canton/CLAUDE.md`
- Modify: `/Users/gyorgybalazsi/alt-canton/docs/contract-language.md`
- Modify: `/Users/gyorgybalazsi/alt-canton/CHANGELOG.md`

**Interfaces:**
- Consumes: Task 2's recipe names, and Task 3's `build-contracts`.
- Produces: docs that match the new layout.

- [ ] **Record the failing state.**

  ```sh
  rg -n 'each of the eight crates outside it|Run the suite in six groups|sit outside the workspace|standalone \(excluded from the workspace\)|thirteen focused crates rather than one|Thirteen crates, three layers|Thirteen crates, roughly by layer|^just test-contracts$' /Users/gyorgybalazsi/alt-canton/CLAUDE.md /Users/gyorgybalazsi/alt-canton/docs/contract-language.md
  ```

  Expected: eight lines. Six are in `CLAUDE.md`: the crate count three times, the lint line, "six
  groups", and `just test-contracts` in the code block. Two are in `docs/contract-language.md`. If the
  number is not 8, stop and report.

- [ ] **Edit `CLAUDE.md`, the three crate-count lines.** Replace each exact text below.

  Find:

  ```text
  thirteen focused crates rather than one.
  ```

  Replace with:

  ```text
  thirteen focused crates under `crates/` rather than one, plus the eight guest crates as members.
  ```

  Find:

  ```text
  Thirteen crates, three layers, and a Layer 3 demo
  ```

  Replace with:

  ```text
  Thirteen crates under `crates/`, eight guest crates, three layers, and a Layer 3 demo
  ```

  Find:

  ```text
  **Workspace layout.** Thirteen crates, roughly by layer:
  ```

  Replace with:

  ```text
  **Workspace layout.** Thirteen crates under `crates/`, roughly by layer. The eight guest crates are workspace members too, and this table does not list them:
  ```

- [ ] **Edit `CLAUDE.md`, the lint line.** Find:

  ```markdown
  - Lint: `just lint` — clippy over the workspace **and** each of the eight crates outside it.
    `cargo clippy --workspace` does not reach the example contracts.
  ```

  Replace with:

  ```markdown
  - Lint: `just lint` — clippy over the workspace, which includes the eight guest crates, plus a
    `-D warnings` pass over those eight.
  ```

- [ ] **Edit `CLAUDE.md`, the suite block.** Find `**Run the suite in six groups, never one command.**`
  and replace `six` with `five`. In the code block that follows, delete the line `just test-contracts`.
  Then find the code block's closing line, which is the first line reading exactly three backticks
  after `cargo test -p altcanton-ledger`. After that closing line, insert a blank line and:

  ```markdown
  **The workspace group runs the eight guest crates' tests too.** `just test-contracts` runs them
  alone, and it is not a suite group.
  ```

- [ ] **Edit `CLAUDE.md`, two new bullets.** Find the bullet whose second line reads:

  ```markdown
    Only `just build-contracts` catches drift from wit-bindgen's real output.
  ```

  Insert these two bullets directly after that line:

  ```markdown
  - **The guest crates are root workspace members, listed by name.** rust-analyzer's references
    then reach every guest: one `findReferences` on `altcanton_contract::create` returns all its
    calls. A new guest needs a `members` entry in the root `Cargo.toml` and a `-p` in the `lint` and
    `test-contracts` recipes. A component guest also needs its lines in `build-contracts`. Without
    the `members` entry, cargo refuses to build the guest.
  - **`findReferences` does not return calls that macro output makes.** It searches neither a
    `macro_rules!` body such as `guest!` nor a proc macro's output such as `#[derive(Payload)]`.
    For such a symbol, search the macro's source for its name. Then list the invocation sites with
    an anchored pattern: `rg -n '^altcanton_contract::guest!' --glob '*.rs'` or
    `rg -n 'derive\(.*Payload' --glob '*.rs'`.
  ```

  The backslash in `derive\(` is part of the regex, and it belongs in the file.

- [ ] **Edit `docs/contract-language.md`.** Find:

  ```markdown
  Each guest also carries one test that pins the code refs the host registers. `just test-contracts`
  runs them, because the guests sit outside the workspace and `cargo test --workspace` does not reach
  them.

  `Cargo.toml` for a guest is standalone (excluded from the workspace), with `crate-type = ["cdylib"]`, an
  `altcanton-contract` path dependency, `wit-bindgen-rt`, and a
  `[package.metadata.component]` block pointing at the shared WIT.
  ```

  Replace with:

  ```markdown
  Each guest also carries one test that pins the code refs the host registers. The guests are root
  workspace members, so `cargo test --workspace` runs those tests, and `just test-contracts` runs them
  alone.

  A guest is a root workspace member, listed by name in the root `Cargo.toml`. Its own `Cargo.toml`
  has no `[workspace]` table, and the guest has no lockfile. The manifest has
  `crate-type = ["cdylib"]`, an `altcanton-contract` path dependency, `wit-bindgen-rt`, and a
  `[package.metadata.component]` block pointing at the shared WIT. A new guest also needs a `-p` in
  the `lint` and `test-contracts` recipes, and a component guest needs its lines in `build-contracts`.
  ```

- [ ] **Add the `CHANGELOG.md` entry.** Find the line `### Removed`. Insert this entry as the last
  item of the `### Changed` list, directly above the blank line that precedes `### Removed`:

  ```markdown
  - The eight guest crates are root workspace members (`Cargo.toml`, the guest manifests, `justfile`). They were each their own workspace with their own lockfile, so rust-analyzer loaded only the root and a references query missed every guest call. Now one query on `altcanton_contract::create` returns all of its calls. The guests lost their `[workspace]` tables and lockfiles, and the root `Cargo.lock` raised seven packages by one patch release so no guest takes an older version. `just lint` holds the guests to `-D warnings` with one `-p` list, `just test` no longer runs `test-contracts` first, and `build-contracts` copies from the root `target/`. All six `.wasm` fixtures were rebuilt. The suite now runs in five groups, because the workspace group runs the guest tests.
  ```

- [ ] **Watch it pass.** Run the failing-state `rg` again; it must print nothing. Then:

  ```sh
  rg -c 'Run the suite in five groups' /Users/gyorgybalazsi/alt-canton/CLAUDE.md
  rg -c 'The guest crates are root workspace members, listed by name' /Users/gyorgybalazsi/alt-canton/CLAUDE.md
  rg -c 'The workspace group runs the eight guest crates' /Users/gyorgybalazsi/alt-canton/CLAUDE.md
  rg -c 'The eight guest crates are root workspace members' /Users/gyorgybalazsi/alt-canton/CHANGELOG.md
  rg -n '\\`' /Users/gyorgybalazsi/alt-canton/CLAUDE.md /Users/gyorgybalazsi/alt-canton/docs/contract-language.md /Users/gyorgybalazsi/alt-canton/CHANGELOG.md
  git -C /Users/gyorgybalazsi/alt-canton status --short
  ```

  Expected: `1`, `1`, `1`, `1`; the backslash-backtick search prints nothing; `status` prints
  ` M CHANGELOG.md`, ` M CLAUDE.md` and ` M docs/contract-language.md`, and nothing else.

- [ ] **Commit.**

  ```sh
  git -C /Users/gyorgybalazsi/alt-canton add /Users/gyorgybalazsi/alt-canton/CLAUDE.md /Users/gyorgybalazsi/alt-canton/docs/contract-language.md /Users/gyorgybalazsi/alt-canton/CHANGELOG.md
  ```

  Commit with the subject `Document the guests as root workspace members`, using the message-file
  form in Global Constraints.

---

### Task 5: the suite and the success criterion

**Files:** none change.

**Interfaces:**
- Consumes: Tasks 1–4 on `feature/guests-in-root-workspace`.
- Produces: the evidence for the pull request.

- [ ] **Main session: open a Docker window.** Before dispatching this task, run `ListAgents`. Send
  every session listed as `busy` that works in `alt-canton`: "fix-grepping needs to run four Docker
  test groups in /Users/gyorgybalazsi/alt-canton. Reply when none of yours is running." Wait for each
  reply. Then run `docker ps -q`; it must print nothing. The Docker images were pruned on
  2026-09-13, so the first Docker group pulls the Neo4j image first.

- [ ] **Relay agent: run the five groups, one at a time.** Run each line below as its own command,
  in this order. Each `cargo` line prints its own `exit=`.

  ```sh
  cargo test --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger --exclude altcanton-participant > /private/tmp/claude-501/task5-g1.log 2>&1; printf 'exit=%s\n' $?
  cargo test --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p altcanton-participant -- --test-threads=1 > /private/tmp/claude-501/task5-g2.log 2>&1; printf 'exit=%s\n' $?
  docker ps -q
  cargo test --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p altcanton-store -- --test-threads=3 > /private/tmp/claude-501/task5-g3.log 2>&1; printf 'exit=%s\n' $?
  docker ps -q
  cargo test --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p altcanton-view -- --test-threads=3 > /private/tmp/claude-501/task5-g4.log 2>&1; printf 'exit=%s\n' $?
  docker ps -q
  cargo test --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p altcanton-ledger > /private/tmp/claude-501/task5-g5.log 2>&1; printf 'exit=%s\n' $?
  docker ps -q
  ```

  Expected: every `exit=` line is `exit=0`, and every `docker ps -q` prints nothing.

  **If a group exits non-zero:** keep its log. Run `docker ps -q`; if it prints anything, stop and
  report, and never stop another session's container. Otherwise rerun that one group alone, once.
  A `WaitContainer(StartupTimeout)` that passes on the rerun is the known contention failure; a
  failure that repeats is real, so apply the debugging rules and stop.

- [ ] **Relay agent: count.** Run each line as its own command.

  ```sh
  rg -o '^test result: ok\. [0-9]+ passed' /private/tmp/claude-501/task5-g1.log | awk '{s+=$4} END {print s}'
  rg -o '^test result: ok\. [0-9]+ passed' /private/tmp/claude-501/task5-g2.log | awk '{s+=$4} END {print s}'
  rg -o '^test result: ok\. [0-9]+ passed' /private/tmp/claude-501/task5-g3.log | awk '{s+=$4} END {print s}'
  rg -o '^test result: ok\. [0-9]+ passed' /private/tmp/claude-501/task5-g4.log | awk '{s+=$4} END {print s}'
  rg -o '^test result: ok\. [0-9]+ passed' /private/tmp/claude-501/task5-g5.log | awk '{s+=$4} END {print s}'
  rg 'test result' /private/tmp/claude-501/task5-g1.log /private/tmp/claude-501/task5-g2.log /private/tmp/claude-501/task5-g3.log /private/tmp/claude-501/task5-g4.log /private/tmp/claude-501/task5-g5.log | rg -v '; 0 filtered out;'
  git -C /Users/gyorgybalazsi/alt-canton status --short
  find /Users/gyorgybalazsi/alt-canton/example-contracts /Users/gyorgybalazsi/alt-canton/adversarial-guests -name Cargo.lock
  ```

  Expected: `536`, `100`, `18`, `28`, `6`, total 688. The filtered search prints nothing. `status` and
  `find` print nothing. If a count differs, read which crate's result line moved before drawing any
  conclusion; a test that spawns a child test binary inflates the sum.

- [ ] **Main session: confirm rust-analyzer loaded the guests.** With the LSP tool, run
  `workspaceSymbol` with the query `IncrementOther`. It must return
  `example-contracts/counter/src/lib.rs`, line 33. On the base it returned "No symbols found",
  because the guests were not loaded, and no crate under `crates/` defines that name. If it still
  finds nothing after a few minutes, rust-analyzer has not reloaded the workspace: stop and report
  that Claude Code needs a restart. Do not read a short reference list as a design failure.

- [ ] **Main session: check the success criterion (spec check 7).** `findReferences` at
  `/Users/gyorgybalazsi/alt-canton/crates/altcanton-contract/src/lib.rs`, line 97, character 8.
  Expected: 10 locations — `crates/altcanton-contract/src/lib.rs:97`, `:223` and `:235`;
  `example-contracts/disclosure-lib/src/lib.rs:79`; `example-contracts/token-lib/src/lib.rs:68`;
  `example-contracts/counter/src/lib.rs:26` and `:54`; `example-contracts/iou/src/lib.rs:24`;
  `example-contracts/market/src/lib.rs:52`; `adversarial-guests/probes/src/lib.rs:40`. Run the same
  query at `/Users/gyorgybalazsi/alt-canton/example-contracts/counter/src/lib.rs`, line 26, character
  27; it returns the same 10. On the base the first query returned 5.

- [ ] **Main session: report, then stop.** Paste the exit codes, the counts and the ten locations. Add
  three items for the pull request description:
  - Every existing checkout keeps its old `<guest>/target/` directories, which nothing uses now.
    Delete them with
    `find <checkout>/example-contracts <checkout>/adversarial-guests -maxdepth 2 -type d -name target -prune -exec rm -rf {} +`.
  - The second Solana branch adds `just build-program` and a seventh test group. It conflicts with
    this branch's justfile and suite-list edits, and whichever merges second resolves it.
  - A dependency upgrade after this merges stays a follow-up owned by the pilot: targeted
    (`cargo update -p wasip2 -p libredox`) or general (`cargo update`, which moves the fixtures).

  Pushing, opening the pull request and running `/code-review` are the pilot's call.
