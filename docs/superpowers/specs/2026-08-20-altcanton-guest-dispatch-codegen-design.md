# alt-canton — Guest dispatch codegen (derive the table from the types)

**Status:** In review (drafted 2026-08-20)
**Scope:** Sub-project 1 of two. It adds a `macro_rules!` macro to `altcanton-contract` that generates a
guest's `impl Guest` dispatch and its `HostLedger`. It converts three of the four guest crates to use it,
and it moves the fourth out of `example-contracts/`. It lifts the "Guest dispatch is hand-written"
limitation in `docs/contract-language.md`. It makes one author-facing addition, the `guest!` macro, and no
change to the `Template`, `Choice`, or `Ledger` traits. It does not touch the WIT world, the model, the
store, or the Layer 3 wire format. Sub-project 2 carries those; §14 records its decisions.

## 1. Purpose

A guest exports seven functions, and each one receives a name as a string. The guest must recover a Rust
type from that name. The code that does so is a dispatch table, and today the author writes it by hand.

`docs/contract-language.md` lists the cost under "Current limitations": "Guest dispatch is hand-written.
Deriving it from the type definitions is future codegen." This spec derives it.

## 2. The defect

### 2.1 Why a table exists at all

The host and the guest are separate programs. The WIT world declares one `signatories` function, not one
per template. The boundary carries bytes and strings, never a Rust type. So the host names the template it
means, and the guest turns that name back into a type:

```rust
fn signatories(t: String, ca: Vec<u8>) -> Vec<String> {
    match t.as_str() {
        "Counter" => ac::tpl_signatories::<Counter>(&ca),   // string -> type
        _ => vec![],
    }
}
```

Nothing links the literal `"Counter"` to the type `Counter`.

### 2.2 The table has seven parts, and they must agree

Three exports key on the template alone: `signatories`, `observers`, `precond`. Four key on the
`(template, choice)` pair: `exercise_choice`, `controllers`, `choice_observers`, `consuming`. So a guest
holds this many rows:

| Guest | Templates | Choices | Rows |
|---|---|---|---|
| `counter` | 1 | 3 | 3 + 12 = 15 |
| `iou` | 1 | 1 | 3 + 4 = 7 |
| `disclosure` | 3 | 2 | 9 + 8 = 17 |
| `probes` | 2 (+1 fake) | 2 | hand-written on purpose |

Each row is a typed string literal. A new choice needs four rows, and a new template needs three.

### 2.3 An omitted row is silent in four of the seven exports

The dangerous case is a row present in some tables and missing from others. Then the template or choice is
real, the other exports answer correctly, and only the missing one lies. Sorting the seven exports by what
an omission costs:

| Export | Fall-through | An omission is |
|---|---|---|
| `exercise_choice` | `Err("no choice ..")` | **loud** |
| `signatories` | `vec![]` | caught by `required_parties` |
| `controllers` | `vec![]` | caught by `required_parties` |
| `observers` | `vec![]` | **silent**: declared observers never become informees |
| `choice_observers` | `vec![]` | **silent**: a choice observer never witnesses |
| `consuming` | `false` | **silent**: a consuming exercise records as non-consuming |
| `precond` | `Ok(())` | **silent**: the precondition is never checked |

Each silent fall-through is also a legitimate answer, so the host cannot tell an omission from a
declaration. `consuming` is the worst of them: the contract is never archived, which is a double spend.

Only `signatories` and `controllers` have a net, and only because an empty answer there is never legitimate
after PR #19. So one omission of the seven reports itself, two more are caught downstream, and four commit
a wrong transaction.

The fault is real, not hypothetical. `example-contracts/iou/src/lib.rs` hardcoded its `observers` export to
`vec![]` instead of delegating. It was correct only by luck, because `Iou` declares no observer. Commit
`79ec608` fixed it.

An **unknown** name is a separate and milder case. A create reaches `signatories`, and an exercise reaches
`controllers`, so a net always rejects it. The message names the net rather than the cause. §5.2 and §5.3
deal with that. A fetch asks the guest nothing at all, so it cannot reach any of this.

### 2.4 What PR #19 already did, and what it left

