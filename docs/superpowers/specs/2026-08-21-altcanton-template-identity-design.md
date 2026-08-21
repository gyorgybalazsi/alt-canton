# alt-canton — Declare a package's module once, derive every name

**Status:** Drafted 2026-08-21, revised the same day after one verification pass, then **corrected
after implementation** — §10.1's fourth count was false and §7.1 understated the reason. Implemented
on PR #26, which the pilot's proc-macro decision settled at §12 item 5.
**Scope:** Sub-project 3 of the guest-dispatch work. A contract author writes 22 string constants across
the four guests today. This derives `Template::NAME` and `Choice::NAME` from the Rust identifier, and
declares `MODULE` once per crate instead of once per template. It changes the author-facing surface,
which is why it is its own sub-project. It also closes §14 item 6 of
`2026-08-20-altcanton-guest-dispatch-codegen-design.md`, the deferred re-evaluation of `macro_rules!`
against a proc macro — and §10.1 now recommends the proc macro, for reasons the earlier draft of this
spec had wrong.

**The one question this spec put to the pilot is answered.** They chose the attribute proc macro on
2026-08-21. §10.1 and §12 item 5 carry the question and the reasoning.

## 1. Purpose

A code ref names one template, and PR #22 made it two fields. An author now writes both by hand:

```rust
impl Template for Iou {
    const MODULE: &'static str = "iou";
    const NAME: &'static str = "Iou";
    fn signatories(&self) -> Vec<String> { vec![self.owner.clone()] }
}
```

`"Iou"` and `struct Iou` are two independent facts. So are `"iou"` and the package. The same holds for
every `Choice`:

```rust
impl Choice for FetchAndFlag {
    type Tpl = Iou;
    const NAME: &'static str = "FetchAndFlag";
    const CONSUMING: bool = false;
    // ...
}
```

The four guests carry **7 `MODULE` constants and 15 `NAME` constants**, across 7 `Template` impls and
8 `Choice` impls. This spec removes all 22 and adds four `module!` calls.

## 2. The defect

### 2.1 A name and its type are two facts that must agree

Write `NAME: &'static str = "Iuo"` and the code compiles. The guest exports a dispatch table keyed on
`Iuo`. Every host call arrives for `Iou`, so every export misses.

How loudly depends on the export. `precond` and `exercise_choice` reject and name the code ref, so a
create is loud: measured, `precondition failed: unknown template disclosure#Shared`. The other five
answer an empty list or `false` — those are the exports
`the_five_channelless_exports_stay_silent_for_now` pins, and §14 item 1 of the codegen spec gives them an
error channel. (§2.3 of that spec counts *four* silent exports for a different question, an omitted row;
it includes `precond`, which is loud here. The two sets are not the same and neither is "five of seven".)

A rename is the sharper case. Rename `struct Iou` to `struct Note` and the constant still says `"Iou"`.
The code compiles and the guest answers for a name no type carries.

### 2.2 The module is one fact written seven times

Every template in a package declares the same `MODULE`. `disclosure` writes `"disclosure"` three times
and `probes` writes `"probes"` twice. A typo is caught, but only because PR #22 added `guest!`'s guard 1
for exactly that case. The guard exists because the repetition exists.

### 2.3 What PR #22 already closed, so this spec does not re-open it

Two templates in one package cannot share a `(MODULE, NAME)` key, and two choices cannot share a
`(MODULE, NAME, choice)` key. `guest!`'s guards 2 and 3 reject both at compile time. This spec narrows
the hazard those guards cover; §6 explains why it keeps every guard anyway.

## 3. The author-facing surface

Three macros in `altcanton-contract`. The traits do not change.

```rust
// crates/…/src/lib.rs — at the crate ROOT, not inside a module. See §5.1.
altcanton_contract::module!("disclosure");

pub struct Shared { pub owner: String, pub watcher: String, pub amount: i64 }
altcanton_contract::template!(Shared {
    fn signatories(&self) -> Vec<String> { vec![self.owner.clone()] }
    fn observers(&self) -> Vec<String> { vec![self.watcher.clone()] }
    fn precond(&self) -> Result<(), String> {
        if self.owner == self.watcher { Err("owner and watcher must differ".into()) } else { Ok(()) }
    }
});

pub struct Archive;
altcanton_contract::choice!(Archive {
    type Tpl = Shared;
    const CONSUMING: bool = true;
    fn controllers(&self, t: &Shared) -> Vec<String> { vec![t.owner.clone()] }
    fn exercise(self, _l: &dyn Ledger, _t: Shared) -> Result<Vec<u8>, String> { Ok(Vec::new()) }
});
```

