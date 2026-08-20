# Guest Dispatch Codegen Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Derive a guest's seven WIT dispatch tables from one list of templates and one list of choices. A row then cannot be present in one table and missing from another.

**Architecture:** A `macro_rules!` macro named `guest!` lives in `altcanton-contract`. The four per-choice exports iterate the `choices` list; the three per-template exports iterate the union of `templates` and every listed choice's `Choice::Tpl`. Names come from `Template::name()` and `Choice::NAME`, so no string literal appears. `counter`, `iou`, and `disclosure` convert; `probes` keeps a hand-written table and moves to `adversarial-guests/`, because two of its rows exist to be wrong.

**Tech Stack:** Rust edition 2024, rustc 1.97.1, MSRV 1.93. `cargo-component` 0.21.1 with wit-bindgen 0.41.0 for the guests. No new dependency.

**Spec:** `docs/superpowers/specs/2026-08-20-altcanton-guest-dispatch-codegen-design.md`

## Global Constraints

- **Never commit to `main`.** Work on `feature/guest-dispatch-codegen`, which already holds the spec commit `4d95154`. The pilot merges.
- **Stage files explicitly.** Use `git add <path>`. Never `git add -A` or `git add .`.
- **Do not reformat.** `cargo fmt --check` fails on 422 pre-existing diffs across the workspace. That is the repo's compact style, not drift. Never run `cargo fmt`.
- **Commit trailer, exactly:** `Co-Authored-By: Claude Opus 5 (1M context) <noreply@anthropic.com>`
- **Docker must run** for the Neo4j-backed suites. Always pass `-- --test-threads=1` to workspace test runs, because testcontainers contend in parallel.
- **Guest crates are outside the workspace.** Rebuild a fixture with `just build-contracts`, which runs `cargo component build --release` and copies each artifact into `crates/altcanton-execution/tests/fixtures/`. Use absolute paths in any manual command; a persisting shell `cd` has cost time in this repo before.
- **Pre-existing clippy warnings** live in `altcanton-view`, `altcanton-ledger`, and the `altcanton-execution` tests. Flag only new ones.
- **No CI exists.** There is no `.github/workflows`, and `gh pr checks` reports nothing. Every quality claim rests on a local run whose output you paste.
- **Two open points the spec delegated here are decided.** The macro lives in a new `guest.rs` module (§16 item 2). The empty-`templates` diagnostic gets its own macro arm (§16 item 5). Both are implemented in Task 1.

---

## File Structure

**Created**

| File | Responsibility |
|---|---|
| `crates/altcanton-contract/src/guest.rs` | `same_module` plus the `guest!` macro, and their unit tests |
| `crates/altcanton-contract/src/bindings.rs` | A test-only stand-in for wit-bindgen's generated module, so the macro is testable without `cargo component` |
| `adversarial-guests/README.md` | States what the directory is and why its table is hand-written |

**Modified**

| File | Change |
|---|---|
| `crates/altcanton-contract/src/lib.rs` | Two module declarations and one re-export |
| `example-contracts/counter/src/lib.rs` | Replace lines 4-5 and 55-109 with a `guest!` invocation |
| `example-contracts/iou/src/lib.rs` | Same shape |
| `example-contracts/disclosure/src/lib.rs` | Same shape; three templates exercise the union |
| `example-contracts/probes/src/lib.rs` | One comment; the table stays hand-written |
| `Cargo.toml` | `exclude` gains `"adversarial-guests"` |
| `justfile` | Two `probes` source paths |
| `docs/contract-language.md` | The guest-crate section, the limitations list, the currency list |
| `CHANGELOG.md` | One entry |

**Moved**

`example-contracts/probes/` → `adversarial-guests/probes/` (four tracked files).

---

## Task 1: The `guest!` macro

**Files:**
- Create: `crates/altcanton-contract/src/guest.rs`
- Create: `crates/altcanton-contract/src/bindings.rs`
- Modify: `crates/altcanton-contract/src/lib.rs:1`
- Test: `crates/altcanton-contract/src/guest.rs` (a `#[cfg(test)] mod tests` inside it)

**Interfaces:**
- Consumes: the existing `Template`, `Choice`, `Ledger` traits and the seven dispatch helpers in `crates/altcanton-contract/src/lib.rs`. None of them change.
- Produces: `altcanton_contract::guest!` with the invocation form `guest! { templates: [T, ..], choices: [C, ..] }`, and `altcanton_contract::same_module(a: &str, b: &str) -> bool`. The expansion declares `HostLedger` and `Component` in the calling crate and resolves the generated bindings at `crate::bindings`. Tasks 2 and 3 consume the macro.

Everything in this task except Step 1 is Docker-free and needs no `cargo component`. Step 1 runs the
full workspace suite to record the baseline, and the Neo4j-backed suites in it need Docker.

- [ ] **Step 1: Record the baseline**

The spec's §9.2 requires a measured baseline, because the baseline is the comparison. `HANDOVER.md` records 182 tests at `111c9e4`, which is not the current tip.

Run: `cargo test --workspace -- --test-threads=1 2>&1 | rg "^test result" | tail -30`

Paste the totals into the task's report. Docker must be running. Expected: all pass. If anything fails before you change a line, stop and report it — you cannot attribute a later failure without this number.

- [ ] **Step 2: Write the test-only stand-in for the generated bindings**

Create `crates/altcanton-contract/src/bindings.rs`. The macro resolves `crate::bindings`, so inside this crate that path must exist for the tests to compile. The signatures mirror `crates/altcanton-execution/wit/contract.wit`.

```rust
//! See the module comment in `lib.rs`. Signatures mirror `wit/contract.wit`.
#![allow(dead_code)]

pub trait Guest {
    fn exercise_choice(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Result<Vec<u8>, String>;
    fn signatories(t: String, ca: Vec<u8>) -> Vec<String>;
    fn observers(t: String, ca: Vec<u8>) -> Vec<String>;
    fn controllers(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Vec<String>;
    fn choice_observers(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Vec<String>;
    fn consuming(t: String, c: String) -> bool;
    fn precond(t: String, ca: Vec<u8>) -> Result<(), String>;
}

pub mod alt { pub mod contract { pub mod ledger {
    pub fn create(_code_ref: &str, _args: &[u8]) -> String { "cid:0".to_string() }
    pub fn fetch(_cid: &str) -> Result<Vec<u8>, String> { Err("no fetch".into()) }
    pub fn exercise(_cid: &str, _c: &str, _a: &[u8]) -> Result<Vec<u8>, String> { Err("no exercise".into()) }
    pub fn log(_msg: &str) {}
}}}

macro_rules! __stub_export { ($($t:tt)*) => {}; }
pub(crate) use __stub_export as export;
```