PR #19 removed the consequence and left the cause. An empty required-authorizer set is now unrepresentable,
so a forgotten `controllers` row rejects the transaction instead of committing an exercise with no actor.
`crates/altcanton-execution/src/interp.rs:59` holds that net, in `required_parties`.

The net covers `signatories` and `controllers`, because an empty answer there is never legitimate. It
cannot cover `observers`, `choice_observers`, `consuming`, or `precond`, because their empty, `false`, and
`Ok(())` answers are all ordinary. This spec removes the cause, and #19's net does not depend on it.

### 2.5 Conformance cannot detect this class

Conformance re-runs the same Wasm through the same dispatch table, deterministically. It reproduces the
identical wrong answer, so the recorded transaction matches. Conformance detects a lying submitter, not a
mis-wired guest.

## 3. Approach: derive the table from the types

`Choice` already binds each choice to its template:

```rust
pub trait Choice: Serialize + DeserializeOwned {
    type Tpl: Template;              // the pairing
    const NAME: &'static str;        // the choice's name
    const CONSUMING: bool;
}
```

So a list of choice types determines every per-choice row. The template name comes from
`Template::name()`, which derives from `CODE_REF`. That method has **zero callers today**; the guests write
string literals instead, which is the mechanism behind §2.1. The macro becomes its first caller.

The four per-choice exports iterate one list, so no choice can appear in one of them and be absent from
another. The three per-template exports iterate one set, built per §4.2, so no template can either. Those
two properties remove the cause between them.

## 4. The author-facing surface

```rust
altcanton_contract::guest! {
    templates: [Counter],
    choices:   [Increment, IncrementOther, Recur],
}
```

The author writes `Cargo.toml`, `mod bindings;`, two `use` lines, the `Template` and `Choice` impls, and
that four-line invocation. In `counter` it replaces lines 55-109: the plumbing comment, `HostLedger`,
`struct Component`, all seven `impl Guest` methods, and `export!`. It also removes the two `use` lines at
4-5, which exist only for the plumbing. The file drops from 109 lines to 56, as §13's spike confirms.

### 4.1 The macro finds `bindings` itself

A `macro_rules!` expansion resolves `crate::bindings` against the crate the expansion lands in, which is
the guest crate. All four guests declare the module at the crate root under that name, because that is
where `cargo component` puts it. So the invocation names nothing.

An optional `bindings:` override is deliberately **not** provided. No guest needs one, and a second macro
arm is a non-breaking addition whenever one does.

### 4.2 `templates:` lists what the package defines

It includes templates with no choices, such as `disclosure`'s `Private` and `Revealed`. The macro then
builds the per-template set as the **union** of that list and the `Tpl` of every listed choice.

The union is load-bearing. Without it, an author who lists `Increment` but forgets `Counter` gets a guest
that knows `Counter` for exercising and not for signatories. That is §2.3's fault relocated. A template
named twice emits a dead second branch, which costs nothing.

`templates:` must hold at least one entry, because the macro uses the first as §6.1's reference. An empty
list fails to match the macro's pattern, so it reports a macro-match error rather than a message about
templates. §16, item 5 records that diagnostic gap.

### 4.3 The macro defines two items in the author's namespace

The expansion declares `struct HostLedger` and `struct Component`. `macro_rules!` does not make item names
hygienic, so an author who already has either name gets a duplicate-definition error. That error is loud
and points at the right place, so this needs documenting rather than solving. `docs/contract-language.md`
records the two reserved names.

### 4.4 What the author never writes

No template name, no choice name, and no `(template, choice)` pair appears as a string. `Template::name()`
supplies the first, `Choice::NAME` the second, and `Choice::Tpl` the third.

## 5. What the macro generates

Three parts, expanded at the guest crate root. Abbreviated to one entry per list:

