# The cross-package authoring pattern — design

Sub-project 5 of the guest-dispatch work. It implements §14 item 4 of
`2026-08-20-altcanton-guest-dispatch-codegen-design.md`, and it lands the library
crate §14 item 5 also needs.

A throwaway spike measured every load-bearing claim below, from `main` at
`16a5174`. §11 lists the evidence. Read a claim there as a measurement.

## 1. What this changes

Today no package can name another package's Rust types, so no author can write a
contract that creates or exercises across a package boundary. This adds that, and
proves §7.1 with a test rather than a reading.

Three things change:

- A package that other packages import keeps its templates and choices in a plain
  library crate. Its component crate lists them.
- `guest!` marks a listed template with `ListedIn<AltcantonGuest>` instead of
  `Listed`, so guard 4 keeps checking type identity and starts working across
  crates.
- Two example packages and one test exercise both directions.

## 2. §7.1 is true, and now measured

The spike registered two components and crossed between them in both directions.

- **Create direction.** `market#Listing` exercising `Mint` produced a consequence
  `Create { module: "tokens", name: "Token" }`.
- **Exercise direction.** `market#Listing` exercising `Resell` produced
  `Exercise { choice: "Transfer" }`, whose own consequence created a
  `tokens#Token`.

§7.3 said "No test exercises the path". That is already stale: the error-channel
work added a test that registers two components and crosses between them, on a
failure path. This spec closes the success path.

## 3. The library crate is forced, not chosen

Two structures fail. Both were measured.

### 3.1 A guest cannot depend on another guest

A guest crate can declare `crate-type = ["cdylib", "rlib"]`, and cargo-component
produces both artifacts. A second guest depending on it fails at link:

```
rust-lld: error: duplicate symbol: signatories
rust-lld: error: duplicate symbol: consuming
rust-lld: error: duplicate symbol: exercise-choice
```

Fourteen in total. The rlib carries the first package's `export!` symbols, and the
second package exports the same WIT names. So the types cannot live in the
component crate.

### 3.2 So the types live in a plain library crate

A library crate declares the module and defines the templates:

```rust
altcanton_contract::module!("token");

#[derive(Serialize, Deserialize)]
pub struct Token { pub owner: String, pub amount: i64 }
#[altcanton_contract::template]
impl Template for Token { … }
```

`module!` places the constant at that crate's root, and `#[template]` reads it
there. So `Token::MODULE` is `"token"` no matter which crate imports the type,
which is exactly what an import needs.

The component crate is then thin:

```rust
use token_lib::{Token, Transfer};
altcanton_contract::guest! { templates: [Token], choices: [Transfer] }
```

## 4. Guard 4 gains a type parameter

`guest!` used to expand `impl Listed for T`. In a component crate that imports its
templates, neither the trait nor the type is local:

```
error[E0117]: only traits defined in the current crate can be implemented for
types defined outside of the crate
```

So the marker gains a parameter, and `guest!` declares a local type to fill it:

```rust
pub trait ListedIn<G> {}

// inside the expansion
struct AltcantonGuest;
impl $crate::ListedIn<AltcantonGuest> for $first {}
const fn listed<T: $crate::ListedIn<AltcantonGuest>>() {}
```

`impl ListedIn<AltcantonGuest> for Token` names a foreign type in the self
position and a local type in the parameter position, which the orphan rule
permits. Measured: the component crate now builds.

### 4.1 Why not compare the keys instead

A const check that `(Tpl::MODULE, Tpl::NAME)` appears in `TPL_KEYS` is simpler,
and it is wrong. Sub-project 2 recorded the reason and it still holds: two
distinct Rust types can carry equal constants, and a key comparison accepts the
wrong one.

The hazard is reachable, and derived names make it more so, not less.
`#[template]` derives `NAME` from the type identifier, so two modules of one crate
can each define a `Counter` and both answer to `demo#Counter`:

```rust
mod a { #[template] impl Template for Counter { … } }
mod b { #[template] impl Template for Counter { … } }
```

List `a::Counter`, give a choice `type Tpl = b::Counter`, and the key check finds
the key once and passes. The per-template exports would then answer as one type
while `exercise_choice` decoded the other.

Measured both ways. The key check accepts that program. `ListedIn` rejects it:

```
error[E0277]: the trait bound `twin::Ping: ListedIn<AltcantonGuest>` is not satisfied
```