Each body is the trait impl an author writes today, minus the name constants. `choice!` keeps `type Tpl`
and `const CONSUMING` in the body on purpose: both are author decisions, and leaving them verbatim keeps
the body ordinary Rust rather than invented syntax.

The `guest!` invocation does not change.

## 4. Decisions

### 4.1 The module is declared, not derived

`env!("CARGO_PKG_NAME")` works inside the expansion. Measured, it yields `"iou-guest"`, because that is
the package name in `example-contracts/iou/Cargo.toml`. The module the host registers is `"iou"`.
Renaming the four crates would close that gap, and they sit outside the workspace, so it is cheap.

This spec still declares it, for two reasons.

**It would not remove the string that matters.** A module name appears in three places that must agree:
the guest's constant, the host's registry key, and every `CodeRef` a client or a peer sends. The registry
key is hand-written at **19 sites**, measured: 16 across 12 files under
`crates/altcanton-execution/tests/`, two in `crates/altcanton-execution/examples/demo.rs`, and one in
`crates/altcanton-participant/examples/demo_layer3.rs`. Deriving the guest's constant leaves all 19, and
§7.4 of the typed-`CodeRef` spec records that as the more dangerous of the two: a mismatch there is
detectable but reported as the wrong cause.

**A code ref is a wire identity, not a build artifact.** It is hashed into every content-addressed
contract id. If `MODULE` came from the package name, renaming a directory would change contract ids.

So `module!("iou")` takes a literal. One per crate, not one per template.

### 4.2 Both names are derived from the identifier

`stringify!($t)` gives the identifier as written. The author names the type once, in the macro call, so
the constant cannot disagree with the type. §2.1's typo becomes unrepresentable, and a rename
propagates.

`Choice::NAME` is derived the same way, for the same reason. A choice name is a wire identity exactly as
a template name is: it crosses the ABI, it is stored on an `Exercised` node as `choice_name`, and
`run_exercise` takes it from a client command as a `&str`.

### 4.3 A rename changes the wire identity, and the existing suite already catches it

The earlier draft called this "the decision that most deserves the pilot's attention" and said a rename
would be silent. **That was wrong, measured both ways.** An IDE-style rename — identifier everywhere,
string literals never — fails the suite loudly on both paths.

**A client-command create.** `struct Shared` → `struct Held`, fixture rebuilt: three of the four tests in
`crates/altcanton-execution/tests/disclosure.rs` fail with
`Reject("precondition failed: unknown template disclosure#Shared")`. No contract id changes on this
path. `derive_contract_id` hashes the `CodeRef` it is *given*, and for a `Command::Create` that is the
client's literal, not `Template::NAME`. The rename breaks dispatch, not the id.

**A guest-initiated create.** `struct Revealed` → `struct Disclosed`, where the code ref does come from
`T::MODULE`/`T::NAME` via `ac::create`: `disclosure.rs:97` fails with
`left: CodeRef { module: "disclosure", name: "Disclosed" }`, `right: … "Revealed"`.

Every guest is named by a host test that would catch this: `counter` by nine registrations, `iou` by
`branching.rs:13`, `probes` by `determinism.rs:11`, `purity.rs` and `error_kinds.rs`.

**The per-guest pinning test is still worth taking, as a belt over braces.** It writes the protocol
identity down as a fact, and it is the only thing that would cover a future guest with no host test:

```rust
#[test]
fn code_refs_are_the_ones_the_host_registers() {
    assert_eq!((Shared::MODULE, Shared::NAME), ("disclosure", "Shared"));
    assert_eq!((Private::MODULE, Private::NAME), ("disclosure", "Private"));
    assert_eq!((Revealed::MODULE, Revealed::NAME), ("disclosure", "Revealed"));
    assert_eq!(<Archive as Choice>::NAME, "Archive");
    assert_eq!(<Reveal as Choice>::NAME, "Reveal");
}
```

