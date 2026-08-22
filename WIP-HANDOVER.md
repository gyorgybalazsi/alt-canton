# WIP handover — moving item 5's helper back where §14 put it

**Delete this file before opening the pull request.** It exists only to carry state across a session
boundary.

## Why this branch exists

PR #35 shipped §14 item 5 as constructors on `Command`, in `altcanton-execution`, which took a normal
dependency on `altcanton-contract`. The codegen spec's §14 item 5 says the helper is
**`create_args`**, that it lives in **`altcanton-contract`**, and — the sentence that settles it —
**"Neither needs a host change."** The shipped version was a host change.

The pilot reviewed the argument and chose to do the follow-up. Nothing about the merged code is
broken; this is a layering correction against an explicit spec constraint.

## State: edits applied, **nothing verified**

No build, no test, no clippy has run against these edits. The last command was interrupted before it
produced output. **Assume it does not compile until you have seen it compile.**

Four files are modified, committed on `refactor/create-args-in-contract` as a WIP commit:

- `crates/altcanton-contract/src/lib.rs` — gains `create_args<T: Template>` returning
  `Result<(&'static str, &'static str, serde_json::Value), serde_json::Error>`, and
  `exercise_args<C: Choice>` returning `Result<(&'static str, serde_json::Value), _>`. Placed just
  above the `// These four propagate a decode failure` comment.
- `crates/altcanton-execution/src/interp.rs` — the whole `impl Command { … }` block is deleted.
- `crates/altcanton-execution/Cargo.toml` — `altcanton-contract` moved from `[dependencies]` to
  `[dev-dependencies]`, beside the existing `token-lib` dev-dependency, with a comment saying why
  both are dev-only.
- `crates/altcanton-execution/tests/cross_package.rs` — the two item-5 tests build the command from
  the returned parts instead of calling `Command::create` / `Command::exercise`. New import line
  `use altcanton_contract::{create_args, exercise_args};`.

## What remains

1. **Compile and test.** `cargo test -p altcanton-execution --test cross_package` first — that is
   where a mistake will surface. Then `cargo test -p altcanton-contract`.
2. **Check nothing else called the old constructors.** `rg "Command::create|Command::exercise"`.
3. `just build-contracts` — expect **no fixture movement**. `altcanton-contract` gains only two
   functions, and dead code is not emitted, so all six `.wasm` should be byte-identical. If any
   moves, find out why before continuing.
4. **Update the four documents that describe the shipped shape.** They currently describe
   constructors on `Command`:
   - `docs/contract-language.md`, the "A client builds commands from the same types" subsection —
     the code sample and the paragraph about `Result`, plus the wrong-target note that references
     issue #40.
   - `docs/superpowers/specs/2026-08-21-altcanton-cross-package-design.md` §9 — it lists two new
     internal edges. One is now dev-only; the normal edge is gone. The paragraph about `token-lib`
     being a workspace-excluded path dependency still applies, because the dev-dependency stays.
   - `CHANGELOG.md`, the typed-client-commands entry — it says the helper does not go where §14 put
     it. It now does. Say that the earlier placement was corrected before release rather than
     rewriting history silently.
   - `HANDOVER.md` — the "§14 item 5, and the decision taken for it" section, and the decision item
     in "Decisions taken while the pilot slept".
5. **Run the five groups.** non-Docker, `altcanton-store`, `altcanton-view`, `altcanton-ledger`,
   `just test-contracts`. Use `-- --test-threads=3` for view if containers time out.
6. `just lint` — expect exit 0 and the same 7 workspace warnings.
7. Delete this file, commit, open the PR, review until it converges, merge.

## Things that will bite

- **`exercise_args` is not in §14.** §14 names only `create_args`. It is the counterpart, because a
  choice name written as a string carries the hazard a code ref written as a string did. Say so in
  the PR rather than letting a reviewer find an unexplained extra.
- **The dev-dependencies are the point, not an oversight.** A dev-dependency is not a host change:
  no host source mentions `Template`, and no consumer of `altcanton-execution` sees it. Keeping both
  is what lets the two tests still prove a client and a guest share one type. If you drop them, that
  proof has to move into `token-lib`'s own tests and the end-to-end assertion is lost.
- **Issue #41's hazard is unchanged by this branch**, and #40's wrong-target hazard now belongs to
  `exercise_args` rather than `Command::exercise`. Update the wording in #40 if you touch it.

## The state you are branching from

`main` is `69d132c`, the merge of PR #35. That PR went through twelve review rounds and seven code
fixes; `HANDOVER.md` on `main` records all of it, including the decisions taken autonomously. Read
that file before this one if you have not.
