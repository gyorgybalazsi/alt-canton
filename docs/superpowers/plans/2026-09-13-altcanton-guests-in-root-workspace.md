# Guest Crates in the Root Workspace — Implementation Plan

**Goal:** the eight guest crates become root workspace members, so one rust-analyzer references
query returns every call to a contract-API symbol.
**Architecture:** the root `Cargo.toml` lists the eight guests by name, and the guests lose their
own `[workspace]` tables and lockfiles. The root `Cargo.lock` gains the guests and raises seven
packages. The justfile's `lint`, `test`, `test-contracts` and `build-contracts` recipes follow the
new layout, the six `.wasm` fixtures are rebuilt, and the docs say what changed.
**Spec:** `docs/superpowers/specs/2026-09-13-altcanton-guests-in-root-workspace-design.md`
(approved 2026-09-13, merged as `5478ead`).
**Execution:** relay — five tasks in order. Each task consumes the tree the task before it left,
and all five must run in the canonical checkout, so no two run together.

## Global Constraints

- rustc 1.98.1, cargo 1.98.1, cargo-component 0.21.1, just 1.58.0. `rust-toolchain.toml` does not
  change.
- **The base is `main` at `5478ead`.** Every expected value below was measured there on 2026-09-13.
- **Work only in `/Users/gyorgybalazsi/alt-canton`, never in a worktree.** Fixture bytes depend on
  the build path.
- **Commands use absolute paths.** No command opens with `cd`, and no subshell uses `cd`. Use
  `git -C /Users/gyorgybalazsi/alt-canton`, `--manifest-path`, and
  `just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton`.
  The permission checker cannot follow a `cd`, and a prompt stalls unattended work.
- **Never use two globs in one `ls` or `rm`.** Under zsh, one unmatched glob aborts the whole command
  and the other arguments never run. Use `find`.
- **Delete with `find … -exec rm -rf {} +`, and extract archives with `python3`.** `rm` and `tar` are
  not on this repo's permission allowlist, so a bare `rm` or `tar` prompts and stalls unattended work.
  `git`, `cargo`, `just`, `python3`, `find`, `rg`, `sed`, `strings`, `mkdir` and `docker` are allowed.
- Resolve the lockfile online. A failed `--offline` resolve rewrote lockfile entries before it
  exited with an error.
- The root workspace has 13 members on the base and 21 after Task 1.
- No new dependencies. Against the base, the root `Cargo.lock` adds exactly `counter-guest 0.1.0`,
  `disclosure-guest 0.1.0`, `iou-guest 0.1.0`, `market-guest 0.1.0`, `probes-guest 0.1.0`,
  `token-guest 0.1.0` and `wit-bindgen-rt 0.44.0`. It raises exactly `bitflags 2.13.0→2.13.1`,
  `memchr 2.8.2→2.8.3`, `proc-macro2 1.0.106→1.0.107`, `quote 1.0.46→1.0.47`, and `serde`,
  `serde_core` and `serde_derive 1.0.228→1.0.229`. Nothing else in it changes.
- `just lint` exits 0 at exactly these seven warning locations, measured at `5478ead`:
  `crates/altcanton-execution/tests/conformance.rs:110`, `crates/altcanton-ledger/examples/demo.rs:5`
  and `:7`, `crates/altcanton-ledger/src/lib.rs:28`, `crates/altcanton-view/src/pipeline.rs:61` and
  `:508`, and `crates/altcanton-view/tests/e2e_multi_participant.rs:73`.
- Suite on the base: 688 passed — 528 workspace, 100 `altcanton-participant`, 28 `altcanton-view`,
  18 `altcanton-store`, 6 `altcanton-ledger`, 8 `just test-contracts`. After this work: five
  groups, 688 passed — **536** workspace, 100, 28, 18 and 6.
- The six fixtures in `crates/altcanton-execution/tests/fixtures/` all change, and none contains a
  `/Users/` path.
- No Docker test group runs while another session runs one.
- Sum test counts with `grep -oE '^test result: ok\. [0-9]+ passed'`. Put `echo $?` directly after
  a command whose exit code matters, with nothing piped after it.