It is not circular. Measured: after an IDE-style rename the assertion reads `(Held::MODULE, Held::NAME)`
against the untouched literal and fails. Its strength is a function of the rename method — a blind
`sed s/Shared/Held/g` over the crate rewrites the literal too, and it passes. §12 item 2 decides where it
runs, because nothing runs a guest crate's tests today.

### 4.4 The traits keep their constants, and hand-written impls stay legal

`Template` and `Choice` do not change. `MODULE`, `NAME` and `CONSUMING` stay where they are. The macros
generate an impl; they do not replace the trait.

So a hand-written impl keeps compiling, no guest is forced to migrate, and `guest!` works either way.
§6 records the consequence: guard 1 stays fully load-bearing for exactly as long as this holds.

### 4.5 No guard is deleted

§6 gives the reasoning per guard. Deleting a working compile-time guard to save three lines is a poor
trade, and the last sub-project produced direct evidence that reasoning about these guards without
measuring is unreliable.

## 5. What changes, layer by layer

### 5.1 `altcanton-contract`

Three `macro_rules!` macros. **`module!` places its constant wherever it is invoked, and `template!`
reads the crate root, so `module!` must be invoked at the crate root.** That is a requirement, not a
convention, and it is the one footgun this surface introduces.

```rust
/// Declares this package's module name. Invoke it at the crate root — `template!`
/// reads `crate::__ALTCANTON_MODULE`, so a nested invocation is not found.
#[macro_export]
macro_rules! module {
    ($m:literal) => { pub(crate) const __ALTCANTON_MODULE: &str = $m; };
}

// `crate::` is deliberate here, exactly as in `guest!`: the expansion resolves
// `crate` against the guest crate, and `$crate` would resolve to this one.
// Never apply clippy's suggestion. See HANDOVER.md.
#[allow(clippy::crate_in_macro_def)]
#[macro_export]
macro_rules! template {
    ($t:ident { $($body:tt)* }) => {
        impl $crate::Template for $t {
            const MODULE: &'static str = crate::__ALTCANTON_MODULE;
            const NAME: &'static str = stringify!($t);
            $($body)*
        }
    };
}

#[macro_export]
macro_rules! choice {
    ($c:ident { $($body:tt)* }) => {
        impl $crate::Choice for $c {
            const NAME: &'static str = stringify!($c);
            $($body)*
        }
    };
}
```

The `#[allow]` on `template!` is required, not decorative. Measured: without it clippy fires
`crate_in_macro_def` and suggests `$crate`, which would break every guest. `altcanton-contract` is
clippy-clean today only because `guest!` carries the same allow.

Two consequences of the crate-root rule that the plan must absorb:

- **A crate can carry exactly one derived module name.** `lib.rs`'s test module uses `MODULE = "sample"`
  and `guest.rs`'s uses `"demo"`. Only one can convert; the other stays hand-written. That is what makes
  §8's third test a real example rather than a fixture.
- **Use `//`, not `///`, above the invocation.** Measured: a doc comment on a macro invocation gives
  `warning: unused doc comment`.

A template *inside* a submodule is fine. Measured: `mod a { template!(Iou { .. }) }` with `module!` at the
root compiles and derives the root's value. The rule is exactly "`module!` at the crate root, templates
anywhere".

The matcher is `$t:ident`, not `$t:ty`. A path would let `template!(inner::Iou { .. })` through and
`stringify!` would yield `"inner::Iou"`, which is not a template name.

**Placement.** `guest.rs` is 461 lines: the macro body ends at 248 and `mod tests` runs 250 to 461. The
plan decides between appending to it and a sibling `author.rs`. Either way the macros must sit **before**
`mod tests`, or clippy fires `items_after_test_module` — measured.

### 5.2 The guest crates

Each gains one `module!` call at its crate root and loses its name constants: `counter` 1 template and 3
choices, `iou` 1 and 1, `disclosure` 3 and 2, `probes` 2 and 2.