So guard 4 keeps its mechanism and gains reach. **Its strength is now conditional**, and review
round 9 measured the condition: a hand-written `impl ListedIn<AltcantonGuest> for twin::Counter {}`
satisfies the bound, guard 1b passes because the twin's *key* is listed, and the program compiles.

No guard closes that. Separating two types that share a key needs type identity, type identity needs a
trait bound, and the trait must be implementable in the guest crate — which is exactly what lets a
component list a library crate's templates. A trait a crate must be able to implement is one it can
implement for anything, and any marker the macro generates is a type the author can name.

So the guards catch mistakes. Writing the line the documentation forbids, in your own crate, is not a
mistake — it is the same act as declaring `module!` for a package you do not own. Issue #38 carries
both.

### 4.2 `Listed` goes

Nothing in `guest!` needs the bare `Listed` once guard 4 takes a parameter, and
nothing else in the tree reads it. The plan deletes it. That is a public interface
change in `altcanton-contract`, and it is safe because no guest implements the
trait by hand — only the macro ever did.

Three lines in `docs/contract-language.md` name `Listed` and become false with it:
the guard-4 error it quotes, the guard list under "Keeping this current", and the
sentence saying the macro reserves two item names, which becomes three.

### 4.3 Guard 1 has to be rewritten with it

**Added on 2026-08-22, after review of PR #35.** This spec claimed the marker change touches guard 4
alone. It does not.

Guard 1 compared each listed template against the **first** listed one, so the first was never
checked. That was safe only because of the orphan rule: `impl Listed for X` needed a local `X`, so a
foreign template could not be listed at all, in any position. The typed-code-ref spec's §7.2 called
that a bonus. §4 above removes it on purpose, because it is exactly what blocks the pattern.

Removing it opened a hole. Both of these compiled clean:

```rust
altcanton_contract::module!("market");
guest! { templates: [token_lib::Token], choices: [] }   // exports another package's whole table
guest! { templates: [Token, Listing],  choices: [] }    // blames Listing for Token being first
```

The first is the dangerous one. A crate declaring one package can export another package's entire
dispatch table. Registered under its own name every call answers "unknown template"; registered
under the other name it shadows the real component.

**Guard 1 now compares every listed template against `crate::__ALTCANTON_MODULE`.** It states the
rule instead of inheriting it from coherence, and it names the offending type wherever that type sits
in the list.

The cost is one requirement: **every crate invoking `guest!` declares `module!`**, including a
component crate whose templates all come from a library crate. `example-contracts/token` does.
A missing declaration reports `cannot find value '__ALTCANTON_MODULE' in the crate root`, which is
the error a misplaced `module!` already gave, and which `docs/contract-language.md` already answers.

`tests/ui/guard1_foreign_module_listed_first.rs` pins the case that slipped through. Removing guard 1
turns it and `guard1_foreign_module.rs` red, and no other case.

**A second hole, found by review round 7, needed guard 1b.** `ListedIn<AltcantonGuest>` is writable by
hand, where the bare `Listed` was not. So a crate could declare `module!("market")`, hand-write
`impl ListedIn<AltcantonGuest> for token_lib::Token {}`, define a choice with `type Tpl = Token`, and
export the dispatch key `("token", "Token", "Steal")` — guard 4 satisfied by the hand-written impl,
and guard 1 never looking, because the type is not in `templates:`. Measured: it compiled.

Guard 1b asks, for every listed **choice's** template, whether that template has a row in
`templates:`. It does not depend on the marker at all. **Review round 8 found the first version too
weak**: it compared modules, so a hand-written marker for an *unlisted template of this crate's own
package* still compiled, and the component then answered for that template's choices while having no
row for the template. Membership subsumes the module comparison, because guard 1 already pins every
listed template to this crate's `module!`. `guard1b_hand_written_marker.rs` and `guard1b_unlisted_own_template.rs` pin its two
halves, and removing guard 1b turns exactly those two red. All six components still build, and no fixture moves, because the guard is
`const`-evaluated.

## 5. A package lists what it defines

Unchanged from §7.2, and now exercised. The importing component crate lists only
its own templates and choices:

```rust
altcanton_contract::guest! { templates: [Listing], choices: [Mint, Resell] }
```

`Token` and `Transfer` are never listed there. The host asks each component about
its own templates alone, and routes every call by the code ref it receives.