```rust
struct HostLedger;
impl $crate::Ledger for HostLedger {
    fn create(&self, code_ref: &str, args: &[u8]) -> String {
        crate::bindings::alt::contract::ledger::create(code_ref, args)
    }
    // fetch, exercise, log forward the same way
}

struct Component;
impl crate::bindings::Guest for Component {
    // four per-choice exports, one block per entry in `choices:`
    fn exercise_choice(t: String, ca: Vec<u8>, c: String, a: Vec<u8>) -> Result<Vec<u8>, String> {
        if t == <<Increment as Choice>::Tpl as Template>::name()
            && c == <Increment as Choice>::NAME {
            return $crate::run_choice::<Increment>(&HostLedger, &ca, &a);
        }
        Err(format!("no choice {c} on {t}"))
    }
    fn controllers(..)      -> Vec<String>  { /* same blocks */ Vec::new() }
    fn choice_observers(..) -> Vec<String>  { /* same blocks */ Vec::new() }
    fn consuming(..)        -> bool         { /* same blocks */ false }

    // three per-template exports, one block per entry in the union
    fn signatories(t: String, ca: Vec<u8>) -> Vec<String> {
        if t == <Counter as Template>::name() { return $crate::tpl_signatories::<Counter>(&ca); }
        Vec::new()
    }
    fn observers(..) -> Vec<String> { /* same blocks */ Vec::new() }
    fn precond(t: String, ca: Vec<u8>) -> Result<(), String> {
        if t == <Counter as Template>::name() { return $crate::tpl_precond::<Counter>(&ca); }
        Err(format!("unknown template {t}"))
    }
}
crate::bindings::export!(Component with_types_in crate::bindings);
```

### 5.1 It emits `if` chains, not a `match`

Rust forbids a function call as a match pattern, and `Template::name()` is a call. Verified:
`error[E0532]` on `match t { <Counter as Template>::name() => .. }`.

A `match` would be preferable, because two patterns with the same value raise
`warning: unreachable pattern`. That lint would catch §6.2's residual hazard. Reaching it needs a named
`const` per template, and stable `macro_rules!` cannot build identifiers — there is no `concat_idents!`.
An inline `const { .. }` block is rejected in pattern position. Sub-project 2 reaches the `match` form for
free; see §14, item 3.

The author never sees the `if` chain.

### 5.2 The create path gains a loud rejection

`do_create` calls `precond` first (`interp.rs:110`), and `precond` already carries `result<_, string>`. So
the generated fall-through rejects an unknown template by name, at the first export the host calls, at no
cost. Today that fall-through returns `Ok(())` instead, per §2.3.

This changes an observable rejection message. A create naming an unknown template reports
`"unknown template T"` where it used to report `"Signatories on T returned no parties"`. No existing test
asserts the old text. `error_kinds.rs:17` uses `probes#Silent`, which the table **does** know. Its body
returns empty, so it keeps the signatories message. The plan verifies that as it converts each guest.

### 5.3 The exercise path is still diagnosed one call late

`run_exercise` calls `consuming` first (`interp.rs:135`), and `consuming` returns a bare `bool` with no
error channel. An unknown name yields `false`. `controllers` then returns empty and `required_parties`
rejects with `"Controllers on T returned no parties"` — a correct rejection naming the wrong cause.

This is ordinary, not exotic. `run_exercise_command` takes the choice as a `&str`, so a submitter typo
reaches it directly. So the misleading message is user-facing on a common path.

Two things bound the harm, and neither is a regression. The hand-written tables behave identically today,
so sub-project 1 inherits the flaw rather than adding it. And a wrong `consuming` can never reach the
recorded transaction. `controllers` rejects immediately after it, and `record_exercise` runs only once
`let result_bytes = body?` has succeeded (`interp.rs:144-145`). Sub-project 2 fixes the message; see §14,
item 1.

## 6. Compile-time guards

### 6.1 Every listed type belongs to one module

```rust
pub const fn same_module(a: &str, b: &str) -> bool   // compares up to the first '#', over bytes
```

The macro asserts each listed template and each listed choice's `Tpl` against the first template, inside a
`const` block. Listing an imported type therefore fails to compile.

The guard is needed because `Template::name()` strips the module. The dispatch table keys on the bare
name, while the host routes on the module. That asymmetry is safe only because the host asks each
component about its own templates alone; §7.1 records the evidence.

A `CODE_REF` with no `#` stays consistent across the three places that parse it. `Template::name()` returns
the whole string, `split_code_ref` returns it as both module and template (`wire.rs:10`), and
`same_module` compares two such refs by equality. So a separator-free ref works, and it names a module
equal to its template.