## Decisions taken while planning

These are mine, taken while the pilot was away. Each is measured, and each is overturnable.

- **The guest lint line carries `--no-deps`.** Without it, `altcanton-contract` becomes a lint
  target under `-D warnings` too, because it is now a workspace member. Measured on a scratch copy
  of `5478ead` with the design applied: a warning injected into `altcanton-contract` failed the
  plain guest line (exit 101) and passed with `--no-deps` (exit 0). A warning injected into
  `counter` failed both forms (exit 101). The spec holds only the guests to `-D warnings`, as today.
- **The manifest edit deletes lines 6–10** in all eight manifests: the three comment lines, the
  `[workspace]` line and the blank line after it. All eight have that layout at `5478ead`, so the
  result keeps exactly one blank line after `edition`.
- **The worktree form of check 2 uses a nested `git archive` copy** under
  `/Users/gyorgybalazsi/alt-canton/.claude/worktrees/`. Cargo's walk-up reads directories, not git
  metadata, so the copy exercises the same path as a worktree. `git worktree add` is not used.
- **Base values are precomputed** and guarded by Task 1's first step. The spec asks plan task 1 to
  record them; measuring them before writing the plan removes every placeholder.

---

### Task 1: the guests join the root workspace

**Files:**
- Modify: `Cargo.toml:3-4`
- Modify: lines 6–10 of `example-contracts/counter/Cargo.toml`, `example-contracts/iou/Cargo.toml`,
  `example-contracts/disclosure-lib/Cargo.toml`, `example-contracts/disclosure/Cargo.toml`,
  `example-contracts/token-lib/Cargo.toml`, `example-contracts/token/Cargo.toml`,
  `example-contracts/market/Cargo.toml`, `adversarial-guests/probes/Cargo.toml`
- Delete: the `Cargo.lock` beside each of those eight manifests
- Modify: `Cargo.lock`

**Interfaces:**
- Consumes: `main` at `5478ead`.
- Produces: branch `feature/guests-in-root-workspace`. The package names `counter-guest`,
  `iou-guest`, `disclosure-lib`, `disclosure-guest`, `probes-guest`, `token-lib`, `token-guest` and
  `market-guest` are root workspace members. Guest build output lands in
  `/Users/gyorgybalazsi/alt-canton/target/`.

- [ ] **Guard the base.** Run:

  ```sh
  git -C /Users/gyorgybalazsi/alt-canton fetch origin
  git -C /Users/gyorgybalazsi/alt-canton diff --stat 5478ead origin/main -- Cargo.toml Cargo.lock justfile rust-toolchain.toml crates example-contracts adversarial-guests
  git -C /Users/gyorgybalazsi/alt-canton status --short
  ```

  The `diff` must print nothing. If it prints anything, **stop and report**: the expected values in
  Global Constraints are stale. `status` must print only `?? .claude/worktrees/`.

- [ ] **Create the branch.**

  ```sh
  git -C /Users/gyorgybalazsi/alt-canton switch -c feature/guests-in-root-workspace origin/main
  ```

- [ ] **Record the failing state.** Run each and compare with the expected output.

  ```sh
  find /Users/gyorgybalazsi/alt-canton/example-contracts /Users/gyorgybalazsi/alt-canton/adversarial-guests -name Cargo.lock | sort
  cargo locate-project --workspace --message-format plain --manifest-path /Users/gyorgybalazsi/alt-canton/example-contracts/counter/Cargo.toml
  ```

  Expected: eight lockfile paths, one per guest. `locate-project` prints
  `/Users/gyorgybalazsi/alt-canton/example-contracts/counter/Cargo.toml`, the guest's own manifest.
  Then use the LSP tool: `findReferences` at `/Users/gyorgybalazsi/alt-canton/crates/altcanton-contract/src/lib.rs`
  line 97, character 8. Expected: 5 locations — `lib.rs:97`, `lib.rs:223`, `lib.rs:235`,
  `example-contracts/disclosure-lib/src/lib.rs:79`, `example-contracts/token-lib/src/lib.rs:68`.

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