- [ ] **Step 3: Create `guest.rs` with only the `same_module` test**

Nothing implements `same_module` yet. That is the point — the next step watches the test fail.

Create `crates/altcanton-contract/src/guest.rs`:

```rust
//! Generates a guest's WIT exports from its `Template` and `Choice` types.
//!
//! A guest must answer seven exported functions, each of which receives a template name as a
//! string and has to recover the Rust type it names. Writing that by hand means writing the same
//! name up to seven times, and an omission is silent in four of the seven. See
//! `docs/superpowers/specs/2026-08-20-altcanton-guest-dispatch-codegen-design.md` §2.

#[cfg(test)]
mod tests {
    #[test]
    fn same_module_separates_packages() {
        assert!(super::same_module("demo#Counter", "demo#Note"));
        assert!(super::same_module("solo", "solo"));
        assert!(!super::same_module("counter#C", "count#C"));
        assert!(!super::same_module("demo#C", "otherpkg#C"));
        assert!(!super::same_module("demo#C", "demo2#C"));
    }
}
```

- [ ] **Step 4: Declare both modules in `lib.rs`**

Modify `crates/altcanton-contract/src/lib.rs`. Insert after line 1, `use serde::{Serialize, de::DeserializeOwned};`:

```rust

mod guest;

/// Stands in for the `bindings` module `cargo component` generates in a guest crate, so the
/// `guest!` macro can be exercised here without `cargo component` or a Wasm target. The real
/// module is generated from `crates/altcanton-execution/wit/contract.wit`; these signatures must
/// match it, and the guest-fixture rebuild is what catches drift.
#[cfg(test)]
pub mod bindings;
```

Do **not** add the `pub use guest::same_module;` re-export yet. The function does not exist, so the
re-export would fail to resolve and hide the error this task is about to look for.

- [ ] **Step 5: Run the test and watch it fail**

Run: `cargo test -p altcanton-contract`

Expected: compilation fails, four times over, once per assertion:

```
error[E0425]: cannot find function `same_module` in module `super`
```

- [ ] **Step 6: Implement `same_module` and make it pass**

Insert into `guest.rs`, between the `//!` module comment and `#[cfg(test)]`. Leave exactly one blank
line above the doc comment and none between the doc comment and `pub const fn`:

```rust
/// True when two code refs name the same module, which is the text before the first `#`.
///
/// A ref with no `#` is its own module, matching `altcanton_execution::wire::split_code_ref`.
pub const fn same_module(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut i = 0;
    loop {
        let (a_done, b_done) = (i >= a.len(), i >= b.len());
        if a_done || b_done {
            return a_done && b_done;
        }
        let (x, y) = (a[i], b[i]);
        if x == b'#' || y == b'#' {
            return x == y;
        }
        if x != y {
            return false;
        }
        i += 1;
    }
}