The error points at the `guest!` invocation, not at the offending type, because `macro_rules!` cannot
attribute a `const` assertion to one item's span. The message names the fault.

### 6.2 What no guard catches

Two templates in the **same** module whose `Template::name()` matches shadow each other. The first block
wins, silently. `docs/contract-language.md` makes one template per `code_ref` a convention, so the case
needs an author to write two colliding `CODE_REF` values. §5.1 explains why the lint that would catch it is
out of reach here, and §14, item 3 closes it.

### 6.3 A wrong pairing is unrepresentable

`Choice::Tpl` **is** the pairing. A choice cannot be attached to the wrong template, so there is nothing to
check.

## 7. Cross-package references

### 7.1 The host already routes per package

`ComponentRegistry` maps a module name to a component (`host.rs:103-129`). Every export call re-resolves
the module from the `code_ref` it receives: `party_list_export`, `consuming_of`, `precond`, and
`run_choice_body` each call `split_code_ref` then `component()`. The routing is per action, not per
transaction.

So both directions of a Daml-style import already work at runtime. A guest creating an imported
template's contract passes `T::CODE_REF`, which carries the module, and the host asks that package's
component for its precondition and signatories. A guest exercising a contract from another package passes
only a contract id and a choice name. The host resolves that id to a `code_ref` (`interp.rs:89`), then
routes by it.

### 7.2 The rule the macro follows

A guest lists what its package **defines**, never what it **imports**. An imported type needs no row,
because the host never asks this component about it. Nothing needs generating for the import direction:
`ac::create` and `ac::exercise` with the imported Rust types already cover it.

### 7.3 What is missing, and where it goes

> **Closed on 2026-08-21.** Sub-project 5 landed the authoring pattern and the test. See
> `docs/superpowers/specs/2026-08-21-altcanton-cross-package-design.md`, which supersedes this
> section. The paragraph below is the state this spec was written in, kept for the record.

No authoring pattern exists, because all four guests define their templates inside the guest crate. No
test exercises the path: every test registers exactly one component, and `examples/demo.rs:48` registers
two but never crosses between them.

This spec records §7.1 as read from the code. Sub-project 2 proves it with a test, alongside the library
crate that typed client commands need; see §14, items 4 and 5.

**What actually landed.** A package that other packages import keeps its templates in a plain library
crate, because a guest cannot be depended on as an rlib — its `export!` symbols collide with the
importer's. `guest!`'s marker gained a type parameter, `ListedIn<AltcantonGuest>`, so guard 4 keeps
checking type identity and reaches across crates. `example-contracts/token-lib`, `token` and `market`
are the pattern, and `crates/altcanton-execution/tests/cross_package.rs` asserts both directions of the
tree rather than that the call succeeded.

## 8. What stays hand-written, and why

`probes` keeps its dispatch table. Two of its four rows are inexpressible under codegen, and both are
inexpressible **by design**.

| Item | Fault lives in | Survives codegen |
|---|---|---|
| `Ticker` + `Tick` | ordinary types | yes |
| `Silent` | the author's `signatories` body returns empty | yes |
| `Mute` | the table: present in three exports, absent from `controllers` | **no** |
| `Naughty` | a row for a name with no `Template` impl, calling a ledger import | **no** |

`Mute`'s type declares its controllers correctly. Only the table is wrong, and a derived table cannot be
wrong that way. `error_kinds.rs:40` consumes it.

`Naughty` is deeper. `Template::signatories(&self)` and `Choice::controllers(&self, tpl)` take no
`&dyn Ledger`. Only `Choice::exercise` receives one. So an author working through the traits cannot cause
an effect from a pure export — there is nothing to call it with. `Naughty` exists only by bypassing the
traits. `purity.rs:23` consumes it.

Both tests assert a host guarantee against a guest that ignores our traits. Generating them would mean
generating the thing they are meant to be the absence of. So the macro gets no escape hatch: the only
party that needs a broken table is the party proving the host defends itself.

### 8.1 The attack rig moves out of `example-contracts/`

`example-contracts/` holds two different kinds of thing under one name — three teaching examples and one
attack rig. `probes` moves to `adversarial-guests/probes/`.