- [ ] **Edit the eight guest manifests.** Confirm the layout, then delete lines 6–10 of each.

  ```sh
  for m in example-contracts/counter example-contracts/iou example-contracts/disclosure-lib example-contracts/disclosure example-contracts/token-lib example-contracts/token example-contracts/market adversarial-guests/probes; do sed -n '9p' /Users/gyorgybalazsi/alt-canton/$m/Cargo.toml; done
  ```

  Expected: `[workspace]`, eight times. Then:

  ```sh
  for m in example-contracts/counter example-contracts/iou example-contracts/disclosure-lib example-contracts/disclosure example-contracts/token-lib example-contracts/token example-contracts/market adversarial-guests/probes; do sed -i '' '6,10d' /Users/gyorgybalazsi/alt-canton/$m/Cargo.toml; done
  rg -n '^\[workspace\]|Its own workspace root' /Users/gyorgybalazsi/alt-canton/example-contracts /Users/gyorgybalazsi/alt-canton/adversarial-guests --glob Cargo.toml
  ```

  The `rg` must print nothing. `counter/Cargo.toml` now reads, from the top:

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
  git -C /Users/gyorgybalazsi/alt-canton rm -q example-contracts/counter/Cargo.lock example-contracts/iou/Cargo.lock example-contracts/disclosure-lib/Cargo.lock example-contracts/disclosure/Cargo.lock example-contracts/token-lib/Cargo.lock example-contracts/token/Cargo.lock example-contracts/market/Cargo.lock adversarial-guests/probes/Cargo.lock
  ```

- [ ] **Resolve and raise the root lockfile.** `--precise` takes one package per invocation.

  ```sh
  cargo metadata --format-version 1 --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml > /dev/null
  echo $?
  cargo update --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p memchr --precise 2.8.3
  cargo update --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p proc-macro2 --precise 1.0.107
  cargo update --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p quote --precise 1.0.47
  cargo update --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p serde --precise 1.0.229
  cargo update --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p bitflags@2.13.0 --precise 2.13.1
  cargo metadata --locked --format-version 1 --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml > /dev/null
  echo $?
  ```

  Both `echo $?` print 0. The `serde` update also moves `serde_core` and `serde_derive`.

- [ ] **Watch it pass.**

  ```sh
  find /Users/gyorgybalazsi/alt-canton/example-contracts /Users/gyorgybalazsi/alt-canton/adversarial-guests -name Cargo.lock
  for m in example-contracts/counter example-contracts/iou example-contracts/disclosure-lib example-contracts/disclosure example-contracts/token-lib example-contracts/token example-contracts/market adversarial-guests/probes; do cargo locate-project --workspace --message-format plain --manifest-path /Users/gyorgybalazsi/alt-canton/$m/Cargo.toml; done
  cargo metadata --no-deps --offline --format-version 1 --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml | python3 -c 'import json,sys; print(len(json.load(sys.stdin)["workspace_members"]))'
  ```

  Expected: `find` prints nothing. `locate-project` prints `/Users/gyorgybalazsi/alt-canton/Cargo.toml`
  eight times. The member count prints 21. Then compare the lockfile with the base:

  ```sh
  git -C /Users/gyorgybalazsi/alt-canton show 5478ead:Cargo.lock > /private/tmp/claude-501/base-Cargo.lock
  python3 - /private/tmp/claude-501/base-Cargo.lock /Users/gyorgybalazsi/alt-canton/Cargo.lock <<'PY'
  import sys, tomllib
  def v(p): return {(x["name"], x["version"]) for x in tomllib.load(open(p, "rb"))["package"]}
  a, b = v(sys.argv[1]), v(sys.argv[2])
  removed = {("bitflags","2.13.0"),("memchr","2.8.2"),("proc-macro2","1.0.106"),("quote","1.0.46"),("serde","1.0.228"),("serde_core","1.0.228"),("serde_derive","1.0.228")}
  added = {("bitflags","2.13.1"),("memchr","2.8.3"),("proc-macro2","1.0.107"),("quote","1.0.47"),("serde","1.0.229"),("serde_core","1.0.229"),("serde_derive","1.0.229"),("counter-guest","0.1.0"),("disclosure-guest","0.1.0"),("iou-guest","0.1.0"),("market-guest","0.1.0"),("probes-guest","0.1.0"),("token-guest","0.1.0"),("wit-bindgen-rt","0.44.0")}
  print("lockfile matches:", a - b == removed and b - a == added)
  print("unexpected removed:", sorted((a - b) - removed)); print("unexpected added:", sorted((b - a) - added))
  PY
  ```

  Expected: `lockfile matches: True`, and both unexpected lists empty. If not, re-resolve online
  from a clean tree and compare again.

- [ ] **Build the workspace.**

  ```sh
  cargo build --workspace --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml > /private/tmp/claude-501/task1-build.log 2>&1
  echo $?
  ```

  Expected: 0. The guests now build for the host too; all six component guests linked on macOS when
  measured one at a time.

- [ ] **Commit.**

  ```sh
  git -C /Users/gyorgybalazsi/alt-canton add Cargo.toml Cargo.lock example-contracts/counter/Cargo.toml example-contracts/iou/Cargo.toml example-contracts/disclosure-lib/Cargo.toml example-contracts/disclosure/Cargo.toml example-contracts/token-lib/Cargo.toml example-contracts/token/Cargo.toml example-contracts/market/Cargo.toml adversarial-guests/probes/Cargo.toml
  git -C /Users/gyorgybalazsi/alt-canton commit -m "Make the eight guest crates root workspace members"
  ```

  End the message with the session's `Co-Authored-By` and `Claude-Session` lines.

- [ ] **Check the worktree case (spec check 2).** Cargo's walk-up must stop at the copy's own root.

  ```sh
  mkdir -p /Users/gyorgybalazsi/alt-canton/.claude/worktrees/ws-check
  git -C /Users/gyorgybalazsi/alt-canton archive --format=tar HEAD | python3 -c "import sys, tarfile; tarfile.open(fileobj=sys.stdin.buffer, mode='r|').extractall('/Users/gyorgybalazsi/alt-canton/.claude/worktrees/ws-check')"
  for m in example-contracts/counter example-contracts/iou example-contracts/disclosure-lib example-contracts/disclosure example-contracts/token-lib example-contracts/token example-contracts/market adversarial-guests/probes; do cargo locate-project --workspace --message-format plain --manifest-path /Users/gyorgybalazsi/alt-canton/.claude/worktrees/ws-check/$m/Cargo.toml; done
  find /Users/gyorgybalazsi/alt-canton/.claude/worktrees -maxdepth 1 -type d -name ws-check -prune -exec rm -rf {} +
  ```

  Expected: `/Users/gyorgybalazsi/alt-canton/.claude/worktrees/ws-check/Cargo.toml`, eight times.
  Never touch `.claude/worktrees/orderer-trait`, which belongs to another session.

---

### Task 2: the `test`, `test-contracts` and `lint` recipes

**Files:**
- Modify: `justfile:95-131` (from `# Run the full workspace test suite` through the last `lint` line)
- Modify: `justfile:247-248` (two lines of the `sabotage` comment)