/// Generates a guest's `HostLedger`, its `impl Guest` dispatch, and its `export!` call.
///
/// The four per-choice exports iterate `choices`, and the three per-template exports iterate the
/// union of `templates` and every listed choice's `Choice::Tpl`. So no template and no choice can
/// be known to one export and unknown to another.
///
/// `templates` lists what this package defines, never what it imports. A `const` assertion rejects
/// a type whose `CODE_REF` names another module.
///
/// The expansion declares `HostLedger` and `Component` in the calling crate, and it resolves the
/// generated bindings at `crate::bindings`.
///
/// ```ignore
/// altcanton_contract::guest! {
///     templates: [Counter],
///     choices:   [Increment, IncrementOther, Recur],
/// }
/// ```
```

Then add the re-export to `lib.rs`, directly under `mod guest;`:

```rust
pub use guest::same_module;
```

Run: `cargo test -p altcanton-contract`

Expected: 2 passed — the new `same_module_separates_packages` plus the pre-existing
`tests::author_choice_runs_against_mock_ledger`.

- [ ] **Step 7: Write the dispatch-table tests and watch them fail**

Insert all of this into `guest.rs`'s `mod tests`, directly after the opening brace and above the
`same_module_separates_packages` test. It defines the fixtures, invokes the macro that does not yet
exist, and asserts against the table the macro will generate.

```rust

    use crate::bindings::Guest as _;
    use crate::{Choice, Ledger, Party, Template, encode};
    use serde::{Deserialize, Serialize};

    #[derive(Serialize, Deserialize)]
    pub struct Counter { pub owner: String, pub count: i64 }
    impl Template for Counter {
        const CODE_REF: &'static str = "demo#Counter";
        fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] }
        fn observers(&self) -> Vec<Party> { vec!["watcher".to_string()] }
        fn precond(&self) -> Result<(), String> {
            if self.count < 0 { Err("count must be >= 0".into()) } else { Ok(()) }
        }
    }

    /// A template with no choices, so it reaches the table only through `templates`.
    #[derive(Serialize, Deserialize)]
    pub struct Note { pub owner: String }
    impl Template for Note {
        const CODE_REF: &'static str = "demo#Note";
        fn signatories(&self) -> Vec<Party> { vec![self.owner.clone()] }
    }

    #[derive(Serialize, Deserialize)]
    pub struct Bump;
    impl Choice for Bump {
        type Tpl = Counter;
        const NAME: &'static str = "Bump";
        const CONSUMING: bool = true;
        fn controllers(&self, t: &Counter) -> Vec<Party> { vec![t.owner.clone()] }
        fn choice_observers(&self, _t: &Counter) -> Vec<Party> { vec!["peer".to_string()] }
        fn exercise(self, _l: &dyn Ledger, _t: Counter) -> Result<Vec<u8>, String> { Ok(Vec::new()) }
    }

    crate::guest! {
        templates: [Counter, Note],
        choices:   [Bump],
    }

    fn counter_args() -> Vec<u8> { encode(&Counter { owner: "alice".into(), count: 1 }) }

    #[test]
    fn every_per_choice_export_answers_for_a_listed_choice() {
        let (ca, a) = (counter_args(), encode(&Bump));
        assert!(Component::consuming("Counter".into(), "Bump".into()));
        assert_eq!(
            Component::controllers("Counter".into(), ca.clone(), "Bump".into(), a.clone()),
            vec!["alice".to_string()]
        );
        assert_eq!(
            Component::choice_observers("Counter".into(), ca.clone(), "Bump".into(), a.clone()),
            vec!["peer".to_string()]
        );
        assert!(Component::exercise_choice("Counter".into(), ca, "Bump".into(), a).is_ok());
    }

    #[test]
    fn every_per_template_export_answers_for_a_listed_template() {
        let ca = counter_args();
        assert_eq!(Component::signatories("Counter".into(), ca.clone()), vec!["alice".to_string()]);
        assert_eq!(Component::observers("Counter".into(), ca.clone()), vec!["watcher".to_string()]);
        assert_eq!(Component::precond("Counter".into(), ca), Ok(()));
    }

    #[test]
    fn a_template_with_no_choices_still_gets_its_rows() {
        let ca = encode(&Note { owner: "bob".into() });
        assert_eq!(Component::signatories("Note".into(), ca.clone()), vec!["bob".to_string()]);
        assert_eq!(Component::observers("Note".into(), ca.clone()), Vec::<String>::new());
        assert_eq!(Component::precond("Note".into(), ca), Ok(()));
    }

    #[test]
    fn precond_still_reports_an_author_failure() {
        let ca = encode(&Counter { owner: "alice".into(), count: -1 });
        assert_eq!(Component::precond("Counter".into(), ca), Err("count must be >= 0".to_string()));
    }

    #[test]
    fn an_unknown_template_is_rejected_by_precond_and_named() {
        let err = Component::precond("Nope".into(), counter_args()).unwrap_err();
        assert!(err.contains("Nope"), "message should name the template, got: {err}");
    }

    #[test]
    fn an_unknown_choice_is_rejected_by_exercise_choice_and_named() {
        let err = Component::exercise_choice("Counter".into(), counter_args(), "Ghost".into(), b"null".to_vec())
            .unwrap_err();
        assert!(err.contains("Ghost"), "message should name the choice, got: {err}");
    }

    // Sub-project 2 gives these five exports an error channel. Pinning today's answers makes that
    // change visible in a diff. See the spec, §9.1 and §14 item 1.
    #[test]
    fn the_five_channelless_exports_stay_silent_for_now() {
        let (ca, a) = (counter_args(), encode(&Bump));
        assert_eq!(Component::signatories("Nope".into(), ca.clone()), Vec::<String>::new());
        assert_eq!(Component::observers("Nope".into(), ca.clone()), Vec::<String>::new());
        assert_eq!(
            Component::controllers("Counter".into(), ca.clone(), "Ghost".into(), a.clone()),
            Vec::<String>::new()
        );
        assert_eq!(
            Component::choice_observers("Counter".into(), ca, "Ghost".into(), a),
            Vec::<String>::new()
        );
        assert!(!Component::consuming("Counter".into(), "Ghost".into()));
    }
```

Run: `cargo test -p altcanton-contract`

Expected: compilation fails. The first error is the one that matters, and the rest cascade from it:

```
error[E0433]: cannot find `guest` in `crate`
error[E0433]: cannot find type `Component` in this scope
```

- [ ] **Step 8: Write the macro and make the tests pass**

Insert into `guest.rs`, between `same_module` and `#[cfg(test)]`:

````rust
// `crate::bindings` is deliberate: a `macro_rules!` expansion resolves `crate` against the crate it
// expands into, which is the guest crate holding the generated bindings. `$crate` would resolve to
// `altcanton-contract`, which has no such module outside tests. Never apply clippy's suggestion here.
#[allow(clippy::crate_in_macro_def)]
#[macro_export]
macro_rules! guest {
    (templates: [] $(, choices: [$($ignored:ty),* $(,)?])? $(,)?) => {
        compile_error!("guest! needs at least one template; list every template this package defines");
    };
    (
        templates: [$first:ty $(, $tpl:ty)* $(,)?],
        choices:   [$($ch:ty),* $(,)?]
        $(,)?
    ) => {
        const _: () = {
            $(assert!(
                $crate::same_module(
                    <$tpl as $crate::Template>::CODE_REF,
                    <$first as $crate::Template>::CODE_REF,
                ),
                "guest!: a listed template belongs to another module"
            );)*
            $(assert!(
                $crate::same_module(
                    <<$ch as $crate::Choice>::Tpl as $crate::Template>::CODE_REF,
                    <$first as $crate::Template>::CODE_REF,
                ),
                "guest!: a listed choice's template belongs to another module"
            );)*
        };

        struct HostLedger;
        impl $crate::Ledger for HostLedger {
            fn create(&self, code_ref: &str, args: &[u8]) -> String {
                crate::bindings::alt::contract::ledger::create(code_ref, args)
            }
            fn fetch(&self, cid: &str) -> Result<Vec<u8>, String> {
                crate::bindings::alt::contract::ledger::fetch(cid)
            }
            fn exercise(&self, cid: &str, choice: &str, arg: &[u8]) -> Result<Vec<u8>, String> {
                crate::bindings::alt::contract::ledger::exercise(cid, choice, arg)
            }
            fn log(&self, msg: &str) {
                crate::bindings::alt::contract::ledger::log(msg)
            }
        }

        struct Component;
        impl crate::bindings::Guest for Component {
            fn exercise_choice(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Result<Vec<u8>, String> {
                $(if t == <<$ch as $crate::Choice>::Tpl as $crate::Template>::name()
                    && c == <$ch as $crate::Choice>::NAME
                {
                    return $crate::run_choice::<$ch>(&HostLedger, &ca, &a);
                })*
                Err(format!("no choice {c} on {t}"))
            }
            fn controllers(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Vec<String> {
                $(if t == <<$ch as $crate::Choice>::Tpl as $crate::Template>::name()
                    && c == <$ch as $crate::Choice>::NAME
                {
                    return $crate::choice_controllers::<$ch>(&ca, &a);
                })*
                Vec::new()
            }
            fn choice_observers(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Vec<String> {
                $(if t == <<$ch as $crate::Choice>::Tpl as $crate::Template>::name()
                    && c == <$ch as $crate::Choice>::NAME
                {
                    return $crate::choice_observers_of::<$ch>(&ca, &a);
                })*
                Vec::new()
            }
            fn consuming(t: String, c: String) -> bool {
                $(if t == <<$ch as $crate::Choice>::Tpl as $crate::Template>::name()
                    && c == <$ch as $crate::Choice>::NAME
                {
                    return $crate::choice_consuming::<$ch>();
                })*
                false
            }
            fn signatories(t: String, ca: Vec<u8>) -> Vec<String> {
                if t == <$first as $crate::Template>::name() {
                    return $crate::tpl_signatories::<$first>(&ca);
                }
                $(if t == <$tpl as $crate::Template>::name() {
                    return $crate::tpl_signatories::<$tpl>(&ca);
                })*
                $(if t == <<$ch as $crate::Choice>::Tpl as $crate::Template>::name() {
                    return $crate::tpl_signatories::<<$ch as $crate::Choice>::Tpl>(&ca);
                })*
                Vec::new()
            }
            fn observers(t: String, ca: Vec<u8>) -> Vec<String> {
                if t == <$first as $crate::Template>::name() {
                    return $crate::tpl_observers::<$first>(&ca);
                }
                $(if t == <$tpl as $crate::Template>::name() {
                    return $crate::tpl_observers::<$tpl>(&ca);
                })*
                $(if t == <<$ch as $crate::Choice>::Tpl as $crate::Template>::name() {
                    return $crate::tpl_observers::<<$ch as $crate::Choice>::Tpl>(&ca);
                })*
                Vec::new()
            }
            fn precond(t: String, ca: Vec<u8>) -> Result<(), String> {
                if t == <$first as $crate::Template>::name() {
                    return $crate::tpl_precond::<$first>(&ca);
                }
                $(if t == <$tpl as $crate::Template>::name() {
                    return $crate::tpl_precond::<$tpl>(&ca);
                })*
                $(if t == <<$ch as $crate::Choice>::Tpl as $crate::Template>::name() {
                    return $crate::tpl_precond::<<$ch as $crate::Choice>::Tpl>(&ca);
                })*
                Err(format!("unknown template {t}"))
            }
        }

        crate::bindings::export!(Component with_types_in crate::bindings);
    };
}
````

Run: `cargo test -p altcanton-contract`

Expected: 9 passed. The doctest on `guest!` is marked `ignore`, so it reports as ignored.

If `every_per_choice_export_answers_for_a_listed_choice` fails on `choice_observers`, check that
`Bump` overrides `Choice::choice_observers`; the trait's default returns an empty vector.

- [ ] **Step 9: Prove the empty-`templates` guard can fail**

The last session's lesson was that an assertion nobody has watched fail is unproven. Temporarily change the invocation in `guest.rs`'s test module to `templates: []`:

```rust
    crate::guest! {
        templates: [],
        choices:   [Bump],
    }
```

Run: `cargo test -p altcanton-contract`

Expected: compilation fails with `error: guest! needs at least one template; list every template this package defines`.

Restore `templates: [Counter, Note]` and re-run to confirm 9 passed. Do not commit the temporary edit.

- [ ] **Step 10: Prove the module guard can fail**

Temporarily change `Note`'s code ref in the test module:

```rust
        const CODE_REF: &'static str = "otherpkg#Note";
```

Run: `cargo test -p altcanton-contract`

Expected: compilation fails with `error[E0080]: evaluation panicked: guest!: a listed template belongs to another module`.

Restore `"demo#Note"` and re-run to confirm 9 passed. Do not commit the temporary edit.

- [ ] **Step 11: Check clippy**

Run: `cargo clippy -p altcanton-contract --all-targets`

Expected: no warnings. This crate has none today, so any warning here is yours.

If clippy reports `empty line after doc comment`, remove the blank line it points at. Assembling the
file across Steps 6, 7, and 8 can leave one between a doc comment and the item it documents.

**Never run `cargo clippy --fix` on this crate.** Step 8's `#[allow(clippy::crate_in_macro_def)]` is
what silences this lint. Without it, clippy warns that `crate` references the macro call's crate, and
suggests rewriting `crate::bindings` to `$crate::bindings`. That suggestion is wrong, and it would
break every guest. `$crate` resolves to `altcanton-contract`, which has no `bindings` module outside
its own tests.
The allow is what makes this step pass, and its comment says why.

- [ ] **Step 12: Commit**

```bash
git add crates/altcanton-contract/src/guest.rs \
        crates/altcanton-contract/src/bindings.rs \
        crates/altcanton-contract/src/lib.rs
git commit -F - <<'MSG'
feat(contract): generate a guest's dispatch from its types

A guest hand-writes seven dispatch tables that must agree. An omitted
row is silent in four of the seven, and a missing `consuming` row
records a consuming exercise as non-consuming.

`guest!` derives all seven from one list of templates and one list of
choices. The four per-choice exports iterate one list, and the three
per-template exports iterate the union of the template list and every
listed choice's `Choice::Tpl`. So no row can be present in one table
and absent from another.

A `const` assertion rejects a type whose `CODE_REF` names another
module, because the table keys on the bare template name while the host
routes on the module.

The tests run against a stand-in for wit-bindgen's output, so they need
neither Docker nor `cargo component`. No guest uses the macro yet.

Co-Authored-By: Claude Opus 5 (1M context) <noreply@anthropic.com>
MSG
```

---

## Task 2: Convert `counter`

**Files:**
- Modify: `example-contracts/counter/src/lib.rs:4-5` and `:55-109`
- Rebuild: `crates/altcanton-execution/tests/fixtures/counter.wasm`

**Interfaces:**
- Consumes: `altcanton_contract::guest!` from Task 1.
- Produces: the conversion recipe that Task 3 applies twice. Nothing depends on this task's code.

`counter` goes first because the spike already converted it, so a failure here is a transcription error rather than a design problem.

**Delete bottom-up.** Remove the plumbing block first, then the two imports. Deleting lines 4-5 first
shifts every later line number by two.

- [ ] **Step 1: Delete the plumbing block**

Delete lines 55-109 of `example-contracts/counter/src/lib.rs`. That span holds:

- the `// ---- fixed guest plumbing ----` comment;
- `struct HostLedger` and its impl;
- `struct Component`;
- the whole `impl Guest` block;
- the `bindings::export!` line.

Put the macro invocation in their place:

```rust
altcanton_contract::guest! {
    templates: [Counter],
    choices:   [Increment, IncrementOther, Recur],
}
```

`Recur` stays in this guest. It drives `nesting.rs:32`, which asserts a trap at `MAX_DEPTH`, and it is
adversarial but perfectly expressible.

- [ ] **Step 2: Delete the two plumbing imports**

Remove lines 4 and 5 of `example-contracts/counter/src/lib.rs`:

```rust
use bindings::Guest;
use bindings::alt::contract::ledger as imports;   // confirm this path from the generated bindings.rs
```

Keep line 2 (`mod bindings;`), line 6 (`use altcanton_contract::{self as ac, Choice, Ledger, Template};`), and line 7 (`use serde::{Deserialize, Serialize};`). All four names in line 6 stay in use: `ac` for `ac::create`, `Ledger` in each `exercise` signature, and `Template`/`Choice` for the impls.

- [ ] **Step 3: Confirm the file length**

Run: `wc -l example-contracts/counter/src/lib.rs`

Expected: 56. The spike produced exactly that, so a different number means the deletion boundaries were
wrong.

- [ ] **Step 4: Rebuild the fixture**

Run: `just build-contracts`

Expected: four components build and copy. `git status --short` shows exactly one modified file,
`crates/altcanton-execution/tests/fixtures/counter.wasm`. No `src/bindings.rs` changes, because
wit-bindgen 0.41.0 regenerates them byte-identically.

**Expect a larger `counter.wasm` diff than your edit explains, and do not chase it.** The committed
`counter.wasm` is stale. It was last committed at `49e24c9`, early in Layer 2. Rebuilding it from its
own unchanged source and lockfile already produces different bytes, because the toolchain moved on.
The other three fixtures were rebuilt far more recently, and all three verifiably rebuild to their
exact committed hashes. So a modified `iou.wasm`, `disclosure.wasm`, or `probes.wasm` at this step means
something real went wrong; a modified `counter.wasm` does not.

I confirmed the stale artifact is harmless before writing this plan: the 23 tests in Step 5 all pass
against a freshly rebuilt, pre-macro `counter.wasm`.

- [ ] **Step 5: Run every suite that consumes `counter`**

Run:

```bash
cargo test -p altcanton-execution --test toolchain --test metadata --test interpret --test nesting \
  --test validation --test conformance --test conformance_commit --test e2e -- --test-threads=1
```

Expected: 24 passed — conformance 12, conformance_commit 3, e2e 1, interpret 2, metadata 2, nesting 2,
toolchain 1, validation 1. Docker must be running for `conformance_commit` and `e2e`.

Those eight files are every consumer of `counter.wasm` in the repo. `toolchain.rs` is the one worth
naming: it bypasses the interpreter and calls the component's exports directly through `bindgen!`. Its
three assertions land exactly on the generated table — `consuming("Counter", "Increment")` is true,
`consuming("Counter", "Nope")` is false through the fall-through, and `signatories` returns `["alice"]`.

I ran all eight against a generated `counter.wasm` built from the Task 1 macro before writing this
plan. All 24 pass.

`conformance` is the one that matters. It rebuilds each transaction and compares bytes, including contract ids, so it proves the generated table produces identical output rather than merely similar behaviour.

- [ ] **Step 6: Commit**

```bash
git add example-contracts/counter/src/lib.rs crates/altcanton-execution/tests/fixtures/counter.wasm
git commit -F - <<'MSG'
refactor(counter): generate the dispatch table

The 15 hand-written rows come from two lists now. The file drops from
109 lines to 56, and no template or choice name appears as a string.

`conformance` compares each rebuilt transaction byte-for-byte, so it
confirms the generated table answers exactly as the hand-written one
did, contract ids included.

Co-Authored-By: Claude Opus 5 (1M context) <noreply@anthropic.com>
MSG
```

---

## Task 3: Convert `iou` and `disclosure`

**Files:**
- Modify: `example-contracts/iou/src/lib.rs:4-5` and `:28-48`
- Modify: `example-contracts/disclosure/src/lib.rs:13-14` and `:77-142`
- Rebuild: `crates/altcanton-execution/tests/fixtures/iou.wasm`, `crates/altcanton-execution/tests/fixtures/disclosure.wasm`

**Interfaces:**
- Consumes: `altcanton_contract::guest!` from Task 1, and Task 2's recipe.
- Produces: nothing later depends on. This completes the conversion.

`disclosure` is the one to watch. It has three templates and two choices, so it is the only guest that exercises §4.2's union.
`Revealed` has no choice at all, and it reaches the per-template exports only through the `templates`
list.

**Delete bottom-up in both files**, for the reason Task 2 gives: removing the imports first shifts every
later line number by two.

- [ ] **Step 1: Convert `iou`**

`example-contracts/iou/src/lib.rs` is 48 lines. Delete lines 28-48 — `struct HostLedger` and its impl,
`struct Component`, the `impl Guest` block, and the `export!` line. In their place:

```rust
altcanton_contract::guest! {
    templates: [Iou],
    choices:   [FetchAndFlag],
}
```

Then delete lines 4-5:

```rust
use bindings::Guest;
use bindings::alt::contract::ledger as imports;
```

- [ ] **Step 2: Convert `disclosure`**

`example-contracts/disclosure/src/lib.rs` is 142 lines. Delete lines 77-142 — the
`// ---- fixed guest plumbing ----` comment through the `export!` line — then delete lines 13-14:

```rust
use bindings::Guest;
use bindings::alt::contract::ledger as imports;
```

The macro invocation replaces the deleted plumbing:

```rust
altcanton_contract::guest! {
    templates: [Shared, Private, Revealed],
    choices:   [Archive, Reveal],
}
```

All three templates must be listed. `Shared` and `Private` would also arrive through `Archive` and `Reveal`'s `Choice::Tpl`, but `Revealed` has no choice, so only the `templates` list reaches it. Omitting it would leave `Revealed` with no `signatories` row, and every projection would then lose the contract that `Reveal` creates.

- [ ] **Step 3: Rebuild both fixtures**

Run: `cd /Users/gyorgybalazsi/alt-canton && just build-contracts`

Expected: four components build. No `src/bindings.rs` changes.

- [ ] **Step 4: Run the full workspace suite**

Run: `cargo test --workspace -- --test-threads=1`

Expected: **191 passed, 0 failed, 1 ignored, across 53 binaries.** Nothing else should move. Docker
must be running.

That number is measured, not derived. The pre-branch baseline is 182, Task 1 added 8 tests, and Task
1's fix round added a ninth at commit `69e140e`.

Two Docker-backed suites take about 110 seconds each — `altcanton-view/tests/pipeline.rs` and
`altcanton-store/tests/integration.rs`.

Then compile the examples, which no test runs:

Run: `cargo build --examples --workspace`

Expected: success. `crates/altcanton-execution/examples/demo.rs` loads `iou.wasm` and
`crates/altcanton-participant/examples/demo_layer3.rs` loads `disclosure.wasm`, so both are
consumers that `cargo test` compiles but never executes.

**The two demos are deliberately not executed here.** `just neo4j` binds 7474 and 7687, and the
long-running `altcanton-neo4j-alice` container already holds both. So the recipe fails on a port
conflict. Their unique coverage is the seam between a real guest and the commit pipeline.
`tests/disclosure.rs` and `altcanton-view/tests/pipeline.rs` cover the two halves of that seam
between them. The pilot accepted this gap at the plan gate on 2026-08-20. If you want the stronger
check anyway, stop the Layer 3 containers with `just neo4j-layer3-stop` first, then run
`just demo-layer2-up`.

- [ ] **Step 5: Diff the fixtures against expectations**

Run: `git status --short`

Expected: five modified files — `iou.wasm`, `disclosure.wasm`, `probes.wasm`, and the two guest
`lib.rs` files. `counter.wasm` does **not** appear, because Task 2 committed it.

**`probes.wasm` will be modified, and that is correct.** Task 1 changed `altcanton-contract`, which is
a path dependency of every guest, so every guest's component changed even where its own source did
not. I proved this on `probes`: its source is untouched on this branch, and its rebuild still differs
from the committed fixture.

Revert it and leave it for Task 4, which owns that guest:

```bash
git checkout -- crates/altcanton-execution/tests/fixtures/probes.wasm
```

Then `git status --short` shows the four files this task commits.

- [ ] **Step 6: Commit**

```bash
git add example-contracts/iou/src/lib.rs example-contracts/disclosure/src/lib.rs \
        crates/altcanton-execution/tests/fixtures/iou.wasm \
        crates/altcanton-execution/tests/fixtures/disclosure.wasm
git commit -F - <<'MSG'
refactor(guests): generate iou and disclosure dispatch

`disclosure` is the case that exercises the template union. `Revealed`
carries no choice, so the templates list is the only thing that reaches
it. Without its row, `signatories` would answer empty and every
projection would lose the contract `Reveal` creates.

No guest outside the adversarial rig hand-writes a dispatch table now.

Co-Authored-By: Claude Opus 5 (1M context) <noreply@anthropic.com>
MSG
```

---

## Task 4: Move the adversarial rig out of `example-contracts/`

**Files:**
- Move: `example-contracts/probes/` → `adversarial-guests/probes/` (4 tracked files)
- Modify: `adversarial-guests/probes/src/lib.rs:76`
- Modify: `Cargo.toml:4`
- Modify: `justfile:109-110`
- Create: `adversarial-guests/README.md`

**Interfaces:**
- Consumes: nothing.
- Produces: nothing. This task is self-contained.

`example-contracts/` holds two different kinds of thing under one name — three teaching examples and one attack rig. After Tasks 2 and 3 the difference is visible in the code, but the location still implies they are peers.

`probes` keeps its hand-written table on purpose. `Mute` is a choice present in three exports and absent from `controllers`, which a derived table cannot reproduce. `Naughty` is a row for a name with no `Template` impl, and it calls a ledger import from a pure
export. The traits make that unreachable, because only `Choice::exercise` receives a `&dyn Ledger`.

- [ ] **Step 1: Move the crate**

```bash
cd /Users/gyorgybalazsi/alt-canton
mkdir -p adversarial-guests
git mv example-contracts/probes adversarial-guests/probes
```

**The `mkdir` is required.** `git mv` does not create its destination parent. Without it the command
fails with `fatal: renaming 'example-contracts/probes' failed: No such file or directory`, and it
changes nothing.

No manifest edit is needed: the new location is at the same depth, so
`../../crates/altcanton-contract` and `../../crates/altcanton-execution/wit` still resolve.

Two things to expect. `git status` records four renames rather than four deletions and four additions.
And the crate's untracked `target/` directory rides along with the rename. That is harmless:
`.gitignore` covers it with `**/target/`, and `cargo component build` rebuilds into it.

- [ ] **Step 2: Add the new directory to the workspace exclude**

Modify `Cargo.toml` line 4:

```toml
exclude = ["example-contracts", "adversarial-guests"]
```

- [ ] **Step 3: Update the build recipe**

Modify `justfile` lines 109-110:

```make
    cd adversarial-guests/probes && cargo component build --release
    cp adversarial-guests/probes/target/wasm32-wasip1/release/probes_guest.wasm crates/altcanton-execution/tests/fixtures/probes.wasm
```

The destination is unchanged, so `purity.rs`, `error_kinds.rs`, and `determinism.rs` need no edit.

- [ ] **Step 4: Make the `observers` omission deliberate**

`probes`'s `observers` export returns `vec![]` for every template. It is correct only because `Ticker` and `Silent` declare no observer — the same accident that commit `79ec608` fixed in `iou`. Leaving it silent in a file whose whole point is deliberate faults is confusing, so label it. Replace line 76:

```rust
    // Deliberate, in the same way as the missing `Mute` row noted just below: this export ignores
    // its template argument entirely. It is currently
    // harmless only because `Ticker` and `Silent` declare no observer. Adding an observer to
    // either without wiring this export would hide it from every projection.
    fn observers(_t: String, _ca: Vec<u8>) -> Vec<String> { vec![] }
```

- [ ] **Step 5: Write the README**

Create `adversarial-guests/README.md`:

```markdown
# Adversarial guests

These guest components exist to make a host guarantee fail. They are test fixtures for
`crates/altcanton-execution`, not examples to copy. The teaching examples live in
`example-contracts/`.

## Why the dispatch table is hand-written here

`example-contracts/` guests generate their table with `altcanton_contract::guest!`, which derives
every row from the `Template` and `Choice` types. That macro cannot express a wrong table, and a
wrong table is exactly what two of these probes are.

- **`Mute`** is a choice wired into `exercise_choice` and `consuming` but not into `controllers`,
  so that export falls through to an empty list. `crates/altcanton-execution/tests/error_kinds.rs`
  asserts the host rejects the exercise. A derived table cannot omit one row.
- **`Naughty`** is a row in `signatories` for a name that has no `Template` impl, and it calls a
  ledger import from a pure export. `crates/altcanton-execution/tests/purity.rs` asserts the host
  traps. The traits make this unreachable: only `Choice::exercise` receives a `&dyn Ledger`.

The other two probes would survive codegen. `Ticker` and its `Tick` choice are ordinary types, and
`Silent` is an ordinary template whose `signatories` body returns nothing. They stay here because
they share a crate with the two that cannot.

`observers` is also deliberately unwired; see the comment on it in `src/lib.rs`.

## Rebuilding

`just build-contracts` builds every guest and copies each artifact into
`crates/altcanton-execution/tests/fixtures/`.
```

- [ ] **Step 6: Rebuild and prove the moved paths work**

Run: `cd /Users/gyorgybalazsi/alt-canton && just build-contracts`

Expected: four components build, `probes` from its new location. The recipe's new source paths are
only exercised by running it, so this step is the proof.

**`probes.wasm` will show as modified, and this task commits it.** Task 1 edited
`altcanton-contract`, a path dependency of every guest, which invalidated all four committed
fixtures. Task 3 refreshed the other three and deliberately left this one to you. The comment you add
in Step 4 does not affect codegen.

The move itself changes nothing, because nothing the build reads moved relative to the crate root.
The recipe does `cd adversarial-guests/probes` first, so rustc still sees `src/lib.rs`. The
`altcanton-contract` path dependency resolves to the same absolute directory as before.

Add `crates/altcanton-execution/tests/fixtures/probes.wasm` to Step 8's `git add`. Task 5 checks for a
clean tree, so a fixture left unstaged here fails there.

- [ ] **Step 7: Run the suites that consume `probes`**

Run: `cargo test -p altcanton-execution --test purity --test error_kinds --test determinism -- --test-threads=1`

Expected: 7 passed — purity 1, error_kinds 4, determinism 2. The `probes` source did not change except for a comment, so all seven must still pass. If `a_guest_omitting_its_controllers_arm_is_rejected` fails, the crate was accidentally converted to the macro.

- [ ] **Step 8: Commit**

```bash
git add Cargo.toml justfile adversarial-guests
git commit -F - <<'MSG'
refactor: move the adversarial rig out of the examples

`example-contracts/` held three teaching examples and one attack rig
under one name. The three examples now generate their dispatch tables,
so `probes` is the only guest that still hand-writes one.

It hand-writes it on purpose. `Mute` omits a single row and `Naughty`
adds a row for a type that does not exist, and a derived table can
express neither. The README says so, and the `observers` export now
carries the same kind of note.

The fixture destination is unchanged, so no test moved.

Co-Authored-By: Claude Opus 5 (1M context) <noreply@anthropic.com>
MSG
```

---

## Task 5: Documentation

**Files:**
- Modify: `docs/contract-language.md:161-178`, `:336-348`, `:349-370`
- Modify: `CHANGELOG.md`

**Interfaces:**
- Consumes: everything above.
- Produces: nothing.

`docs/contract-language.md` is the contract-author reference, and it currently tells authors to hand-write the table.

- [ ] **Step 1: Rewrite the guest-crate section**

Replace the section headed `## The guest crate (fixed plumbing you do *not* hand-tune)`. The new text must state:

- A guest is a `cdylib` compiled with `cargo component`, holding the generated `bindings` module and one `guest!` invocation.
- The invocation form, verbatim:

```rust
altcanton_contract::guest! {
    templates: [Counter],
    choices:   [Increment, IncrementOther, Recur],
}
```

- `templates` lists every template the package defines, including ones with no choices. `choices` needs no template annotation, because `Choice::Tpl` carries the pairing.
- The macro reserves two item names in the author's crate: `HostLedger` and `Component`. An author who already uses either gets a duplicate-definition error.
- Listing a template from another package is a compile error.
- Two templates in the same module whose names collide shadow each other silently, and nothing catches that yet.
- `Cargo.toml` is standalone as before, with `crate-type = ["cdylib"]`, the `altcanton-contract` path dependency, `wit-bindgen-rt`, `serde`/`serde_json`, and the `[package.metadata.component]` block.
- Adversarial fixtures live in `adversarial-guests/` and hand-write their table on purpose.

- [ ] **Step 2: Remove the lifted limitation**

In `## Current limitations (host/tooling gaps, not language gaps)`, delete this bullet:

```markdown
- **Guest dispatch is hand-written.** Deriving it from the type definitions is future codegen.
```

Replace it with the hazard that remains:

```markdown
- **Two same-module templates with the same name shadow each other.** The generated dispatch keys on
  the template name, and the first matching row wins. One template per `code_ref` keeps this out of
  reach in practice. A future change makes the module part of the key, which removes it.
```

- [ ] **Step 3: Update the currency list**

In `## Keeping this current`, add to the `crates/altcanton-contract/src/lib.rs` bullet: the `guest!` macro's invocation form, its reserved item names, and `same_module`. Change the guest-crate-structure bullet from "bindings + `HostLedger` + dispatch `match`" to "bindings + one `guest!` invocation".

- [ ] **Step 4: Amend the spec's test-case list**

Task 1's review found that the spec's §9.1 case list has the same hole the brief's fixture had. It
names "every per-template export answers for a listed template" but never a template reachable
**only** through a choice's `Choice::Tpl` — the union case §4.2 calls load-bearing. Task 1 now has a
test for it, so the spec should say so.

In `docs/superpowers/specs/2026-08-20-altcanton-guest-dispatch-codegen-design.md`, §9.1, add one
bullet to the case list, after the "every per-template export answers for a listed template" bullet:

```markdown
- a template reachable only through a listed choice's `Choice::Tpl`, absent from `templates:`,
  answers on all three per-template exports — the union case §4.2 calls load-bearing;
```

- [ ] **Step 5: Add the CHANGELOG entry**

Follow the file's existing format. Cover the macro, the three conversions, and the move of `probes` to `adversarial-guests/`.

- [ ] **Step 6: Sweep `HANDOVER.md`, and verify every reference you wrote**

Task 4's review found that `HANDOVER.md` still names the old `probes` path. The spec's §8.1 asserts
that no live doc does, and that assertion checked `docs/`, `README.md`, `CLAUDE.md`, and
`CHANGELOG.md` — it never checked `HANDOVER.md`. Three of its references are now false, and it is the
file the next session is told to read first, so a wrong path there costs real time.

Fix exactly these three:

- **Line 23** points at `example-contracts/counter/src/lib.rs` lines 65-107 for "the shape" of the
  hand-written dispatch. That span no longer exists; the file is 56 lines. Point instead at
  `adversarial-guests/probes/src/lib.rs`, which is now the only hand-written table left.
- **Line 37** names `example-contracts/probes/src/lib.rs` as the home of the `Mute` choice. It is now
  `adversarial-guests/probes/src/lib.rs`.
- **Line 125** gives the fixture rebuild as `cd example-contracts/<name>`. That is now incomplete,
  because `probes` lives under `adversarial-guests/`. Say both locations.

Leave line 29 alone. It states that `example-contracts/iou/src/lib.rs` once hardcoded its `observers`
export, which is a historical fact about commit `79ec608` and still true of that commit.

Then correct the spec's own claim. In §8.1, the sentence beginning "And no live doc names the path"
must now name `HANDOVER.md` as the one that did, and say Task 5 swept it.

Finally, for each file path and line number in the prose you wrote, open the target and confirm it
says what you claim. The last session's plan carried five reference defects that only surfaced under
implementation.

Run: `rg -n "example-contracts/probes" --glob '!docs/superpowers/plans/**' .`

Expected: one hit only, in
`docs/superpowers/specs/2026-08-19-altcanton-nonempty-party-sets-design.md`. That is PR #19's design
document — a record, like the historical plans, and it must not be edited.

- [ ] **Step 7: Final full verification**

Run:

```bash
cargo test --workspace -- --test-threads=1
cargo clippy --all-targets
cargo build --examples --workspace
git status --short
```

Expected: **191 passed, 0 failed, 1 ignored, across 53 binaries** — 182 before the branch, plus 8
from Task 1, plus 1 from Task 1's fix round. No new clippy warnings beyond the pre-existing ones in
`altcanton-view`, `altcanton-ledger`, and the `altcanton-execution` tests. The examples compile.

`git status --short` at this point shows exactly four modified files: `docs/contract-language.md`,
`CHANGELOG.md`, `HANDOVER.md`, and the spec. Step 8 commits all four. Anything else means an earlier task left something
unstaged — find it before committing rather than folding it into the docs commit.

- [ ] **Step 8: Commit**

```bash
git add docs/contract-language.md CHANGELOG.md HANDOVER.md \
        docs/superpowers/specs/2026-08-20-altcanton-guest-dispatch-codegen-design.md
git commit -F - <<'MSG'
docs: describe the generated guest dispatch

The contract-author reference told authors to hand-write one match arm
per dispatch method. It now describes the `guest!` invocation, the two
item names the macro reserves, and the compile error that rejects a
template from another package.

"Guest dispatch is hand-written" leaves the limitations list. The
name-collision hazard takes its place, because the generated table keys
on the bare template name.

Co-Authored-By: Claude Opus 5 (1M context) <noreply@anthropic.com>
MSG
```

---

## Finishing the branch

The plan ends with five commits on `feature/guest-dispatch-codegen`, on top of the spec commit
`4d95154` and the plan commit `3c2508c`. Two steps remain, and neither belongs to a task.

- [ ] **Review the whole branch**

Read the full diff against `main` in one pass, the way Layers 1 through 3 were reviewed. Three parts deserve a second look. Read the macro's
expansion sites, then the three converted guests against their originals. Then ask whether
`docs/contract-language.md` describes what the code now does.

- [ ] **Open a pull request**

Push the branch and open a PR. Write the body in the pilot's house style. It opens with a
plain-language four-part lead: the old behaviour, the new behaviour, the change that enables it, and
the caveats. A Details section follows. The `pr-summary` skill holds the format.

State plainly in the body that this repo has no CI, so every check listed is a local run. Include the
baseline number from Task 1 Step 1 and the final number from Task 5 Step 6.

**The pilot merges.** Do not merge, and do not delete the branch.

## Deferred to sub-project 2

Do not implement any of these here. The spec records them in §14, and ordering them after the macro is what makes them cheap.

1. An error channel on the four list exports and `consuming`, which fixes the exercise path's misleading rejection message.
2. A typed two-field `CodeRef` reaching the model, the store, and the proto.
3. Switching the generated table from `if` chains to a `match`, which the typed `CodeRef` makes possible and which closes the name-collision hazard.
4. A cross-package test, proving that the host already routes per package.
5. Typed client commands, sharing `Template`/`Choice` impls through a library crate.
6. Re-evaluating `macro_rules!` against a proc-macro.
