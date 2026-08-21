# alt-canton — Declare a package's module once, derive every name

**Status:** Drafted 2026-08-21. Not planned, not implemented.
**Scope:** Sub-project 3 of the guest-dispatch work. A contract author writes three string constants
per package today, and fifteen more across the four guests. This derives `Template::NAME` and
`Choice::NAME` from the Rust identifier, and declares `MODULE` once per crate instead of once per
template. It changes the author-facing surface, which is why it is its own sub-project. It also closes
§14 item 6 of `2026-08-20-altcanton-guest-dispatch-codegen-design.md`, the deferred re-evaluation of
`macro_rules!` against a proc macro.

## 1. Purpose

A code ref names one template, and PR #22 made it two fields. An author now writes both of them by
hand:

```rust
impl Template for Iou {
    const MODULE: &'static str = "iou";
    const NAME: &'static str = "Iou";
    fn signatories(&self) -> Vec<String> { vec![self.owner.clone()] }
}
```

`"Iou"` and `struct Iou` are two independent facts. So are `"iou"` and the package. Nothing ties either
pair together, and the same holds for every `Choice`:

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
`Iuo`. Every host call arrives for `Iou`, so every export falls through. Five of the seven fall through
silently — that is §2.3 of the codegen spec, and PR #22's error channel work does not change which
ones.

A rename makes it worse. Rename `struct Iou` to `struct Note` and the `NAME` constant still says
`"Iou"`. The code compiles, and the guest now answers for a template name no type is called.

### 2.2 The module is one fact written seven times