**Interfaces:**
- Consumes: Task 1's member package names.
- Produces: `just lint` holds the guests to `-D warnings` with one `-p` list. `just test` no longer
  depends on `test-contracts`.

- [ ] **Record the failing state.**

  ```sh
  just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton --dry-run lint 2>&1 | rg -c '^cd '
  just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton --dry-run test 2>&1 | rg -c '^cd '
  ```

  Expected: 8, then 8. Both recipes still `cd` into each guest.

- [ ] **Replace `justfile` lines 95–131** with exactly this block:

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
  # warnings stand there on purpose. The second line holds the guests to `-D warnings`, so this
  # recipe fails on a new guest warning. Three unused imports once shipped from a guest when no lint
  # line reached the guests. `cargo clippy` exits 0 on warnings, so without the flag they would print
  # and pass. `--no-deps` keeps the flag off `altcanton-contract`, which the guests depend on and which
  # the workspace line already lints.
  lint:
      cargo clippy --workspace --all-targets
      cargo clippy --no-deps -p counter-guest -p iou-guest -p disclosure-lib -p disclosure-guest -p probes-guest -p token-lib -p token-guest -p market-guest --all-targets -- -D warnings
  ```

- [ ] **Replace the two `sabotage` comment lines.** Replace

  ```just
      # `example-contracts/` is deliberately out of scope — those crates sit outside the workspace, so
      # `cargo test -p` cannot reach them, and `just test-contracts` covers them separately.
  ```

  with

  ```just
      # `example-contracts/` is deliberately out of scope. The discovery below reads only `crates/*`,
      # and `just test-contracts` covers the guests separately.
  ```

  The comment gives no other reason on purpose: `example-contracts/disclosure-lib/src/lib.rs` does
  call these helpers, measured at `5478ead`.

- [ ] **Watch it pass.**

  ```sh
  just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton --dry-run test 2>&1
  just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton test-contracts > /private/tmp/claude-501/task2-tc.log 2>&1
  echo $?
  grep -oE '^test result: ok\. [0-9]+ passed' /private/tmp/claude-501/task2-tc.log | awk '{s+=$4} END {print s}'
  just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton lint > /private/tmp/claude-501/task2-lint.log 2>&1
  echo $?
  rg -o -- '--> [^ ]+' /private/tmp/claude-501/task2-lint.log | sort -u
  ```

  Expected: the dry run of `test` prints only `cargo test --workspace`. `test-contracts` exits 0 and
  sums to 8. `lint` exits 0, and its locations are exactly the seven in Global Constraints.

- [ ] **Cover both paths of the guest lint line.** A guest warning must fail `lint`; a warning in
  `altcanton-contract` must not.

  ```sh
  printf '\npub fn __lint_probe_guest() { let unused_in_guest = 1; }\n' >> /Users/gyorgybalazsi/alt-canton/example-contracts/counter/src/lib.rs
  just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton lint > /private/tmp/claude-501/task2-lint-guest.log 2>&1
  echo $?
  git -C /Users/gyorgybalazsi/alt-canton checkout -- example-contracts/counter/src/lib.rs
  printf '\npub fn __lint_probe_contract() { let unused_in_contract = 1; }\n' >> /Users/gyorgybalazsi/alt-canton/crates/altcanton-contract/src/lib.rs
  just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton lint > /private/tmp/claude-501/task2-lint-contract.log 2>&1
  echo $?
  git -C /Users/gyorgybalazsi/alt-canton checkout -- crates/altcanton-contract/src/lib.rs
  git -C /Users/gyorgybalazsi/alt-canton status --short
  ```

  Expected: the first `echo $?` is non-zero, and its log contains
  `error: unused variable: \`unused_in_guest\``. The second is 0. `status` shows only `justfile`
  modified, plus `?? .claude/worktrees/`.