A crate that declares a *different* package therefore cannot define a choice on this
package's template. Guard 1 rejects a listed template from another module, and a
choice's template must be listed, so the two close it from opposite sides.

**A crate declaring the same package can**, and the guards do not stop it.
`module!` is self-declared, so a crate writing `module!("token")` is part of
package `token` to the compiler, may list `token`'s templates, and may define its
own choices on them. Measured on 2026-08-22, after review round 4 of PR #35: the
program compiles and `cargo component build` produces a component. Before the
marker change the orphan rule made it impossible, which is why this section
originally claimed more than it now can. **Issue #38 carries it**, and it shares a
root cause with #37: nothing binds a crate, or a registered id, to the package it
claims.

## 6. How far the split goes

**Only the package that gets imported splits.** The pilot took that on
2026-08-21.

`counter`, `iou`, `disclosure` and `probes` keep their present shape, with types
and `guest!` in one crate. Two shapes then coexist under `example-contracts/`, and
`docs/contract-language.md` explains when an author needs which.

Splitting all four was considered. It buys one shape and makes every package
importable, and it costs four guests, four manifests, the `justfile` and four
fixtures, for no capability this sub-project needs.

## 7. What gets built

Two new example packages, because no existing pair can cross: `counter`'s
`IncrementOther` hardcodes exercising `Increment`, and only `counter` defines an
`Increment`.

| Crate | Kind | Holds |
|---|---|---|
| `example-contracts/token-lib` | plain library | `module!("token")`, `Token`, `Transfer` |
| `example-contracts/token` | component | `guest!` listing the library's types |
| `example-contracts/market` | component | `module!("market")`, `Listing`, `Mint`, `Resell`, importing `token-lib` |

**The spike used `tokens`, plural.** The measured strings in §2 and §11 therefore
read `tokens#Token`, and they are left as measured. What gets built uses `token`,
matching the singular style of `counter`, `iou` and `disclosure`.

`Mint` creates a `Token`, and `Resell` exercises `Transfer` on one. Between them
they cover both directions.

## 8. Testing

- One host test registers both components and asserts the create direction
  produces a `Create` whose code ref names `token`.
- One asserts the exercise direction produces a nested `Exercise` on the `token`
  package, whose own consequence creates a `Token`.
- **Three** `trybuild` cases cover guard 4 (this said two before the work ran): a choice whose
  template is unlisted, a twin type sharing a listed template's `MODULE` and `NAME`, and a choice on
  a template another package declares. The twin is the case a key comparison accepts, so it is the
  one that justifies the design.

`trybuild` arrives in a prerequisite pull request that covers all four guards and
closes issue #23. The pilot reopened that decision on 2026-08-21, after the
toolchain was pinned removed the version fragility that justified declining it.
- The existing suites re-run over four regenerated fixtures.

Conformance cannot help here. It re-runs a fixture and compares the result against
itself, so it proves the transaction replays, not that the routing is right.

## 9. Dependencies

No third-party dependency is added. **Two internal edges are, and both are
dev-only.** Both arrived with §14 item 5 rather than with the cross-package
pattern itself:

- `altcanton-execution` dev-depends on `altcanton-contract`, so a test can read
  `Template`/`Choice`. The helper itself is `create_args` in
  `altcanton-contract`, where §14 put it, so no host source names either trait.
  It does not return a `Command`, because a `CodeRef` lives in
  `altcanton-model` and `altcanton-contract` must not depend on that crate — the
  dependency would make **every guest** compile `altcanton-model` into wasm. It
  takes the constructor instead: `create_args(&tpl, CodeRef::new)` returns
  `Result<(R, serde_json::Value), serde_json::Error>`, where `R` is whatever the
  caller's constructor returns.
- `altcanton-execution` dev-depends on `example-contracts/token-lib`, so a test
  can build a command from the very type the `token` component compiles.

**A client crate outside this workspace takes three normal edges**, not two:
`altcanton-contract` for the helpers, `altcanton-model` for `CodeRef::new`, and
`altcanton-execution` for `Command`. The two dev-only edges above are a fact
about this workspace, not about what a submitter needs.
`docs/contract-language.md` says the same in its client section.