Every template in a package declares the same `MODULE`. `disclosure` writes `"disclosure"` three times
and `probes` writes `"probes"` twice. A typo in one of them is caught, but only because PR #22 added a
guard for exactly that case (`guest!`'s guard 1). The guard exists because the repetition exists.

### 2.3 What PR #22 already closed, so this spec does not re-open it

Two templates in one package cannot share a `(MODULE, NAME)` key, and two choices cannot share a
`(MODULE, NAME, choice)` key. `guest!`'s guards 2 and 3 reject both at compile time. This spec narrows
the *hazard* those guards cover; §6 explains why it keeps the guards anyway.

## 3. The author-facing surface

Three macros in `altcanton-contract`. The traits do not change.

```rust
altcanton_contract::module!("disclosure");          // once, in the guest's lib.rs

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

Each body is the trait impl an author writes today, minus the name constants. `choice!` keeps
`type Tpl` and `const CONSUMING` in the body on purpose: both are author decisions, and leaving them
verbatim means the body stays ordinary Rust rather than invented syntax.

The `guest!` invocation does not change.

```rust
altcanton_contract::guest! {
    templates: [Shared, Private, Revealed],
    choices:   [Archive, Reveal],
}
```

## 4. Decisions

### 4.1 The module is declared, not derived

`env!("CARGO_PKG_NAME")` works inside the expansion. Measured, it yields `"iou-guest"`, because that is
the package name in `example-contracts/iou/Cargo.toml`. The module the host registers is `"iou"`.
Renaming the four crates would close that gap, and they sit outside the workspace, so it is cheap.

This spec still declares it, for two reasons.

**It would not remove the string that matters.** A module name appears in three places that must agree:
the guest's constant, the host's registry key, and every `CodeRef` a client or a peer sends. The
registry key is hand-written at every call site — `Interpreter::new(vec![("iou".into(), path)])`, at
about nine test sites plus the Layer 3 demo. Deriving the guest's constant leaves that one untouched,
and §7.4 of the typed-`CodeRef` spec records it as the more dangerous of the two: a mismatch there is
detectable but reported as the wrong cause.

**A code ref is a wire identity, not a build artifact.** It is hashed into every content-addressed
contract id. If `MODULE` came from the package name, renaming a directory would silently change every
id in the system.

So `module!("iou")` takes a literal. One per crate, not one per template.

### 4.2 Both names are derived from the identifier

`stringify!($t)` gives the identifier as written. The author names the type once, in the macro call, so
the constant cannot disagree with the type. §2.1's typo becomes unrepresentable, and a rename
propagates.

`Choice::NAME` is derived the same way, for the same reason. A choice name is a wire identity exactly
as a template name is: it crosses the ABI, it is stored on an `Exercised` node as `choice_name`, and
`run_exercise` takes it from a client command as a `&str`.

### 4.3 A rename now changes the wire identity, and one test catches it

This is the cost of §4.2, and it is the decision that most deserves the pilot's attention.

Rename `struct Iou` to `struct Note` and the derived `NAME` follows. Every contract id derived from it
changes, because `derive_contract_id` hashes the name. Nothing complains.

Daml treats a template name as the identity, so a rename there is a breaking change requiring an
upgrade. Coupling them is therefore defensible. It still turns an ordinary Rust refactor into a
protocol change, silently.

**The fix is cheap and this spec takes it.** One test per guest pins the derived pair against a
literal:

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

That is not circular. The literal is the protocol identity, the derivation removes the drift inside the
impl, and the test fails on an accidental rename. It is the first place in the repo where a guest's
code refs are written down as facts rather than as constants.

§12 item 2 records where that test lives, because guest crates sit outside the workspace and nothing
runs their tests today.

### 4.4 The traits keep their constants, and hand-written impls stay legal

`Template` and `Choice` do not change. `MODULE`, `NAME` and `CONSUMING` stay where they are. The macros
generate an impl; they do not replace the trait.

So a hand-written impl keeps compiling, and no guest is forced to migrate. That matters for `probes`,
whose whole purpose is a table with deliberate faults, and it means `guest!` works either way.

### 4.5 No guard is deleted

§6 gives the reasoning per guard. In summary: guard 1 becomes nearly structural but not certainly so,
and guards 2 and 3 cover a narrower hazard than before. Deleting a working compile-time guard to save
three lines is a poor trade, and the last sub-project produced direct evidence that reasoning about
these guards without measuring is unreliable.

## 5. What changes, layer by layer

### 5.1 `altcanton-contract`

Three `macro_rules!` macros, in `guest.rs` beside `guest!` or in a new sibling module. The plan picks
one; `guest.rs` is 250 lines today.

```rust
/// Declares this package's module name. Write it once, in the guest's `lib.rs`.
/// `template!` reads it, so a package cannot spell its module two ways.
#[macro_export]
macro_rules! module {
    ($m:literal) => { pub(crate) const __ALTCANTON_MODULE: &str = $m; };
}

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

`crate::__ALTCANTON_MODULE` resolves against the guest crate, not against `altcanton-contract`. That is
the same resolution `guest!` already relies on for `crate::bindings`, and the comment there explains
why `$crate` would be wrong.

The matcher is `$t:ident`, not `$t:ty`. A path would let `template!(inner::Iou { .. })` through and
`stringify!` would yield `"inner::Iou"`, which is not a template name.

### 5.2 The guest crates

Each gains one `module!` call and loses its name constants: `counter` 1 template and 3 choices, `iou`
1 and 1, `disclosure` 3 and 2, `probes` 2 and 2.

`probes` converts its two `Template` impls and its two `Choice` impls. Its deliberate faults live in
the hand-written dispatch table, not in the trait impls, so converting them weakens nothing. The plan
confirms that reading against `adversarial-guests/README.md`.

`Naughty` has no `Template` impl on purpose and gains none.

All four `.wasm` fixtures and all four generated `bindings.rs` rebuild, because `altcanton-contract` is
a path dependency of every guest.

### 5.3 Docs

`docs/contract-language.md` is the author reference and carries the largest edit of the three. Its
`Template` block, its `Choice` block, its worked `Counter` example and its guest-crate section all show
the constants an author no longer writes. Its "Keeping this current" checklist names the macro's
invocation form, which gains two more macros.

`CHANGELOG.md` gains an entry. `HANDOVER.md` is rewritten.

## 6. The four guards after the change

| Guard | Mechanism | Status |
|---|---|---|
| 1. one module per package | `str_eq` assertion | nearly structural; keep |
| 2. no two templates share a key | `count_pair(..) == 1` | narrower hazard; keep |
| 3. no two choices share a key | `count_triple(..) == 1` | narrower hazard; keep |
| 4. a choice's template is listed | `Listed` trait bound | unchanged |

**Guard 1** asserts every listed template declares the first one's `MODULE`. Every local template now
reads one constant, so local templates agree by construction. The guard can then only fire for a
listed template from another crate, which reads *that* crate's constant. `Listed`'s orphan rule already
rejects an imported template, so guard 1 is nearly redundant — nearly, because the two rejections have
different messages and only guard 1's says what the author did wrong.

**Guards 2 and 3** cover a narrower hazard. A name comes from an identifier now, and two types cannot
share an identifier inside one Rust module. Two types in *different* modules of one crate still can:
`a::Iou` and `b::Iou` would both derive `NAME = "Iou"` under the same `MODULE`, and listing both in one
`guest!` is exactly the collision guard 2 rejects. So the hazard goes from one keystroke away to
exotic, and the guard still earns its three lines.

## 7. Accepted risks

### 7.1 A forgotten `module!` reports a missing constant, not a missing call

Measured: `error[E0425]: cannot find value '__ALTCANTON_MODULE' in the crate root`, pointing at the
`template!` invocation. That is not an authored message, and `macro_rules!` cannot detect the absence of
an earlier item, so an authored one is out of reach.

The constant's name is the mitigation. `__ALTCANTON_MODULE` appears nowhere else, so the error is
searchable and `docs/contract-language.md` will answer it. An author hits this once, on the first
template of a new package.

### 7.2 `impl Template for Iou` no longer appears in the source

A reader grepping for `impl Template` finds nothing in a converted guest. That is the strongest argument
for the proc-macro alternative of §10.1, which keeps the impl visible.

Two things bound it. `guest!` already hides `impl Guest for Component`, so the pattern is established
rather than new. And `docs/contract-language.md` is where an author starts, not grep.

### 7.3 A rename is a silent protocol change until the test runs

§4.3 covers this. The per-guest code-ref test is the counter, and §12 item 2 decides where it runs,
because nothing runs a guest crate's tests today.

## 8. Testing

**`altcanton-contract`.** The macro's own test module converts to `module!`/`template!`/`choice!`, which
makes it the first consumer. Its existing 15 tests then exercise the generated impls unchanged, so no
new dispatch test is needed. Add three:

- `template!` derives `NAME` from the identifier and `MODULE` from the crate constant.
- `choice!` derives `NAME` from the identifier and passes `type Tpl` and `const CONSUMING` through.
- a hand-written `impl Template` still satisfies `guest!`, so §4.4's claim is pinned.

**Each guest.** One code-ref test per guest, per §4.3.

**The existing suite over regenerated fixtures.** This is the primary coverage, as it was for the two
sub-projects before it. `just build-contracts` rebuilds all four fixtures and
`cargo test --workspace -- --test-threads=1` runs everything. `conformance` is load-bearing: it re-runs
a transaction and compares byte for byte, including contract ids, which hash the module and the name. So
a green `conformance` proves the derived values match what the host and the store expect.

**The baseline to compare against** is measured on the branch tip before any edit. `main` at the merge
of PR #22 gives 207 passed, 0 failed, 1 ignored — measured in two groups, because a single
`cargo test --workspace` flakes on the pilot's machine when another project's containers restart.

## 9. Verified by spike

Measured on 2026-08-21 with rustc 1.97.1, in a two-crate probe, so every macro crossed a crate boundary
the way a real guest does.

1. **`template!` works.** `stringify!($t)` yields `"Iou"`. Method bodies pass through untouched,
   including an overridden `observers` and `precond`. The generated impl satisfies the trait.
2. **`choice!` works** with the body carrying `type Tpl` and `const CONSUMING` verbatim.
   `<Archive as Choice>::NAME` is `"Archive"` and `CONSUMING` is `true`.
3. **`module!` works across the boundary.** `crate::__ALTCANTON_MODULE` resolves against the invoking
   crate, so `<Shared as Template>::MODULE` is `"disclosure"`.
4. **`env!("CARGO_PKG_NAME")` yields the wrong value.** In `example-contracts/iou` it is `"iou-guest"`;
   the registered module is `"iou"`. Under a bare `rustc` it is not defined at all. §4.1 declines it for
   stronger reasons than this, but the mismatch is real.
5. **A forgotten `module!` gives** `error[E0425]: cannot find value '__ALTCANTON_MODULE' in the crate
   root`, pointing at the `template!` invocation.

## 10. Alternatives considered

### 10.1 An attribute proc macro, which closes §14 item 6

§12.1 of the codegen spec chose `macro_rules!` over a proc macro, and §14 item 6 deferred a
re-evaluation: "The surface is identical, so the choice is free to revisit." This sub-project is the
moment, because the surface is no longer identical.

```rust
#[altcanton_contract::template]
impl Template for Iou {
    fn signatories(&self) -> Vec<String> { vec![self.owner.clone()] }
}
```

An attribute macro on an impl block sees the self type, so it can inject both constants. It reads as
ordinary Rust, and it keeps `impl Template for Iou` in the source, which answers §7.2 outright.

This spec declines it. The cost is a new proc-macro crate and three dependencies — `syn`, `quote` and
`proc-macro2` — for a change that removes two lines per template. The repo has no proc macro today, and
`macro_rules!` does the whole job, measured. **The pilot should overrule this if §7.2's readability cost
matters more than three dependencies**, because that is the one place where the alternative is plainly
better.

### 10.2 Deriving `MODULE` from the package name

§4.1 covers it. Rejected: it leaves the registry key hand-written, and it makes a directory rename
change every contract id.

### 10.3 A `#[derive(Template)]` on the struct

A derive macro sees the struct's identifier, so `NAME` is available. It cannot see the author's method
bodies, so the trait impl would have to be split between the derive and an inherent impl. That is
surprising, and a trait impl is one block in Rust for a reason. Rejected.

### 10.4 Deleting guard 1 as redundant

§6 covers it. Rejected: only guard 1's message says what the author did wrong.

## 11. Non-goals

- No change to the `Template`, `Choice` or `Ledger` traits.
- No change to the WIT world, the model, the proto, the store or the Layer 3 wire format. This is a
  surface change above the ABI.
- No change to `guest!`'s invocation form, and no change to its four guards.
- No change to `CodeRef`, `derive_contract_id`, or any contract id — provided no type is renamed. §4.3's
  test is what makes that provision checkable.
- No error channel on the five silent exports. That is §14 item 1 and it is the next piece of work
  either way.
- No proc macro, unless the pilot overrules §10.1.
- No renaming of the four guest crates.
- No reformatting. `cargo fmt --all --check` reports 487 diffs across 68 files, which is the repo's
  compact style and not drift.

## 12. Open points for the plan

1. **Where the three macros live.** `guest.rs` is 250 lines and already holds `guest!` plus four
   helpers. A sibling `author.rs` would separate "what an author writes" from "what the dispatch
   needs". `#[macro_export]` places a macro at the crate root either way.
2. **Where the per-guest code-ref test runs.** Guest crates sit outside the workspace, so
   `cargo test --workspace` does not run their tests, and `just build-contracts` only builds them. Three
   options: add `cargo test` per guest to `build-contracts`; add a new `just` recipe; or move the
   assertions into `altcanton-execution`'s fixture tests, which already know each guest's registered
   module name. The third needs no new runner and puts the literal next to the registry key it must
   match, which is the pair §4.1 says nothing else checks.
3. **Whether `probes` converts.** §5.2 says it should, because its deliberate faults are in the
   dispatch table rather than the trait impls. The plan confirms that against
   `adversarial-guests/README.md` and decides whether one hand-written impl should stay, to keep §8's
   third test honest with a real example rather than a fixture.
4. **The order of work.** `altcanton-contract` first, then the guests, then the fixtures, then the docs.
   The workspace stays green throughout, because the traits do not change and hand-written impls stay
   legal — unlike sub-project 2, which could not.
5. **Whether §10.1 goes to the pilot before the plan is written.** It changes the author-facing surface
   and the dependency set, so a plan written against `macro_rules!` would be wasted if the pilot picks
   the proc macro.