- [ ] **Commit.**

  ```sh
  git -C /Users/gyorgybalazsi/alt-canton add justfile
  git -C /Users/gyorgybalazsi/alt-canton commit -m "Lint and test the guests as workspace members"
  ```

---

### Task 3: `build-contracts` and the six fixtures

**Files:**
- Modify: `justfile`, the `build-contracts` recipe (its `cp` lines)
- Modify: `crates/altcanton-execution/tests/fixtures/{counter,iou,probes,disclosure,token,market}.wasm`

**Interfaces:**
- Consumes: Task 1's shared `target/`. Task 2's justfile.
- Produces: six fixtures built by the new layout, committed.

- [ ] **Delete the stale per-guest build output.** All six old `<guest>/target/.../<name>_guest.wasm`
  files equal the committed fixtures, so a `cp` left on an old path would pass silently.

  ```sh
  find /Users/gyorgybalazsi/alt-canton/example-contracts /Users/gyorgybalazsi/alt-canton/adversarial-guests -maxdepth 2 -type d -name target -prune -exec rm -rf {} +
  find /Users/gyorgybalazsi/alt-canton/target -maxdepth 1 -type d -name wasm32-wasip1 -prune -exec rm -rf {} +
  find /Users/gyorgybalazsi/alt-canton/example-contracts /Users/gyorgybalazsi/alt-canton/adversarial-guests -maxdepth 2 -type d -name target
  ```

  The last `find` prints nothing.