Each also **drops `Choice` and `Template` from its `use` line**. The macro writes `$crate::Template` and
`$crate::Choice`, so both imports go unused, and all four guests open with
`use altcanton_contract::{self as ac, Choice, Ledger, Template};`. Measured: leaving them gives
`warning: unused import` in guests that build clean today. If §4.3's pinning test lands in a guest, that
guest needs the traits back in scope for the test module.

`probes` converts. Its faults are of two kinds, and only one lives in the dispatch table:
`adversarial-guests/README.md` records `Mute`'s missing `controllers` row, `Naughty`'s row for a name
with no `Template` impl, and the unwired `observers` as table faults, while `Silent` is "an ordinary
template whose `signatories` body returns nothing" and `Tick::exercise` holds a mutable global. Those two
are faults *in* trait impls, and both are legal for any author to write, so `template!` and `choice!`
carry them unchanged. Measured: converted `probes` builds clean and the whole suite stays green.

`probes` has no `guest!` invocation, so no guard protects its `module!("probes")` against the literal
`"probes"` arms in its hand-written table. Measured: changing it to `"probe"` fails both tests in
`determinism.rs`, loudly. Covered.

`Naughty` has no `Template` impl on purpose and gains none.

All four `.wasm` fixtures change. Each `src/bindings.rs` is re-emitted but byte-identical, because the
WIT is untouched — expect no `bindings.rs` diff, and do not go looking for one.

### 5.3 Docs

`docs/contract-language.md` carries the largest edit. Its `Template` block (lines 29-30), its `Choice`
block (line 47), its worked `Counter` example (86-99), `FetchAndFlag` (117-119) and its guest-crate
section (165-169) all show constants an author no longer writes. Its "Keeping this current" checklist
(line 384) gains three macros. Nothing else in the repo shows a `Template` or `Choice` impl.

`CHANGELOG.md` gains an entry. `HANDOVER.md` is rewritten.

## 6. The four guards after the change

| Guard | Mechanism | Status |
|---|---|---|
| 1. one module per package | `str_eq` assertion | fully load-bearing; keep |
| 2. no two templates share a key | `count_pair(..) == 1` | narrower hazard; keep |
| 3. no two choices share a key | `count_triple(..) == 1` | narrower hazard; keep |
| 4. a choice's template is listed | `Listed` trait bound | unchanged |

**Guard 1 is not weakened at all**, and the earlier draft of this spec had that wrong. Derived templates
in one crate agree by construction, but §4.4 keeps hand-written impls legal, so a hand-written
`impl Template` with a typo'd `MODULE` is guard 1's original hazard, untouched. Measured: a crate with one
derived template and one hand-written `Legacy` whose `MODULE` is `"probes"` against a root constant of
`"probe"` fails with `guest!: Legacy declares a different MODULE from the first listed template`.

For a listed template from *another* crate, guard 1 and `Listed`'s orphan rule both fire, together, not
one instead of the other. Measured: `error[E0117]` and `error[E0080]` in the same build.

**Guards 2 and 3** cover a narrower hazard. A name comes from an identifier now, and two types cannot
share an identifier inside one Rust module. Two types in *different* modules of one crate still can:
`a::Iou` and `b::Iou` would both derive `NAME = "Iou"` under the same `MODULE`, and listing both in one
`guest!` is exactly the collision guard 2 rejects. So the hazard goes from one keystroke away to exotic,
and the guards still earn their three lines.

## 7. Accepted risks

### 7.1 A forgotten or misplaced `module!` reports a missing constant

Measured: `error[E0425]: cannot find value '__ALTCANTON_MODULE' in the crate root`, pointing at the
invocation, once per derived template. **No macro can detect the absence of an earlier item**, because
a macro sees only the item it is attached to. So an authored message is out of reach for the proc macro
as much as for `macro_rules!`, and §10.1's fourth count was wrong to claim otherwise. The same error
appears when `module!` is invoked inside a module rather than at the crate root, which is the likelier
mistake.

The constant's name is the mitigation. `__ALTCANTON_MODULE` appears nowhere else, so the error is
searchable, and `docs/contract-language.md` will answer it. An author hits this once per package.

### 7.2 `impl Template for Iou` no longer appears in the source

A reader grepping for `impl Template` finds nothing in a converted guest. This is the strongest argument
for §10.1's proc macro, which keeps the impl visible.

### 7.3 Converted bodies leave rustfmt's reach

