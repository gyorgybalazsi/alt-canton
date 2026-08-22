# Writing smart contracts for alt-canton (the contract language)

> **Keep this current.** This document describes the contract-author surface defined by the
> `altcanton-contract` crate (`crates/altcanton-contract/src/lib.rs`), plus the payload/identity rules
> enforced by `altcanton-model` (`crates/altcanton-model/src/fieldmap.rs`, `src/ids.rs`) and
> `altcanton-store` (`crates/altcanton-store/src/commit.rs`). Whenever the `Template`, `Choice`, or
> `Ledger` traits, the typed helpers (`create`/`fetch`/`exercise`), the guest plumbing pattern, the
> payload lowering/shape rules, or contract-id derivation change, update this doc to match. It is the
> reference contract authors read.

## What "the language" is

alt-canton smart contracts are **plain Rust**, compiled to a **WebAssembly component**, written against a
small trait vocabulary from the `altcanton-contract` crate. There is no bespoke language and no new
syntax — the traits *are* the language, deliberately shaped like **Daml's model layer**: you write
templates and choices, and never touch the WASM/WIT plumbing underneath.

A contract author's code depends only on `altcanton-contract` (pure `serde`, no WASM). It is therefore
**unit-testable natively** against a mock ledger — no Wasmtime, no Neo4j (see [Testing](#testing)).

## The three concepts

Everything is expressed with three traits.

### `Template` — a contract's data + its party rules

```rust
pub trait Template: Serialize + DeserializeOwned {
    const MODULE: &'static str;                // derived by #[template] from module!, e.g. "iou"
    const NAME: &'static str;                  // derived by #[template] from the type, e.g. "Iou"
    fn signatories(&self) -> Vec<Party>;       // must authorize creation & consumption
    fn observers(&self) -> Vec<Party> { vec![] }   // may see it (default: none)
    fn precond(&self) -> Result<(), String> { Ok(()) }  // must hold on create, else rejected
}
```

A template is a serializable struct (the contract's fields) plus **pure functions** over those fields.
`signatories`/`observers`/`precond` receive no `Ledger` — they cannot cause effects, so "who is a
signatory" is a deterministic function of the data. This is the authorization metadata Layer 1 trusts.
`Party` is a type alias for `String`.

### `Choice` — an action on a contract

```rust
pub trait Choice: Serialize + DeserializeOwned {
    type Tpl: Template;                        // the template this choice lives on
    const NAME: &'static str;                  // derived by #[choice] from the type, e.g. "Increment"
    const CONSUMING: bool;                      // does exercising it archive the contract?
    fn controllers(&self, tpl: &Self::Tpl) -> Vec<Party>;       // who may exercise it
    fn choice_observers(&self, _tpl: &Self::Tpl) -> Vec<Party> { vec![] }
    fn exercise(self, ledger: &dyn Ledger, tpl: Self::Tpl) -> Result<Vec<u8>, String>;  // the body
}
```

The choice's *arguments are its fields* (the `Choice` struct is the argument). `controllers` is a pure
function. `exercise` is the body — it composes ledger effects and returns the (serialized) choice result.

### `Ledger` — the capability a body uses to act

```rust
pub trait Ledger {
    fn create(&self, module: &str, name: &str, args: &[u8]) -> String;    // -> new contract id
    fn fetch(&self, cid: &str) -> Result<Vec<u8>, String>;                // read a contract
    fn exercise(&self, cid: &str, choice: &str, arg: &[u8]) -> Result<Vec<u8>, String>;
    fn log(&self, msg: &str);
}
```

A choice body only gets a `&dyn Ledger`. That is the **sole** way it can affect the world — it cannot
write to a database directly. Use the typed wrappers rather than raw bytes:

```rust
pub fn create<T: Template>(l: &dyn Ledger, tpl: &T) -> String;            // by value
pub fn fetch<T: Template>(l: &dyn Ledger, cid: &str) -> Result<T, String>;
pub fn exercise<C: Choice>(l: &dyn Ledger, cid: &str, arg: &C) -> Result<Vec<u8>, String>;
```

## A complete contract

`Counter` (`example-contracts/counter/src/lib.rs`):

```rust
altcanton_contract::module!("counter");           // once, at the crate root

#[derive(Serialize, Deserialize)]
pub struct Counter { pub owner: String, pub count: i64 }

#[altcanton_contract::template]
impl Template for Counter {
    fn signatories(&self) -> Vec<String> { vec![self.owner.clone()] }
    fn precond(&self) -> Result<(), String> {
        if self.count < 0 { Err("count must be >= 0".into()) } else { Ok(()) }
    }
}

#[derive(Serialize, Deserialize)]
pub struct Increment;                            // no arguments
#[altcanton_contract::choice]
impl Choice for Increment {
    type Tpl = Counter;
    const CONSUMING: bool = true;                // archive the old Counter…
    fn controllers(&self, t: &Counter) -> Vec<String> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Counter) -> Result<Vec<u8>, String> {
        let next = Counter { owner: t.owner, count: t.count + 1 };
        Ok(ac::create(l, &next).into_bytes())    // …and create the successor
    }
}
```

## Value-dependent logic: reading the ledger mid-body

The reason to run contract code (vs. accept a pre-built transaction) is that a body can **read ledger
state and branch on it**. `Iou::FetchAndFlag` (`example-contracts/iou/src/lib.rs`):

```rust
#[derive(Serialize, Deserialize)]
pub struct FetchAndFlag { pub other: String }    // another Iou's contract id
#[altcanton_contract::choice]
impl Choice for FetchAndFlag {
    type Tpl = Iou;
    const CONSUMING: bool = false;
    fn controllers(&self, t: &Iou) -> Vec<String> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, me: Iou) -> Result<Vec<u8>, String> {
        let other: Iou = ac::fetch(l, &self.other)?;             // read another contract
        let amount = if other.amount > me.amount { 999 } else { 0 };   // branch on what we read
        Ok(ac::create(l, &Iou { owner: me.owner, amount }).into_bytes())
    }
}
```

Same code, same choice, but the resulting transaction differs based on a value read at execution time —
that is value-dependent bind.

## Semantics (the "Update monad", made imperative)

A body is straight-line imperative Rust calling `ledger` methods; the composition has the properties of
Daml's `Update` monad:

- **Bind** — one operation's result feeds the next (`let cid = ac::create(...); ac::exercise(l, &cid, ...)`;
  `let x = ac::fetch::<T>(l, cid)?; if x.field { … }`).
- **Nesting** — a body calling `exercise` on another contract produces a nested sub-transaction; the host
  assembles the full consequence tree.
- **All-or-nothing** — return `Err(String)` (or propagate one with `?`) and the *entire* transaction is
  discarded. No partial effects.
- **Consuming vs. not** — `CONSUMING = true` archives the target when exercised; `false` leaves it active.
- **Describe, don't mutate** — `create`/`exercise`/`fetch` *record* effects into a transaction the host is
  building; the body never writes to storage. The host hands the finished transaction to Layer 1 to
  validate and commit.

## Authorization model

Party roles are computed by the (pure) template/choice functions and recorded on the transaction; Layer 1
trusts them and checks authorization against them:

- **Create** requires the new contract's `signatories`.
- **Exercise**/**Fetch** requires the choice's `controllers` (the acting parties).
- A submitted command carries its **submitters** (requesters); an action is well-authorized iff its
  required authorizers are in scope (requesters at the root, plus each ancestor exercise's target
  signatories ∪ actors as you descend).

`observers`/`choice_observers` widen disclosure (who can see an action) without granting authority.

## The guest crate (fixed plumbing you do *not* hand-tune)

A guest is a `cdylib` crate compiled with `cargo component`. It holds the generated `bindings` module
(from the shared WIT at `crates/altcanton-execution/wit/contract.wit`) and one `guest!` invocation,
which derives the seven dispatch exports from your types:

```rust
altcanton_contract::guest! {
    templates: [Counter],
    choices:   [Increment, IncrementOther, Recur],
}
```

`templates` lists every template the package defines, including ones with no choices. `choices` needs
no template annotation, because `Choice::Tpl` carries the pairing. Listing every template is enforced,
not asked for: a choice whose `Choice::Tpl` is absent from the list fails to compile with `the trait
bound '_: ListedIn<AltcantonGuest>' is not satisfied`, which names the type to add.

The macro reserves three item names in your crate: `HostLedger`, `Component` and `AltcantonGuest`.
If you already define any of them, you get a duplicate-definition error.

### Every export can report a fault

All seven exports carry an error channel. The four party-list exports return
`result<list<string>, string>`, `consuming` returns `result<bool, string>`, and `precond` and
`exercise-choice` return `result<_, string>` as they always did.

The generated table uses that channel on its fall-throughs. A per-template export answers
`unknown template`, and a per-choice export answers `no choice <name>`. The dispatch helpers use it
too: an argument that does not decode now reports the decode fault rather than answering an empty
party list.

**The host names the code ref, and a guest message names only the cause.** The host wraps every guest
error with the export it called and the code ref it called on, so a guest that repeated the code ref
would double it. Write a hand-written table the same way:

```
Consuming on counter#Counter failed: no choice Ghost
Controllers on counter#Counter failed: missing field `other` at line 1 column 17
Precondition on counter#Nope failed: unknown template
```

The host turns a guest error into a rejection, not a trap. A guest that cannot answer makes a
deterministic error that the author owns, which is how a failed precondition is already treated.

One case stays ambiguous from inside the guest. A per-choice export keys on a triple, so an unknown
template and an unknown choice reach the same fall-through and both answer `no choice <name>`. The
host's code ref prefix is what separates them.

**A nested exercise composes one prefix per level.** The host returns an inner rejection to the guest
as a plain string, the guest propagates it, and the outer exercise wraps it again. So the message
reads as the call chain, with the innermost cause last:

```
Exercise on counter#Counter failed: Consuming on disclosure#Shared failed: no choice Increment
```

The depth is bounded by `MAX_DEPTH`.

Five guards reject a table that cannot dispatch.

- **Listing a template from another package** is a compile error. Guard 1 compares every listed
  template's `MODULE` against this crate's `module!` declaration, so the rule holds wherever the
  offending entry sits in the list.
- **A choice whose template has no row in `templates:`** is one too, by guard 1b.
- **A second template with the same `MODULE` and `NAME`** as one already listed, by guard 2, and **a
  second choice with the same template and `NAME`**, by guard 3.

Four of those are `const`-evaluated assertions, and the fifth is the `ListedIn` trait bound described
above. Each message names the offending type. A dispatch table written by hand gets none of that,
which is why `adversarial-guests/` writes one on purpose.

Two more rejections cover the invocation form itself. An empty `templates:` list is a compile error,
because a package with no template exports nothing a host can reach. A missing `choices:` list is one
too: write `choices: []` to say this package declares none, so a forgotten list cannot pass as a
deliberate one.

**Every rejection `guest!` makes is a test** — the five guards, the two `compile_error!` arms, and
the missing `module!` declaration. `crates/altcanton-contract/tests/ui/` holds one program per case,
beside the exact error it must produce, and several rejections need more than one case to pin.
`tests/compile_fail.rs` runs them through `trybuild`. Removing a rejection makes its program compile, and the suite goes red.
Every case was confirmed to fail that way, one rejection at a time, and each removal turns exactly its
own case red.

### Declaring the module, once

A package declares its module name once, at its crate root:

```rust
altcanton_contract::module!("counter");
```

`guest!` reads that declaration too, for guard 1, so **every crate invoking `guest!` declares it** —
including a component crate whose templates all come from a library crate.

`#[altcanton_contract::template]` then derives `Template::MODULE` from that declaration, and
`Template::NAME` from the type's own name. `#[altcanton_contract::choice]` derives `Choice::NAME` the
same way. So a name cannot disagree with the type it names, and a rename propagates.

**Invoke `module!` at the crate root, not inside a module.** The derived `MODULE` reads
`crate::__ALTCANTON_MODULE`, so a nested declaration is not found:

```
error[E0425]: cannot find value `__ALTCANTON_MODULE` in the crate root
```

That error means one of two things. Either you have not declared the module yet, or you declared it
inside a module. One crate carries one module name, which is the point: every template in a package
shares it.

Both attributes take the trait impl you would write anyway, so `impl Template for Counter` stays in
your source and rustfmt still formats the body. Neither derives `type Tpl` or `const CONSUMING`,
because both are your decisions. Writing `const NAME` or `const MODULE` by hand under an attribute is
an error that says so, because two sources for one name is the defect these attributes remove.

A hand-written `impl Template` with its own constants stays legal, and `guest!` accepts it. The
attributes are the recommended surface, not the only one.

Each guest also carries one test that pins the code refs the host registers. `just test-contracts`
runs them, because the guests sit outside the workspace and `cargo test --workspace` does not reach
them.

`Cargo.toml` for a guest is standalone (excluded from the workspace), with `crate-type = ["cdylib"]`, an
`altcanton-contract` path dependency, `wit-bindgen-rt`, `serde`/`serde_json`, and a
`[package.metadata.component]` block pointing at the shared WIT.

Adversarial fixtures live in `adversarial-guests/` and hand-write their dispatch table on purpose.

## Importing another package

A contract can create another package's template, and it can exercise another package's choice. Both
directions work by naming that package's Rust types. The host already routes every export call by the
code ref it receives, so neither direction needs a host change.

### The imported package needs two crates

A package that other packages import keeps its templates in a **plain library crate**. A thin
component crate lists them and defines nothing.

```rust
// example-contracts/token-lib/src/lib.rs — the library crate
altcanton_contract::module!("token");

#[derive(Serialize, Deserialize)]
pub struct Token { pub issuer: String, pub owner: String, pub amount: i64 }
#[altcanton_contract::template]
impl Template for Token { /* … */ }
```

```rust
// example-contracts/token/src/lib.rs — the component crate
use token_lib::{Token, Transfer};

altcanton_contract::module!("token");   // guard 1 reads this; see below
altcanton_contract::guest! { templates: [Token], choices: [Transfer] }
```

**A component crate declares `module!` even when it defines no template.** Guard 1 compares every
listed template's `MODULE` against that declaration, so a crate cannot serve a package it does not
name. Without the declaration you get `cannot find value '__ALTCANTON_MODULE' in the crate root`,
the same error a misplaced `module!` already gives.

`module!` places the constant at the **library** crate's root, and `#[template]` reads it there. So
`Token::MODULE` is `"token"` whichever crate imports the type, which is exactly what an import needs.

**Note who signs the token.** The issuer is the signatory and the owner is an observer. If the owner
signed it, a transfer would create a contract signed by the *recipient*, and the recipient authorizes
nothing at that point in the tree — Layer 1 rejects it with
`create signatories: PartyId("bob") not authorized`. With the issuer signing, a transfer changes an
observer and leaves the signatory alone, and the issuer is in scope because it signs the token being
consumed. Daml reaches the same place through propose-and-accept when the holder must sign.

`crates/altcanton-execution/tests/cross_package.rs` runs `validate` on both directions, so a tree that
routes correctly but could never commit fails the suite.

**The templates cannot stay in the component crate.** A guest can declare
`crate-type = ["cdylib", "rlib"]`, and `cargo component` does produce both artifacts. A second guest
depending on that rlib then fails at link with fourteen duplicate symbols. The rlib carries the first
package's `export!` symbols, and the second package exports the same WIT names.

**Two components can carry divergent copies of the library.** Each compiles its own, so a package
whose components are built at different times can have `market.wasm` serializing a `Token` its own
copy defines while `token.wasm` decodes it with an older one. Adding a field and rebuilding only the
importer is silent: serde ignores unknown fields, and the `token` component then computes signatories
from a stale shape. `just build-contracts` rebuilds everything in one pass, so the in-repo workflow is
safe; a real deployment shipping independently released packages is not. Issue #41 carries it.

**Nothing checks that the component lists every template the library defines.** Add a `Bond` to
`token-lib` and forget it in `token`'s `guest!`, and everything compiles: `just test-contracts` and
`just lint` both stay green. The first command built from `create_args(&Bond { .. }, CodeRef::new)`
then fails at runtime with `Precondition on token#Bond failed: unknown template`, which blames the
template rather than the missing list entry. The split is what makes it forgettable — when the templates and the
`guest!` invocation shared a file, the omission was visible in one diff. Issue #39 carries it.
**Edit the two crates together.**

### The importing package

It depends on the library crate and uses the types directly:

```rust
use token_lib::{Token, Transfer};

// the create direction
Ok(ac::create(l, &Token { issuer: t.seller.clone(), owner: t.seller, amount: self.amount })
    .into_bytes())

// the exercise direction
ac::exercise::<Transfer>(l, &self.token, &Transfer { to: self.to })
```

`ac::create` passes `Token::MODULE`, so the host routes the precondition and signatory calls to the
`token` component rather than to this one. `ac::exercise` passes only a contract id and
`Transfer::NAME`; the host resolves that id to its own code ref and routes by that.

`example-contracts/market` is this shape, and
`crates/altcanton-execution/tests/cross_package.rs` asserts both directions of the resulting tree.

### A package lists what it defines

`market`'s `guest!` lists `Listing`, `Mint` and `Resell`. `Token` and `Transfer` never appear there.
The host asks each component about its own templates alone.

### A crate that declares a different package cannot define a choice on your template

Three guards close that, and a ui case pins each:

- Leave the foreign template out of `templates:`, and guard 4 rejects the choice with
  `the trait bound 'Token: ListedIn<AltcantonGuest>' is not satisfied`.
- List it instead, and guard 1 rejects the template with
  `guest!: Token belongs to a different package than this crate's module!() declares`.
- Hand-write `impl ListedIn<AltcantonGuest> for Token {}` to satisfy guard 4 without listing
  anything, and guard 1b rejects the choice with
  `guest!: Steal's template is not listed in templates:, so this package would answer for its
  choices and not for the template itself`.

The third is there because `ListedIn` takes a type parameter, which is what makes the cross-package
pattern legal and also makes the impl writable by hand.

**Writing that impl by hand voids guard 4.** A twin type whose marker you hand-write satisfies the
bound, and guard 1b passes because the twin's *key* is listed, so the component answers the
per-template exports as one type and the per-choice exports as the other. No guard can close that:
type identity needs a trait bound, and the trait must be implementable in your crate for the
cross-package pattern to work at all. The guards catch mistakes; they cannot catch an author
subverting their own dispatch table. Issue #38 carries it. The bare `Listed` it replaced was not
writable — `impl Listed for Token` needed a local `Token`, and the orphan rule rejected the rest.
Guard 1b reads `choices:` and asks whether each choice's template has a row in `templates:`, so it
does not depend on the marker at all. **It catches the same-package case too**: hand-write the marker
for one of your own templates and leave it out of `templates:`, and the component would answer for
that template's choices while having no row for the template itself.

**A crate that declares the *same* package is a different matter, and the guards do not stop it.**
`module!` is self-declared. A crate writing `altcanton_contract::module!("token")` is part of package
`token` as far as the compiler is concerned, so it may list `token`'s templates and define its own
choices on them:

```rust
altcanton_contract::module!("token");        // this crate defines no template
use token_lib::{Token, Transfer};

#[altcanton_contract::choice]
impl Choice for Steal { type Tpl = Token; /* … */ }   // compiles

altcanton_contract::guest! { templates: [Token], choices: [Transfer, Steal] }
```

Guard 1 passes, because `Token::MODULE` equals what this crate declares. Guard 1b passes for the same
reason. Guard 4 passes, because `Token` is listed. Measured on 2026-08-22.

**So the guards enforce consistency within a declaration, not authority over a package name.** They
keep one `guest!` invocation coherent. They cannot tell you whether a crate is entitled to call
itself `token`, and neither can the host: the registry maps a module name to whichever component an
operator points it at. Package identity is a deployment fact, not a compile-time one. Issue #38
carries it.

Within one package this is the ordinary shape and not an attack: `token`'s own component lists
`token-lib`'s templates and could reasonably add a choice. The rule that a choice lives with its
template, as in Daml, is a convention here rather than something the compiler enforces.

### A client builds commands from the same types

The library crate is also what a **submitter** imports. `altcanton-contract` gives a client two
helpers, so it never writes a code ref beside an untyped `serde_json::Value`.

**A client crate depends on three of this workspace's crates to build a typed command**, plus the
package's library crate: `altcanton-contract` for the helpers, `altcanton-model` for `CodeRef`, and
`altcanton-execution` for `Command`. That is one more than the untyped form needs, and it is the
cost of the helpers living in the authoring crate rather than beside `Command`.

**The Layer 3 demo does exactly this, and it is the first thing most readers run.**
`crates/altcanton-participant/examples/demo_layer3.rs` builds all five of its commands from
`disclosure-lib`'s types, and registers the component under `Shared::MODULE` rather than a literal.
No package, template or choice name is written by hand anywhere in it. That is why the `disclosure`
package is split into a library crate and a component: a submitter can only name a type that lives
in a plain library crate.

**The types are checked; the compiled component is not.** The demo runs against a committed
`.wasm`, and nothing verifies that artifact was built from the `disclosure-lib` in your tree. Issue
#47 carries it. Run `just build-contracts` after editing a library crate.

```rust
use altcanton_contract::{create_args, exercise_args};
use altcanton_execution::interp::Command;
use altcanton_model::CodeRef;
use token_lib::{Token, Transfer};

let (code_ref, args) =
    create_args(&Token { issuer: "acme".into(), owner: "alice".into(), amount: 3 }, CodeRef::new)?;
let create = Command::Create { code_ref, args };

let (choice, arg) = exercise_args(&Transfer { to: "bob".into() })?;
let exercise = Command::Exercise { target: "2#0".into(), choice: choice.into(), arg };
```

**`create_args` takes the constructor, and the client passes `CodeRef::new`.** It cannot build a
`CodeRef` itself. A `CodeRef` lives in `altcanton-model`, and `altcanton-contract` does not depend
on that crate; taking the dependency would make every guest compile the model crate, `sha2`
included, into wasm. So the helper stays in the authoring crate and the host needs no change, which
is the shape the dispatch-codegen spec's §14 item 5 asked for.

**Taking the constructor is also what puts the module and the name in the right order.** The
obvious alternative hands the client two `&'static str` to order itself, and
`CodeRef::new(name, module)` compiles. The command then fails as `ExErr::MissingModule`, which
reports a submitter's typo as a missing package.

**The pair moves to the parameter position rather than disappearing.** A client passing
`|m, n| CodeRef::new(n, m)`, or a local helper whose parameters run the other way, still reaches
that failure. What is gone is the transposition: `create_args(&token, CodeRef::new)` gives the
client no two same-typed values to put in the wrong order. Write the call that way.

**Returning a pair costs one hazard, and it applies to both helpers.** An atomic constructor that
returned the whole `Command` could not be mis-assembled. A client with two templates in scope can
pair one template's code ref with the other's arguments, and a client with two choices in scope can
pair one
choice's name with the other's argument. Measured, both blame the defining package for the
submitter's mistake: `Precondition on token#Token failed: missing field 'issuer'` and
`Controllers on token#Token failed: missing field 'to'`.

**Two structurally compatible payloads make it silent.** The command then creates a contract with
another template's values, or runs a choice against another choice's argument, and nothing errors.
That is the tail issue #40 describes, reached by a different route.

**Destructure and use field-init shorthand**, as the sample above does, and crossing a pair takes a
deliberate rename rather than a transposition. Issue #44 carries both halves, and says why widening
the constructor to close the create half would re-open issue #42's.

§14 names only `create_args`. `exercise_args` is its counterpart, because a choice name written as a
string carries the hazard a code ref written as a string did.

Both return `Result`, because a template is an arbitrary author type and JSON cannot carry every
Rust value. They return the error rather than panicking, because a client writing the untyped pair
calls `serde_json::to_value` itself and handles that `Result`. A helper that panicked would leave
the client no recourse.

**Serialization fails less often than you would expect, and that is the sharp edge.** Measured
against `serde_json` 1: an out-of-range `i128` errors, but a non-finite `f64` becomes `null` and an
integer map key becomes a string, both silently. So `create_args` returns `Ok` for a template
holding `f64::NAN`, and the null reaches the *defining* package's `precond`, which fails to decode it
and reports as though the contract author were at fault. That coercion predates the helpers and
applies equally to the untyped form. Issue #36 carries it.

`create_args` reads `T::MODULE` and `T::NAME` from the template type and hands them to the
constructor in that order. `exercise_args` reads the choice's `NAME` from the choice type, and never
names its template: the host resolves the target's own code ref and routes by that.

**That removes the code-ref typo hazard, not the wrong-target one.** `exercise_args` drops `C::Tpl`,
so nothing checks that `target` holds a contract the choice belongs to. Today a mismatch fails
loudly — `no choice Transfer` — because no other package declares that name. Once two packages each
declare a choice with the same `NAME` and structurally compatible arguments, the same call would run
the *other* package's choice with the argument decoded as its type. Name a choice for what it does
to its own template, and the collision stays unlikely. Issue #40 carries it.

Writing both halves by hand is the hazard the guests carried before `guest!` derived their dispatch.
A typo in either half compiles.

`Command`'s variants stay public, so the untyped form is still there for a client that has only
strings — one reading a code ref off the wire, for instance.

### When a package does not need the split

A package nothing names from outside keeps its templates and its `guest!` in one crate. `counter`,
`iou` and `probes` all do, and they stay that way.

**Two things can need the split, not one.** Another package naming your types is the obvious one —
that is `token`, which `market` imports. **A client naming them is the other**, and it is easy to
miss: `disclosure` is imported by no package at all, and it is split because the Layer 3 demo
submits commands built from its types. If a submitter is going to use `create_args` against your
package, it needs a library crate for the same reason an importing package does.

Split when either is true, and not before.

## The boundary: a typed ABI carrying an opaque payload

The guest and the host meet at the WIT world. That interface is **typed by decision**, and the payload
inside it is **untyped by deferral**. These are two separate choices, recorded as divergences 1 and 3 in
`docs/design/2026-07-11-wasm-boundary-vs-polyglot-canton.md`. Do not read either one as implying the other.

**The ABI is typed.** alt-canton uses the WebAssembly Component Model, so
`crates/altcanton-execution/wit/contract.wit` declares every function the host and guest exchange. It
declares the data too, where the data is not a payload: a code ref crosses as a `record code-ref` with a
`module` and a `name`, not as one `#`-joined string. So the payload is the only opaque thing left
crossing the boundary. That strengthens this decision rather than reopening it, and it adds no payload
read path. The
toolchain generates both sides and checks them against that declaration. The host cannot call
`signatories` with the wrong arity. `precond` reports failure through `result<_, string>` rather than
through a sentinel return value, and `consuming` returns a real `bool`. Nobody writes marshalling code by
hand.

This diverges from Digital Asset's Wasm work, which passes `(ptr, len)` pairs, exports `alloc`/`dealloc`
from the guest, and dispatches on a function-name convention. DA does that because Chicory, their JVM
runtime, offers no Component Model. Their whitepaper lists a WIT-like ABI description as future work.
alt-canton runs Wasmtime, which does support the Component Model, so we start where DA wants to end up.

**The payload is opaque.** A template's fields and a choice's arguments cross the boundary as JSON bytes
inside `list<u8>`. The WIT declares that a payload is a byte list. It does not declare the payload's
schema. So `list<u8>` is not the boundary being untyped. It is one declared WIT type, and it carries a
payload whose schema alt-canton has not declared yet.

**The canonical-encoding half of that divergence has since closed.**
`docs/superpowers/specs/2026-07-12-altcanton-layer2-payload-identity-conformance-design.md` chose the
**sorted field map** as the canonical byte form, explicitly not canonical JSON. Contract ids hash that form
(see [Contract identity](#contract-identity)). Layer 3 carries the same field map on the wire
(`crates/altcanton-proto/proto/transaction.proto`). Read divergence 3 in the older design doc as history,
not as current status.

**JSON lives in the shared domain type, not only in Layer 2.** `altcanton-model::transaction` declares
`Create.arguments` and `Exercise.argument` as `serde_json::Value`. `Transaction` crosses every layer, so ten
of the eleven workspace crates declare a `serde_json` dependency. The guest serializes with `serde_json`, and
`altcanton-execution` carries `serde_json::Value` through its builder, interpreter, and reader. The host
lowers that JSON to a field map with `altcanton-model::fieldmap::lower` when it records a create.

**Few places read inside a payload, though.** Layer 1 reads none of them. Every `serde_json` reference in
`altcanton-validation` sits behind `#[cfg(test)]`, so consistency, authorization, and projection carry
payloads without inspecting them. Interpretation lives in five named functions plus one read path:

- `fieldmap::lower` and `fieldmap::to_json` (`crates/altcanton-model/src/fieldmap.rs`);
- `args_to_proto` and `proto_to_args` (`crates/altcanton-proto/src/codec.rs:71,78`);
- `write_props` (`crates/altcanton-view/src/pipeline.rs:328`);
- the read reconstruction behind `crates/altcanton-store/src/reads.rs:120`.

Everywhere else a payload rides opaquely. Replacing JSON is therefore a wide but shallow change. You
substitute the type in two struct fields, then fix those conversion points. The change does not disturb
validation, authorization, projection, or the transaction tree.

**Two costs accrue while the decision waits.** First, the exact-JSON round-trip stays load-bearing. The
guest reads a contract's arguments back as JSON, so every read path must reconstruct byte-identical JSON.
The 2026-07-12 design names that requirement load-bearing. It is also why an absent leaf stays ambiguous
between `Optional::None` and an empty collection, which that design carries as Open Point #4. Second,
the conversion chain lengthens. Layer 3 already runs JSON → field map → protobuf → field map → JSON.
Each further layer that carries payloads adds another inversion to keep correct.

**A new payload read path is the trigger to act, not accumulated coupling.** The coupling stays shallow on
its own, so deferring the encoding decision stays cheap. A new read path is different: it inherits the
round-trip obligation and Open Point #4. So if a later sub-project adds one, settle the encoding before that
sub-project rather than after it.

**What this means for an author.** `encode` and `decode` in `crates/altcanton-contract/src/lib.rs` are the
only two author-facing functions that know the JSON convention. Everything above them is typed Rust.
`Choice::Tpl` binds a choice to its template at compile time, and `run_choice::<C>` uses that binding to
decode both payloads into the right types. If the boundary encoding changes, `encode` and `decode` change,
and the `Template`, `Choice`, and `Ledger` traits stay as they are. The change would also reach
`altcanton-execution`, which is not author-facing.

## Build & run

```sh
just build-contracts      # cargo component build --release → wasm32-wasip1, copies fixtures
just demo-layer2-up    # start Neo4j, build guests, run the Layer 2 demo end-to-end
```

The demo (`crates/altcanton-execution/examples/demo.rs`) registers guests with the interpreter, runs
create/exercise commands, and commits to Neo4j. See `docs/demo-cypher.md` for queries to explore the
resulting graph.

## Testing

Because a body depends only on `&dyn Ledger`, test it natively with a mock — no WASM, no database:

```rust
#[derive(Default)] struct MockLedger { created: RefCell<Vec<(String, String, Vec<u8>)>> }
impl Ledger for MockLedger {
    fn create(&self, module: &str, name: &str, args: &[u8]) -> String {
        let mut c = self.created.borrow_mut();
        c.push((module.into(), name.into(), args.to_vec()));
        format!("local:{}", c.len() - 1)
    }
    fn fetch(&self, _: &str) -> Result<Vec<u8>, String> { Err("no fetch".into()) }
    fn exercise(&self, _: &str, _: &str, _: &[u8]) -> Result<Vec<u8>, String> { Err("no exercise".into()) }
    fn log(&self, _: &str) {}
}

#[test]
fn bump_increments() {
    let l = MockLedger::default();
    let ca = ac::encode(&Counter { owner: "alice".into(), count: 4 });
    let out = ac::run_choice::<Increment>(&l, &ca, &ac::encode(&Increment)).unwrap();
    assert_eq!(out, b"local:0");
    let made: Counter = serde_json::from_slice(&l.created.borrow()[0].1).unwrap();
    assert_eq!(made.count, 5);
}
```

This is the same `run_choice::<C>` the WASM host calls, so a green native test exercises the identical
logic that runs in the sandbox. Run with `cargo test -p altcanton-contract` (or your guest's crate).

## Payload rules

A template's fields (and a choice's arguments) are subject to rules from two different sources: some are
enforced by the host at commit, others are conventions the author must follow by hand because nothing
currently checks them.

**Enforced — violating these makes the commit fail:**

- **No floats.** A JSON float, or an integer outside the `i64` range (e.g. a `u64` above `i64::MAX`), is
  rejected by `altcanton-model::fieldmap::lower` (`LoweringError::Float` / `LoweringError::OversizedInt`).
  Amounts must be an `i64` (scaled integer, e.g. cents) or a decimal-**string** (`"12.50"`) — the counter
  (`n: i64`) and IOU (`amount: i64`) examples already follow this.
- **Reserved top-level names.** A top-level *create* field must not be named `contract_id`,
  `template_module`, `template_name`, `offset`, `tmp_offset`, or `tmp_idx` — these collide with the `Created` node's
  structural properties and the commit rejects it (`crates/altcanton-store/src/commit.rs`). Choice
  arguments don't need this guard: they're stored under an `arg.` prefix, which can't collide with an
  `Exercised` node's structural properties.
- **A template's `signatories` and a choice's `controllers` must return at least one party.** An empty
  result rejects the transaction, naming the export and the code ref. A contract nobody witnesses
  would vanish from every participant's projection. It therefore cannot be created. `observers` and
  `choice_observers` may return nothing.

**Author conventions — not currently validated by the host.** Violating these doesn't raise an error; it
silently produces ambiguous or incorrect storage (e.g. a broken round-trip), so treat them as required:

- **Shape is records, lists, scalars, and optionals only.** Nested structs become dotted paths
  (`meta.ref`); a list of scalars becomes one array-valued property; a list of records becomes indexed
  paths (`items.0.sku`); `None`/`null` is simply omitted. Dynamic-key maps (`HashMap<String, _>`) are not
  rejected — `lower` cannot distinguish a map from a struct once both are serialized to JSON — but using
  one defeats the "field names are statically known from the type" assumption the rest of this scheme
  relies on, so don't.
- **No dots in field names.** A field literally named `foo.bar` is *not* rejected — it lowers silently to
  a leaf keyed `"foo.bar"`, which aliases with the dotted-path encoding of a nested record `{"foo":
  {"bar": ...}}` and breaks round-trip reconstruction (`fieldmap::to_json`). Avoid dots in field names.

Payloads are stored as **native Neo4j properties** (not a JSON blob) — see `docs/demo-cypher.md` for the
graph schema and query examples.

## Contract identity

A contract's id is no longer an offset/index pair — it is a **content-addressed, authenticated** SHA-256
hash (`derive_contract_id` in `crates/altcanton-model/src/ids.rs`), hex-rendered as a 64-char lowercase
string. It's derived from a fixed domain-separation tag (`altcanton-cid-v1`, hashed first, so contract ids
can never collide with a hash computed for another purpose), the transaction's `seed`, the create's index
within the transaction, the code ref's `module` and `name` as two length-prefixed fields, the canonical
byte encoding of the field map (`canonical_bytes`),
and the sorted signatory and observer sets — so two creates with identical data still get distinct ids
(different `create_index`), and the id can't be forged without reproducing all of its inputs.

## Current limitations (host/tooling gaps, not language gaps)

- **The ABI does not declare the payload schema.** Payloads cross the WIT boundary as JSON bytes, even
  though the canonical form and the Layer 3 wire format are both the field map. Deferring this stays cheap,
  because only a handful of functions read inside a payload. The trigger to act is a **new payload read
  path**, which would inherit the exact-JSON round-trip obligation. See
  [the boundary section](#the-boundary-a-typed-abi-carrying-an-opaque-payload).
- **One package per component** by convention: every template a guest lists declares the same `MODULE`,
  and the host registers one component under that module name. `guest!` rejects a listed template from
  another module, so the convention is enforced inside an invocation. The templates themselves may live
  in another crate — see [importing another package](#importing-another-package) — but they still belong
  to one package.
- **A hand-written dispatch table is unguarded.** Inside a `guest!` invocation two templates can no
  longer share a `(MODULE, NAME)` key, and neither can two choices share a `(MODULE, NAME, choice)`
  key: `const` assertions reject both, naming the offending type. A choice's template must also be
  listed, checked by type identity rather than by name. A table written by hand gets none of that, which
  is why `adversarial-guests/` writes one on purpose. Nothing compares keys **across** components either.
- **No contract keys** (no key-based lookup / uniqueness). Excluded from the model at Layer 1.
- Determinism requires bodies to be pure functions of their inputs + ledger reads — no wall-clock,
  randomness, or I/O (the host links a deny-all WASI, so these aren't reachable anyway).

## Keeping this current

Update this document when any of these change:

- in `crates/altcanton-contract/src/lib.rs`: the `Template` / `Choice` / `Ledger` trait method sets or
  signatures; the typed helpers (`create` / `fetch` / `exercise`), the client helpers (`create_args`,
  `exercise_args`) or the dispatch helpers (`run_choice`, `tpl_signatories`, `choice_controllers`,
  `choice_observers_of`, `choice_consuming`, `tpl_observers`, `tpl_precond`, `encode`/`decode`); the
  `guest!` macro's invocation form, its reserved item names, and its guards (`str_eq`, `count_pair`,
  `count_triple`, `ListedIn`); the `module!` macro;
- in `crates/altcanton-contract/tests/ui/`: which rejection each case covers, or the stand-in
  `bindings` module the `guard*` cases share. A change to the WIT world changes that stand-in too;
- in `example-contracts/token-lib`, `token` and `market`: the cross-package authoring pattern this
  document teaches from, and `crates/altcanton-execution/tests/cross_package.rs`, which asserts it;
- in `example-contracts/disclosure-lib` and `disclosure`, or in
  `crates/altcanton-participant/examples/demo_layer3.rs`: this document asserts that the demo names
  no package, template or choice as a string, and teaches the split rule from that package. Fold the
  library crate back in, or put a literal back in the demo, and both claims here go stale;
- in `crates/altcanton-execution/src/interp.rs`: `Command`'s variants, which a client assembles from
  what `create_args` and `exercise_args` return;
- in `crates/altcanton-contract-macros/src/lib.rs`: the `#[template]` / `#[choice]` attributes,
  including which constants they derive and which errors they author;
- the guest crate structure (bindings + one `guest!` invocation), the WIT world
  (`crates/altcanton-execution/wit/contract.wit`), or the build/run recipes;
- in `crates/altcanton-execution/src/interp.rs`: how the host words a guest rejection, in
  `party_list_export`, `consuming_of`, `precond` or `run_choice_body`. The message convention is
  split between the host and the guest, so a change to either half belongs here;
- in `crates/altcanton-model/src/fieldmap.rs`: the payload number/shape rules (`lower`) or the native
  storage encoding (`canonical_bytes`, `to_json`);
- in `crates/altcanton-model/src/ids.rs`: the `derive_contract_id` inputs/algorithm;
- in `crates/altcanton-store/src/commit.rs`: the reserved top-level create-field names or the `arg.`
  choice-argument prefix;
- either boundary decision in `docs/design/2026-07-11-wasm-boundary-vs-polyglot-canton.md`: the typed ABI,
  or the deferred payload encoding;
- any of the "Current limitations" being lifted (e.g. codegen, keys).

Authoritative sources: the spec
`docs/superpowers/specs/2026-07-11-altcanton-layer2-execution-boundary-design.md`, the boundary design
`docs/design/2026-07-11-wasm-boundary-vs-polyglot-canton.md`, and the code above.