- [ ] **Watch the old recipe fail.**

  ```sh
  just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton build-contracts > /private/tmp/claude-501/task3-red.log 2>&1
  echo $?
  rg -n 'No such file' /private/tmp/claude-501/task3-red.log
  ```

  Expected: non-zero, with `cp: example-contracts/counter/target/wasm32-wasip1/release/counter_guest.wasm: No such file or directory`.

- [ ] **Replace the `build-contracts` recipe** with exactly this block:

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

  The `cd` lines run inside `just`, so they do not reach the permission checker.

- [ ] **Watch it pass, from scratch.**

  ```sh
  find /Users/gyorgybalazsi/alt-canton/target -maxdepth 1 -type d -name wasm32-wasip1 -prune -exec rm -rf {} +
  just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton build-contracts > /private/tmp/claude-501/task3-build.log 2>&1
  echo $?
  rg -c 'Creating component' /private/tmp/claude-501/task3-build.log
  git -C /Users/gyorgybalazsi/alt-canton diff --stat -- crates/altcanton-execution/tests/fixtures/
  strings /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures/counter.wasm /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures/iou.wasm /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures/probes.wasm /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures/disclosure.wasm /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures/token.wasm /Users/gyorgybalazsi/alt-canton/crates/altcanton-execution/tests/fixtures/market.wasm | rg -c '/Users/'
  ```

  Expected: 0; `6`; the `diff --stat` names all six `.wasm` files; the last command prints nothing
  and exits 1. Fewer than six files means a `cp` still reads an old path. A `/Users/` hit means a
  guest now compiles std code with a panic location. Stop on either.

- [ ] **Run the execution crate's tests on the new fixtures.** It needs no Docker.

  ```sh
  cargo test -p altcanton-execution --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml > /private/tmp/claude-501/task3-exec.log 2>&1
  echo $?
  ```

  Expected: 0. A failure here is a behaviour change; apply the debugging rules, and never commit the
  old fixtures back.

- [ ] **Commit.**

  ```sh
  git -C /Users/gyorgybalazsi/alt-canton add justfile crates/altcanton-execution/tests/fixtures/counter.wasm crates/altcanton-execution/tests/fixtures/iou.wasm crates/altcanton-execution/tests/fixtures/probes.wasm crates/altcanton-execution/tests/fixtures/disclosure.wasm crates/altcanton-execution/tests/fixtures/token.wasm crates/altcanton-execution/tests/fixtures/market.wasm
  git -C /Users/gyorgybalazsi/alt-canton commit -m "Build the fixtures from the root target and rebuild all six"
  ```

- [ ] **Control: the committed fixtures reproduce.**

  ```sh
  find /Users/gyorgybalazsi/alt-canton/target -maxdepth 1 -type d -name wasm32-wasip1 -prune -exec rm -rf {} +
  just --justfile /Users/gyorgybalazsi/alt-canton/justfile --working-directory /Users/gyorgybalazsi/alt-canton build-contracts > /private/tmp/claude-501/task3-control.log 2>&1
  echo $?
  rg -c 'Creating component' /private/tmp/claude-501/task3-control.log
  git -C /Users/gyorgybalazsi/alt-canton status --short -- crates/altcanton-execution/tests/fixtures/
  ```

  Expected: 0; `6`; `status` prints nothing.

---

### Task 4: the documentation

**Files:**
- Modify: `CLAUDE.md:13`, `:18`, `:31-32`, `:38`, `:48`, `:92` (insert after), `:239`
- Modify: `docs/contract-language.md:307-313`
- Modify: `CHANGELOG.md`, the end of `### Changed` (before line 65, `### Removed`)