- Four tracked files move: `Cargo.lock`, `Cargo.toml`, `src/bindings.rs`, `src/lib.rs`.
- The workspace `exclude` gains `"adversarial-guests"`.
- `justfile` lines 109-110 change their source paths.
- A `README.md` states what the directory is and why its table is hand-written.

Three things need **no** edit. The fixture destination stays
`crates/altcanton-execution/tests/fixtures/probes.wasm`, so `purity.rs`, `error_kinds.rs`, and
`determinism.rs` are untouched. The new location is at the same depth, so
`../../crates/altcanton-contract` and `../../crates/altcanton-execution/wit` still resolve. And `HANDOVER.md` is the one live doc
that named the path; Task 5 swept it. `docs/contract-language.md` and `docs/demo-cypher.md` reference
`counter`, `iou`, and `disclosure` only. The `probes` paths otherwise appear solely in historical plans,
which stay as they are.

## 9. Testing

### 9.1 Unit tests inside `altcanton-contract`

A `#[cfg(test)] pub mod bindings` stands in for wit-bindgen's output: the seven-method `Guest` trait, the
four ledger imports, and a no-op `export!`. The macro's `crate::bindings` path resolves to it, so
`Component::precond("Nope", args)` is callable directly. These tests need no Docker and no
`cargo component`.

Cases:

- every per-choice export answers for a listed choice;
- every per-template export answers for a listed template;
- a template reachable only through a listed choice's `Choice::Tpl`, absent from `templates:`,
  answers on all three per-template exports — the union case §4.2 calls load-bearing;
- an unknown template rejects through `precond`, and the message names it;
- an unknown choice rejects through `exercise_choice`, and the message names it;
- `same_module` separates packages, including the prefix-collision pair `("counter#C", "count#C")`.

Two more cases pin the fall-throughs that stay silent in sub-project 1. An unknown template returns an
empty list from `signatories` and `observers`. An unknown choice returns an empty list from `controllers`
and `choice_observers`, and `false` from `consuming`. Sub-project 2 changes all five answers, so pinning
them now makes that change visible in a diff rather than silent.

The stand-in replaces `wit-bindgen`, a generator this project does not own, so it is an external boundary
rather than a mock of our own code. It can drift from the real signatures. The drift surface is seven
signatures fixed by the WIT, and §9.2 catches drift in the same change.

### 9.2 The existing suite over regenerated fixtures

This is the primary coverage. Converting `counter`, `iou`, and `disclosure` means rebuilding three
fixtures with `just build-contracts` and running `cargo test --workspace -- --test-threads=1`. Docker must
run for the Neo4j-backed suites.

`HANDOVER.md` records 182 tests at `111c9e4`, which is not the current `main` tip. The plan re-measures the
baseline on `main` before converting anything, because the baseline is the comparison.

Running `just build-contracts` also proves §8.1's moved paths. The `probes` source gains the `observers`
comment, and commit `467fea7` regenerates its fixture. That regeneration is benign. The symbol tables
differ only by an internal LLVM hash suffix, at identical length, with no behavioural difference.

`conformance` is the load-bearing suite here. It rebuilds the transaction and compares bytes, including
contract ids, which hash the `code_ref` and the canonical args. So it proves the generated table produces
identical output, not merely equivalent behaviour.

### 9.3 The module guard

`same_module` gets direct unit tests. The guard's wiring was proven by hand; §13 records the exact error.
Automating a compile failure would need `trybuild`, and this spec declines that dependency: expected-stderr
files pin exact diagnostic text and break across compiler versions.

One residual gap remains, and it is accepted rather than closed. A future edit could drop §6.1's assertion
from the macro, and no test would notice. The pilot accepted that at the design gate on 2026-08-20. The
grounds are that sub-project 2 deletes the assertion anyway, once the module becomes structural (§14,
item 3).

## 10. Dependencies

None. `altcanton-contract` already depends on `serde` and `serde_json`, and the macro adds no crate and no
dependency. This is why `macro_rules!` was chosen over a proc-macro; §12.1 records that comparison.

## 11. Docs