rustfmt does not format inside a macro invocation. Measured: the converted tree reports 483
`cargo fmt --all --check` diffs where the baseline reports 487, and the drop is bodies becoming
unformattable rather than anything being fixed. The repo never runs `fmt`, so the impact is near zero —
but §11's figure will move, and someone will wonder why.

## 8. Testing

**`altcanton-contract`.** The macro's own test module converts, which makes it the first consumer, and its
existing 15 tests then exercise the generated impls unchanged. Per §5.1 only one of the crate's two test
modules can convert, so `lib.rs`'s `Sample`/`Bump` stay hand-written. Add three tests:

- `template!` derives `NAME` from the identifier and `MODULE` from the crate constant.
- `choice!` derives `NAME` from the identifier and passes `type Tpl` and `const CONSUMING` through.
- a hand-written `impl Template` still satisfies `guest!` — `Sample`/`Bump` are that example, so this
  pins §4.4 against real code rather than a fixture.

**Each guest.** One code-ref test per guest, per §4.3.

**The existing suite over regenerated fixtures.** This is the primary coverage, as it was for both
sub-projects before it. `just build-contracts` rebuilds all four fixtures, then
`cargo test --workspace -- --test-threads=1`. `conformance` is load-bearing: it re-runs a transaction and
compares byte for byte, including contract ids, which hash the module and the name.

**The baseline** is measured on the branch tip before any edit. `main` at the merge of PR #22 gives 207
passed, 0 failed, 1 ignored — in two groups, because a single `cargo test --workspace` flakes on the
pilot's machine when another project's containers restart.

## 9. Verified by spike and by one verification pass

Everything in §5, §6 and §7 marked "measured" was compiled or run. The verification pass built the three
macros into a scratch copy of `altcanton-contract`, converted the macro's own test module and the
`disclosure` guest, and ran `cargo test -p altcanton-contract`, `cargo component build --release` and the
workspace suite.

Findings that changed this spec: the crate-root rule (§5.1), the one-module-per-crate consequence (§5.1),
the required `#[allow]` (§5.1), the four `use` lines (§5.2), guard 1 staying load-bearing (§6), the
rename hazard already being covered (§4.3), the registry-key count (§4.1), `guest.rs`'s real length
(§5.1), and the proc macro's real cost (§10.1).

## 10. Alternatives considered

### 10.1 An attribute proc macro — recommended, and the pilot's call

§12.1 of the codegen spec chose `macro_rules!` over a proc macro, and §14 item 6 deferred a
re-evaluation: "The surface is identical, so the choice is free to revisit." This sub-project is the
moment, because the surface is no longer identical.

```rust
#[altcanton_contract::template]
impl Template for Iou {
    fn signatories(&self) -> Vec<String> { vec![self.owner.clone()] }
}
```

An attribute macro on an impl block sees the self type, so it can inject both constants.

**The earlier draft of this spec declined it on a false cost**, saying it needed three new dependencies.
§12.1 of the codegen spec had already measured the opposite, and the verification pass confirmed it from a
guest build log: `proc-macro2`, `quote` and `syn` are **already compiled by every guest build**, because
`serde`'s derive is itself a proc macro. ~~The real cost is one new workspace crate and zero new
dependencies.~~

**Corrected on PR #26: one new workspace crate and one third-party compilation unit.** That
measurement read `iou`'s lock alone, and the four guest locks are not alike. `disclosure`'s lock
already carried **syn 3**, the other three carried syn 2, and one source cannot compile against both
majors, because syn 3 drops the negative-impl marker from `ItemImpl::trait_`. The pilot chose syn 3,
so the workspace and the three older guest locks each gain one syn unit until they update, and
`disclosure` gains none. `quote` and `proc-macro2` were already everywhere, as claimed.

With the numbers corrected, the proc macro is the better option on three counts. A fourth, claimed
here before implementation, turned out to be false; it is struck through below and §7.1 carries the
measurement.

- it keeps `impl Template for Iou` in the source, answering §7.2;
- it reads as ordinary Rust, so no author has to learn a macro body grammar;
- it does not need `crate::__ALTCANTON_MODULE` inside a `macro_rules!` definition, so it avoids the
  second `#[allow(clippy::crate_in_macro_def)]` and the `clippy --fix` footgun `HANDOVER.md` warns about;