**Interfaces:**
- Consumes: Task 2's recipe names and Task 3's `build-contracts`.
- Produces: docs that match the new layout.

- [ ] **Record the failing state.**

  ```sh
  rg -n 'each of the eight crates outside it|Run the suite in six groups|sit outside the workspace|standalone \(excluded from the workspace\)|thirteen focused crates rather than one|\*\*Workspace layout\.\*\* Thirteen crates, roughly' /Users/gyorgybalazsi/alt-canton/CLAUDE.md /Users/gyorgybalazsi/alt-canton/docs/contract-language.md
  ```

  Expected: six lines — `CLAUDE.md:13`, `:31`, `:38`, `:239`, and `docs/contract-language.md:308`,
  `:311`.

- [ ] **Edit `CLAUDE.md`.**
  - Line 13: replace `thirteen focused crates rather than one.` with
    `thirteen focused crates under \`crates/\` rather than one, plus the eight guest crates as members.`
  - Line 18: replace `Thirteen crates, three layers, and a Layer 3 demo` with
    `Thirteen crates under \`crates/\`, eight guest crates, three layers, and a Layer 3 demo`.
    Line 19 stays.
  - Lines 31–32: replace

    ```markdown
    - Lint: `just lint` — clippy over the workspace **and** each of the eight crates outside it.
      `cargo clippy --workspace` does not reach the example contracts.
    ```

    with

    ```markdown
    - Lint: `just lint` — clippy over the workspace, which includes the eight guest crates, plus a
      `-D warnings` pass over those eight.
    ```

  - Line 38: replace `**Run the suite in six groups, never one command.**` with
    `**Run the suite in five groups, never one command.**`
  - Line 48: delete the line `just test-contracts` inside the code block.
  - Directly after the code block's closing fence, insert a blank line and this paragraph:

    ```markdown
    **The workspace group runs the eight guest crates' tests too.** `just test-contracts` runs them
    alone, and it is not a suite group.
    ```

  - After the bullet that ends `Only \`just build-contracts\` catches drift from wit-bindgen's real output.`
    (line 92), insert these two bullets:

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

  - Line 239: replace `**Workspace layout.** Thirteen crates, roughly by layer:` with
    `**Workspace layout.** Thirteen crates under \`crates/\`, roughly by layer. The eight guest crates are workspace members too, and this table does not list them:`

- [ ] **Edit `docs/contract-language.md` lines 307–313.** Replace

  ```markdown
  Each guest also carries one test that pins the code refs the host registers. `just test-contracts`
  runs them, because the guests sit outside the workspace and `cargo test --workspace` does not reach
  them.

  `Cargo.toml` for a guest is standalone (excluded from the workspace), with `crate-type = ["cdylib"]`, an
  `altcanton-contract` path dependency, `wit-bindgen-rt`, and a
  `[package.metadata.component]` block pointing at the shared WIT.
  ```

  with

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

- [ ] **Add the `CHANGELOG.md` entry** as the last item of `### Changed`, before the blank line that
  precedes `### Removed`:

  ```markdown
  - The eight guest crates are root workspace members (`Cargo.toml`, the guest manifests, `justfile`). They were each their own workspace with their own lockfile, so rust-analyzer loaded only the root and a references query missed every guest call. Now one query on `altcanton_contract::create` returns all of its calls. The guests lost their `[workspace]` tables and lockfiles, and the root `Cargo.lock` raised seven packages by one patch release so no guest takes an older version. `just lint` holds the guests to `-D warnings` with one `-p` list, `just test` no longer runs `test-contracts` first, and `build-contracts` copies from the root `target/`. All six `.wasm` fixtures were rebuilt. The suite now runs in five groups, because the workspace group runs the guest tests.
  ```

- [ ] **Watch it pass.** Run the failing-state `rg` again; it must print nothing. Then:

  ```sh
  rg -c 'Run the suite in five groups' /Users/gyorgybalazsi/alt-canton/CLAUDE.md
  rg -c 'The guest crates are root workspace members, listed by name' /Users/gyorgybalazsi/alt-canton/CLAUDE.md
  rg -n '^just test-contracts$' /Users/gyorgybalazsi/alt-canton/CLAUDE.md
  ```

  Expected: `1`, `1`, and nothing.