- `docs/contract-language.md`: rewrite "The guest crate (fixed plumbing you do *not* hand-tune)" around the
  macro. Remove "Guest dispatch is hand-written" from "Current limitations". Add the `guest!` macro to
  "Keeping this current". Record §4.3's two reserved item names, `HostLedger` and `Component`. Record
  §6.2's residual hazard.
- `CHANGELOG.md`: the macro, the three conversions, and the `probes` move.
- `CLAUDE.md`: no change. The charter describes layers, and this changes none.
- `adversarial-guests/README.md`: new, per §8.1.

## 12. Alternatives considered

### 12.1 A proc-macro instead of `macro_rules!`

A proc-macro would buy two things. It would point an error span at the offending type. And it would reach
the `match` form of §5.1, because `format_ident!` builds the named consts that stable `macro_rules!`
cannot.

It costs a new crate. It does **not** cost new dependencies: `counter`'s build already compiles
`proc-macro2`, `quote`, `syn`, and `serde_derive`, because `serde`'s derive is itself a proc-macro.

`macro_rules!` wins on two grounds. The `match` advantage expires in sub-project 2, which makes `NAME` an
authored const and so reaches a `match` with no identifier building. And the author-facing surface is
identical either way, so swapping the implementation later changes no guest, no test, and no document.
This is not a one-way door, and the cheaper option goes first.

### 12.2 Attribute plus inventory-style collection

Mark each impl and collect at link time, so nothing is listed and nothing can be forgotten. Rejected:
link-section registration is fragile in a `cdylib` Wasm component, and it makes the table a runtime
registry rather than a compile-time one.

### 12.3 A `build.rs` that parses `src/`

Rejected: it needs `syn` in every guest, and it breaks when a template moves to another module.

### 12.4 An `extra:` escape hatch on the macro

Rejected per §8. It would put a documented hole in the one surface whose purpose is to have none. An author
could then reintroduce §2.3's fault while appearing to use the safe path.

### 12.5 A Daml-like DSL

A function-like proc-macro could parse a custom grammar, giving `signatory issuer;`, `ensure amount > 0;`,
`choice Transfer(..) { controller owner; do { .. } }`, `this`, and generated argument structs. All
templates inside one invocation would also remove the lists of §4.

Recorded as a future direction, not scheduled, for two reasons. It adds syntax and not semantics: contract
keys, interfaces, and generic templates stay absent, and the Update monad is already imperative here
(`docs/contract-language.md`, "Semantics"). And it costs tooling on every edit, because rust-analyzer
cannot resolve bare field names inside a macro body and type errors point into expanded code.

Nothing here blocks it. The `Template` and `Choice` traits are its compilation target, so this macro is a
step along that path.

## 13. Verified by spike

A throwaway spike outside the repo compiled the macro and ran the repo's tests against its output. Every
load-bearing claim below is evidence, not argument.

| Claim | Evidence |
|---|---|
| The macro compiles and produces a component | `cargo component build --release` under cargo-component 0.21.1 |
| `export!` accepts a qualified path | `crate::bindings::export!(Component with_types_in crate::bindings)` builds |
| The generated table matches the hand-written one | all 24 tests in `counter`'s eight consumers pass, `conformance` (12) and `toolchain` among them |
| Contract ids stay consistent under replay | `conformance` compares rebuilt transactions byte-for-byte |
| The module guard fires | `error[E0080]: evaluation panicked: template from another module` |
| The table is testable without Docker or Wasm | the spike's 5 unit tests pass against a §9.1 stand-in |
| Regenerating `bindings.rs` causes no churn | byte-identical to the committed file, both wit-bindgen 0.41.0 |
| An associated const works as a match pattern | compiles on rustc 1.97.1; underpins §14, item 3 |
| A function call does not | `error[E0532]`; this is why §5.1 emits `if` chains |
| Two equal const patterns warn | `warning: unreachable pattern`; the lint §14, item 3 gains |

The spike also confirmed that a fixture built from a generated guest passes `purity`, `determinism`, and
`error_kinds`, which consume the untouched `probes` fixture. The repo was left clean.

`toolchain.rs` deserves naming among those consumers. It bypasses the interpreter and calls the exports
directly through `bindgen!`, and it asserts `consuming` is `false` for the unknown choice `"Nope"`. So it
pins a fall-through this sub-project keeps and sub-project 2 changes.