- ~~it can emit an authored error for a missing `module!`, which §7.1 cannot.~~ **False, measured on
  PR #26.** A macro of either kind sees only the item it is attached to, so neither can detect a
  missing sibling item. The proc macro gives the identical `E0425`. What it does author instead — and
  `macro_rules!` cannot — is an error for a hand-written `NAME` or `MODULE` under the attribute, for
  the wrong trait, for an inherent impl, and for a generic self type. Ten unit tests assert those
  messages, because the expansion is a plain function over a `TokenStream`.

Against it: one new crate, proc-macro build and debug ergonomics, and a `macro_rules!` version that is
already measured working end to end.

**This spec recommended the proc macro and left the decision to the pilot, who chose it**, because it changes the
author-facing surface and the workspace layout. §12 item 5 says ask before writing the plan, since a plan
written against the wrong one is wasted.

### 10.2 Deriving `MODULE` from the package name

§4.1 covers it. Rejected: it leaves 19 hand-written registry keys, and it makes a directory rename change
contract ids.

### 10.3 A `#[derive(Template)]` on the struct

A derive macro sees the struct's identifier, so `NAME` is available. It cannot see the author's method
bodies, so the impl would split between the derive and an inherent impl. A trait impl is one block in
Rust for a reason. Rejected.

### 10.4 Deleting guard 1 as redundant

§6 covers it, and the reasoning that made it look redundant was wrong. Rejected.

## 11. Non-goals

- No change to the `Template`, `Choice` or `Ledger` traits.
- No change to the WIT world, the model, the proto, the store or the Layer 3 wire format. This is a
  surface change above the ABI.
- No change to `guest!`'s invocation form, and no change to its four guards.
- No change to `CodeRef`, `derive_contract_id`, or any contract id — provided no type is renamed. §4.3's
  test and the existing suite are what make that checkable.
- No error channel on the five channelless exports. That is §14 item 1 and it is the next piece of work
  either way.
- No renaming of the four guest crates, and no `crate-type` change unless §12 item 2 picks option 3.
- No reformatting. `cargo fmt --all --check` reports 487 diffs across 68 files on `main`; §7.3 explains
  why that number drops rather than rises.

## 12. Open points for the plan

1. **Where the macros live.** `guest.rs` is 461 lines, half of it a test module. A sibling `author.rs`
   would separate what an author writes from what the dispatch needs. Either way they go before
   `mod tests`, per §5.1.
2. **Where the per-guest code-ref test runs.** Two options, both measured.
   - **Option 1, a `#[cfg(test)] mod tests` inside each guest crate.** Works today with nothing added:
     the verification pass ran §4.3's exact assertions green under `cargo test` in the guest directory,
     on the host target, with no `crate-type` change. It needs a runner — `just build-contracts` could
     gain a `cargo test` per guest, or a new recipe could.
   - **Option 3, assertions in `altcanton-execution`'s fixture tests**, which the earlier draft
     recommended for putting the literal beside the registry key. **It does not work as written.** All
     four guests are `crate-type = ["cdylib"]`, which emits no rlib, so Cargo accepts a dev-dependency on
     them and the crate is still not linkable: `error[E0433]: cannot find module or crate
     'disclosure_guest'`. Making it work needs `crate-type = ["cdylib", "rlib"]` in all four guests plus
     five new dev-dependencies reaching into two excluded directories — and adding `rlib` changes the
     emitted component, measured as a different `disclosure.wasm` hash.
   - The plan should take option 1 unless it has a reason not to.
3. **Whether `probes` converts.** §5.2 says yes and measured it. The plan confirms the reading against
   `adversarial-guests/README.md`, and decides whether one hand-written impl stays there as well as in
   `lib.rs`.
4. **The order of work.** `altcanton-contract` first, then the guests, then the fixtures, then the docs.
   The workspace stays green throughout, because the traits do not change and hand-written impls stay
   legal — unlike sub-project 2, which could not.
5. **§10.1 went to the pilot first, and they chose the proc macro.** `macro_rules!` or a proc macro. This spec recommends the proc macro
   on corrected costs, and a plan written against the losing option is wasted work.