**The second edge has a consequence worth knowing.** `token-lib` sits under
`example-contracts/`, which the root manifest excludes, and it pins its own
`Cargo.lock`. Dev-dependencies are still resolved, so moving or renaming that
crate breaks `cargo metadata` for the whole workspace, not just one test target.
And the host-side `Token` resolves against the root lock while the fixture's
`Token` resolved against the guest's own — `serde_json` 1.0.151 there against
1.0.150 here today. No behavioural difference for these types, and nothing
signals when it widens.

This project allows a dependency that earns its place, and asks only that the
pull request say why. The three new example crates sit outside the workspace,
like every guest, and no third-party version moves.

## 10. Docs

- `docs/contract-language.md`: how to import another package, when a package needs
  the library-crate split, and that a package cannot define a choice on another
  package's template.
- `CHANGELOG.md`: the pattern, the marker change, and the two new packages.
- The codegen spec's §7.3 is stale and this spec supersedes it.

## 11. Verified by spike

Measured in `.claude/worktrees/spike+cross-package`, from `16a5174`.

| Claim | Evidence |
|---|---|
| A plain library crate can define a package's templates | builds |
| A component crate can list a library crate's types | builds, once the marker takes a parameter |
| `impl Listed for T` blocks that today | `error[E0117]` |
| A guest cannot be depended on as an rlib | 14 duplicate WIT export symbols at link |
| `ListedIn<Local>` satisfies the orphan rule | the component crate builds |
| Guard 4 still catches an unlisted template | `E0277`, naming the offending type |
| A key check would not | it accepts the twin-type program |
| The create direction works | `Create { module: "tokens", name: "Token" }` |
| The exercise direction works | nested `Exercise { choice: "Transfer" }` |
| The four existing guests are unaffected | all four rebuild; `altcanton-contract` gives 19 passed |
| The marker change regresses nothing | the execution suite gives 52 passed, the same as `16a5174` |

## 12. Non-goals and what stays untested

> **Three of these did not survive implementation.** They are kept as written, with the corrections
> beneath, because a non-goals list that is quietly edited stops being evidence of what was intended.

- No change to the `Template`, `Choice` or `Ledger` traits. **Still true.**
- No change to the WIT world, the host, the model, the store or the wire format. **The host
  changed.** `ComponentRegistry::new` now rejects a module id registered twice, where it used to
  overwrite silently. Every caller of `Interpreter::new` can see that, so scope re-testing to include
  the host.
- No change to `guest!`'s invocation form, and no change to guards 1, 2 or 3. **The invocation form is
  unchanged; guard 1 is not.** §4.3 rewrites it, because the marker change removed the orphan rule
  that had been covering a gap in it. A crate could otherwise list only a foreign template and export
  another package's whole dispatch table. Guards 2 and 3 are untouched.
- **A new requirement arrived with guard 1**: every crate invoking `guest!` declares `module!`, even
  one whose templates all come from a library crate.
- **Contract id derivation across packages is not examined.** The spike read the
  transactions for structure, not for ids. Nothing suggests a problem, because
  `derive_contract_id` already hashes the code ref's two fields. **Issue #34
  carries this gap**, and names exactly what was not measured: whether an id
  derived for a foreign template commits to the defining package's module rather
  than the calling one.
- ~~**A choice on another package's template stays untested.**~~ **Closed during implementation.**
  Both ways of trying it were measured, and each is rejected by a different guard.
  `tests/ui/guard4_choice_on_a_foreign_template.rs` pins the unlisted form, and
  `tests/ui/guard1_foreign_module.rs` pins the listed one. The plan expected a two-crate fixture to
  be needed and pre-authorised filing an issue instead; a hand-written `impl Template` declares
  `MODULE` directly, so one file expresses it.
- Layer 3 is untouched.

## 13. Open points for the plan

1. ~~Whether to delete `Listed` or deprecate it.~~ **Settled.** Deleted, per §4.2
   and the plan's Task 1.
2. ~~Whether the two new packages join `just build-contracts` and
   `just test-contracts`, and whether their fixtures are committed.~~ **Settled.**
   Both components join both recipes and both fixtures are committed;
   `token-lib` joins `just test-contracts` only, because it is not a component.
3. ~~Whether guard 4's rejection becomes a test.~~ **Settled on 2026-08-21.** It
   becomes two `trybuild` cases. The pilot reopened issue #23, pinned the
   toolchain, and chose the ecosystem-standard tool over a hand-rolled harness.
4. ~~Naming.~~ **Settled.** `token` and `market`, per the plan's Task 2. The spike
   used `tokens`; §7 records why the built name is singular.