- [ ] **Commit.**

  ```sh
  git -C /Users/gyorgybalazsi/alt-canton add CLAUDE.md docs/contract-language.md CHANGELOG.md
  git -C /Users/gyorgybalazsi/alt-canton commit -m "Document the guests as root workspace members"
  ```

  The message and every earlier one must contain no closing keyword: a squash builds its message
  from them.

---

### Task 5: the suite and the success criterion

**Files:** none change.

**Interfaces:**
- Consumes: Tasks 1–4 on `feature/guests-in-root-workspace`.
- Produces: the evidence for the pull request.

- [ ] **Ask for a Docker window.** Run `ListAgents`. If a session named `solana-execute` is listed,
  send it: "fix-grepping needs to run four Docker test groups in the canonical checkout. Reply when
  none of yours is running." Wait for the reply. Then run `docker ps -q`; it must print nothing.
  The Docker images were pruned on 2026-09-13, so the first Docker group pulls the Neo4j image first.

- [ ] **Run the five groups, one at a time.** Each command writes its own log, and `echo $?` comes
  directly after it.

  ```sh
  cargo test --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml --workspace --exclude altcanton-store --exclude altcanton-view --exclude altcanton-ledger --exclude altcanton-participant > /private/tmp/claude-501/task5-g1.log 2>&1
  echo $?
  cargo test --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p altcanton-participant -- --test-threads=1 > /private/tmp/claude-501/task5-g2.log 2>&1
  echo $?
  docker ps -q
  cargo test --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p altcanton-store -- --test-threads=3 > /private/tmp/claude-501/task5-g3.log 2>&1
  echo $?
  docker ps -q
  cargo test --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p altcanton-view -- --test-threads=3 > /private/tmp/claude-501/task5-g4.log 2>&1
  echo $?
  docker ps -q
  cargo test --manifest-path /Users/gyorgybalazsi/alt-canton/Cargo.toml -p altcanton-ledger > /private/tmp/claude-501/task5-g5.log 2>&1
  echo $?
  docker ps -q
  ```

  Run them as separate commands, not one chained line. Expected: every `echo $?` prints 0, and every
  `docker ps -q` prints nothing.

- [ ] **Count.**

  ```sh
  for g in 1 2 3 4 5; do printf 'g%s ' $g; grep -oE '^test result: ok\. [0-9]+ passed' /private/tmp/claude-501/task5-g$g.log | awk '{s+=$4} END {print s}'; done
  for g in 1 2 3 4 5; do grep 'test result' /private/tmp/claude-501/task5-g$g.log | grep -v '0 filtered out'; done
  ```

  Expected: g1 536, g2 100, g3 18, g4 28, g5 6, total 688. The second loop prints nothing. If a count
  differs, read which crate's result line moved before drawing any conclusion.

- [ ] **Check the success criterion (spec check 7).** With the LSP tool, first query a symbol that
  exists (`workspaceSymbol` for `FieldMap`) to confirm indexing finished. Then run `findReferences`
  at `/Users/gyorgybalazsi/alt-canton/crates/altcanton-contract/src/lib.rs` line 97, character 8.
  Expected: 10 locations — `crates/altcanton-contract/src/lib.rs:97`, `:223`, `:235`;
  `example-contracts/disclosure-lib/src/lib.rs:79`; `example-contracts/token-lib/src/lib.rs:68`;
  `example-contracts/counter/src/lib.rs:26` and `:54`; `example-contracts/iou/src/lib.rs:24`;
  `example-contracts/market/src/lib.rs:52`; `adversarial-guests/probes/src/lib.rs:40`. Run the same
  query at `/Users/gyorgybalazsi/alt-canton/example-contracts/counter/src/lib.rs` line 26, character
  27; it returns the same 10.

- [ ] **Stop and report.** Paste the exit codes, the counts and the ten locations. Pushing, opening
  the pull request and running `/code-review` are the pilot's call.