One claim rests on argument rather than on that table. Contract ids are identical to the hand-written
build. `derive_contract_id` takes the seed, the create index, the `code_ref`, the canonical args, and the
sorted party sets. The dispatch table changes none of them. `conformance` corroborates that without
proving it, because it compares a transaction against its own replay rather than against the old build's
output.

## 14. Sub-project 2 — the sequel

These decisions are settled and deliberately deferred. Ordering them after the macro is what makes them
cheap. Once three guests carry no hand-written dispatch, an ABI change touches the macro and `probes`
rather than four guest crates.

1. **An error channel on five exports.** The four list exports gain `result<list<string>, string>` and
   `consuming` gains `result<bool, string>`. Host-side that is `party_list_export` and `consuming_of`. It
   fixes §5.3.
2. **A typed `CodeRef` into the model.** `altcanton_model::CodeRef` becomes two fields. `split_code_ref`
   dies, the `template_name` property misnomer is fixed, and the proto gains a field. `Template` declares
   `MODULE` and `NAME`. `derive_contract_id` hashes two length-prefixed fields, so contract ids change.
   That costs nothing, because every `docker run` in the `justfile` uses `--rm` with no volume. It closes
   an ambiguity: `put_lp` length-prefixes the joined string today, so `("a", "b#c")` and `("a#b", "c")`
   hash alike.
3. **The generated table switches to `match`.** This follows from item 2. An authored `NAME` const works
   directly as a match pattern, which gains `unreachable_patterns` and so closes §6.2. It also deletes
   `same_module` and §6.1's assertion, because the module becomes structural.
4. **A cross-package test**, proving §7.1 rather than reading it.
5. **Typed client commands.** `Command::Create` carries a `String` and a `serde_json::Value` today, so a
   submitter writes the same untyped pair the guests used to. Moving `Template`/`Choice` impls into a plain
   library crate lets a guest and a client share them, and a `create_args<T>` helper in
   `altcanton-contract` types the command. Items 4 and 5 need the same library crate, so one pattern
   serves both. Neither needs a host change. Neither trips the deferred payload-encoding decision either,
   because serializing is a write path. `docs/contract-language.md` names a new **read** path as the
   trigger.
6. **Re-evaluate §12.1** with full information. The surface is identical, so the choice is free to revisit.

## 15. Non-goals

- No change to the `Template`, `Choice`, or `Ledger` traits.
- No change to the WIT world, the model, the store, or the Layer 3 wire format.
- No change to the payload encoding. Nothing here adds a payload read path.
- No contract keys, no interfaces, no generic templates.
- No new validation check, no new `RejectionReason` variant, no new integrity condition.
- No reformatting. `cargo fmt --check` fails on 422 pre-existing diffs, which is compact style and not
  drift.

## 16. Open points for the plan

1. **Conversion order.** `counter` first, because §13's spike already converted it. Then `iou`, the
   smallest. Then `disclosure`, which has three templates and exercises the union of §4.2.
2. **Where the macro lives inside the crate.** `altcanton-contract/src/lib.rs` holds 93 lines today. The
   spike's macro is 85 lines and `same_module` is 12, so the crate roughly doubles. A `guest.rs` module
   keeps `lib.rs` readable, and `#[macro_export]` places the macro at the crate root regardless of which
   module defines it. The plan picks one.
3. **`probes` and the `observers` export.** Its current `observers` returns `vec![]` for every template,
   which is the §2.3 fault that commit `79ec608` fixed in `iou`. It is correct only because `Ticker` and
   `Silent` declare no observer. The plan decides whether to fix it while moving the crate, or to leave it
   as another deliberate omission and say so in the `README.md`.
4. **The `Recur` fixture.** `counter`'s `Recur` drives `nesting.rs:32`, which asserts a trap at
   `MAX_DEPTH`. It is adversarial but expressible, so it stays in `counter` rather than moving with the
   attack rig. The plan confirms that reading.
5. **The empty-`templates` diagnostic.** Per §4.2, an empty list reports a macro-match error naming no
   cause. A second macro arm matching `templates: []` could emit a `compile_error!` that says what is
   wrong. The plan decides whether that arm is worth three lines.
