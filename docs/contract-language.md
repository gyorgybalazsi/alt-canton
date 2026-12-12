# Writing smart contracts for alt-canton (the contract language)

> **Keep this current.** This document describes the contract-author surface defined by the
> `altcanton-contract` crate (`crates/altcanton-contract/src/lib.rs`), plus the payload/identity rules
> enforced by `altcanton-model` (`crates/altcanton-model/src/value.rs`, `src/arena.rs`, `src/ids.rs`) and
> `altcanton-store` (`crates/altcanton-store/src/commit.rs`). Whenever the `Template`, `Choice`, or
> `Ledger` traits, the `#[template]`/`#[choice]` attributes, the typed calls on `dyn Ledger`
(`l.create`/`l.fetch`/`l.exercise`/`l.archive`), `MockLedger`, the guest plumbing pattern, the
> payload shape rules, or contract-id derivation change, update this doc to match. It is the
> reference contract authors read.

## What "the language" is

alt-canton smart contracts are **plain Rust**, compiled to a **WebAssembly component**, written against a
small trait vocabulary from the `altcanton-contract` crate. There is no bespoke language and no new
syntax — the traits *are* the language, deliberately shaped like **Daml's model layer**: you write
templates and choices, and never touch the WASM/WIT plumbing underneath.

A contract author's code depends only on `altcanton-contract` (no serde, no JSON, no WASM). It is
therefore **unit-testable natively** against a mock ledger — no Wasmtime, no database (see
[Testing](#testing)).

## The three concepts

Everything is expressed with three traits.

### `Template` — a contract's data + its party rules

```rust
pub trait Template: PayloadRecord {
    const MODULE: &'static str;                // derived by #[template] from module!, e.g. "iou"
    const NAME: &'static str;                  // derived by #[template] from the type, e.g. "Iou"
    fn signatories(&self) -> Vec<Party>;       // must authorize creation & consumption
    fn observers(&self) -> Vec<Party> { vec![] }   // may see it (default: none)
    fn precond(&self) -> Update<()> { Ok(()) }  // must hold on create, else rejected
    fn agreement(&self) -> Option<String> { None }      // the contract's agreement text (default: none)
}
```

`Update<T>` is `Result<T, String>`: an `Err` rejects the whole transaction.

**Write a template as one attribute on its struct** (the contract boilerplate design, B4):

```rust
#[template(signatory(owner), observer(watcher), ensure(owner != watcher, "owner and watcher must differ"))]
pub struct Shared { pub owner: Party, pub watcher: Party, pub amount: Int }
```

The attribute derives `Payload` and writes the whole `impl Template`. Inside it a bare field name
reads that field, so `ensure(count >= 0, "…")` means `self.count >= 0`. **The rewrite is by name,
not by scope**: it knows no closure parameter or `let` binding, so a closure such as
`|n| n > 0` whose parameter shares a field's name, and a field named inside a format string
(`"{count}"`), do not compile. Both fail loudly; write `self.count` or move the rule into
`ensure(Self::method)`. Each argument is given once, except `ensure`, which may repeat.

- `signatory(..)` is **required** and names at least one field. A template without one is a
  compile error, because a contract nobody signs cannot be created.
- `observer(..)` is optional. Each argument of either is a field, or a path into a nested record
  such as `terms.issuer`, of type `Party`, `Vec<Party>`, `Option<Party>` or `BTreeSet<Party>`; the
  lists concatenate. A party list that needs computing, such as the parties of a list of records,
  belongs in the impl form.
- `ensure(cond)` or `ensure(cond, "message")` is the precondition. The message takes `format!`
  arguments. Without one it reads `precondition failed: <cond>`. `ensure(Self::method)` calls a
  method `fn(&self) -> Update<()>` for a rule that needs more than one expression.
- `agreement(expr)` is the agreement text; `expr` is anything with `to_string()`.

Leave `derive(Payload)` off: the attribute adds it, and a second one is refused with a message
that names the line to remove. **The impl form below stays legal**, for a template whose party
rules need code: write `#[derive(Payload)]` on the struct and `#[template]`, with no arguments, on
`impl Template for T`.

A template is a `#[derive(Payload)]` struct (the contract's fields) plus **pure functions** over those
fields. `signatories`/`observers`/`precond`/`agreement` receive no `Ledger` — they cannot cause effects, so "who is
a signatory" is a deterministic function of the data. This is the authorization metadata Layer 1 trusts.
`Party` is an alias for `PartyId`, a newtype over `String`, so a party field and a contract-id field are
different types.

**`agreement` is optional**, after Daml's `agreement` clause: it states in words what the
signatories agree to by creating the contract. A template that leaves it out answers `None`, which
is not the same as an empty text. The host evaluates it on every create, after `precond`, so a body
that panics aborts the create. Nothing records the text: it is a pure function of the contract's
argument, so it moves no contract id, adds no node property, and any participant holding the
contract recomputes it with `Interpreter::agreement(package, code_ref, args)`.

```rust
#[template(signatory(owner), agreement(format!("{} holds an IOU for {}", owner.0, amount)))]
pub struct Iou { pub owner: Party, pub amount: Int }
```

**A field's type is checked at compile time.** [Payload rules](#payload-rules) lists the kinds a
field may hold.

### `Choice` — an action on a contract

```rust
pub trait Choice: PayloadRecord {
    type Tpl: Template;                        // the template this choice lives on
    type Result: ToValue + FromValue;          // what the body returns, e.g. () or ContractId<T>
    const NAME: &'static str;                  // derived by #[choice] from the type, e.g. "Increment"
    const CONSUMING: bool;                      // does exercising it archive the contract?
    fn controllers(&self, tpl: &Self::Tpl) -> Vec<Party>;       // who may exercise it
    fn choice_observers(&self, _tpl: &Self::Tpl) -> Vec<Party> { vec![] }
    fn exercise(self, ledger: &dyn Ledger, tpl: Self::Tpl, self_id: ContractId<Self::Tpl>)
        -> Update<Self::Result>;                                            // the body
}
```

The choice's *arguments are its fields* (the `Choice` struct is the argument). `controllers` is a pure
function. `exercise` is the body — it composes ledger effects and returns a typed result.

**`self_id` is Daml's `self`**: the id of the contract the choice is exercised on, typed by the
choice's template. Only the body gets it; `controllers` and `choice_observers`, like Daml's
`controller` and `observer` expressions, do not. Under `#[choice]` a body that does not use it
leaves it out, and the macro adds it unnamed, so most bodies take three parameters. A
hand-written `impl Choice` writes all four. The host passes the target it resolved, so the id is
the same at every participant, for a stored contract and for one created earlier in the same
transaction. Daml's `archive self` is `l.archive(&self_id)`, which is how `ticket`'s `Transfer`
pays out, as Daml's does:

```rust
#[choice(nonconsuming, controller(owner))]
impl Choice for Transfer {
    fn exercise(self, l: &dyn Ledger, c: Cash, self_id: ContractId<Cash>) -> Update<ContractId<Cash>> {
        let paid = l.create(&Cash { owner: self.new_owner, ..c })?;
        l.archive(&self_id)?;
        Ok(paid)
    }
}
```

A **consuming** choice's contract is archived before its body runs, as Daml's default
(pre-consuming) choice's is, so a consuming body that fetches, exercises or archives `self_id` is
rejected. Each confirmer's consistency check refuses it; the submitter does not, so such a
transaction is ordered first and then rejected.

**`#[choice(..)]` fills in everything but the body** (B1 to B3):

```rust
#[derive(Payload)]
pub struct Reveal { pub to: Party }
#[choice(controller(owner), observer(self.to))]
impl Choice for Reveal {
    fn exercise(self, l: &dyn Ledger, p: Private) -> Update<ContractId<Revealed>> {
        l.create(&Revealed { owner: p.owner, amount: p.amount })
    }
}
```

- `type Tpl` comes from `exercise`'s third parameter, and `type Result` from its return type,
  written `Update<R>` or `Result<R, String>`. Any other spelling, such as an alias, is refused
  with the line to write instead; writing either item yourself still works.
- `CONSUMING` defaults to `true`, as Daml's choices do. `nonconsuming` sets it to `false`, and
  `consuming` says the default out loud. A flag beside a written `const CONSUMING` is refused.
- `controller(..)` and `observer(..)` take the same party forms as the template's. A bare name is
  a field of the **template**; `self.x` is a field of the choice's argument. Without
  `controller(..)` the impl writes `fn controllers` itself, and writing both is refused.
  `controller(self.holder)` lets the argument name who may exercise, as Daml's
  `controller holder` does when `holder` is a choice parameter: `disclosure`'s `Redeem` is the
  example, and the controller is an informee of the exercise like any other.
- A misspelt flag is refused, never ignored: an ignored `nonconsumming` would leave the choice
  consuming.
- `exercise` takes three parameters, or four with `self_id: ContractId<YourTemplate>` last. Any
  other count is refused, naming both forms.

**`type Result` is the author's declaration of what the choice answers.** It is any payload type, and
it crosses as one value: `()` as unit, a `ContractId<T>` as a contract id, an `Option<Order>` as an
optional record. Nothing crosses as bytes, so a caller that reads the wrong type gets a compile error rather than a
decode failure at run time.

### `Ledger` — the capability a body uses to act

A choice body only gets a `&dyn Ledger`. That is the **sole** way it can affect the world — it cannot
write to a database directly. It calls four typed methods on it:

```rust
impl dyn Ledger + '_ {
    pub fn create<T: Template>(&self, tpl: &T) -> Update<ContractId<T>>;
    pub fn fetch<T: Template>(&self, cid: &ContractId<T>) -> Update<T>;
    pub fn exercise<C: Choice>(&self, cid: &ContractId<C::Tpl>, arg: C) -> Update<C::Result>;
    pub fn archive<T: Template>(&self, cid: &ContractId<T>) -> Update<()>;
}
```

**A contract id names its template**, as Daml's `ContractId a` does, so passing a `Token`'s id
where a `Counter`'s is meant does not compile. The template is a compile-time fact only: on the
ledger an id is one kind carrying no template. `cid.coerce::<U>()` claims another template for an
id, as Daml's `coerceContractId` does, and checks nothing; `fetch` still checks at run time.

The trait itself carries the raw, untyped calls the host implements, and the rest:

```rust
pub trait Ledger {
    fn create_payload(&self, args: &Payload) -> String;
    fn fetch_payload(&self, cid: &str) -> Result<Payload, String>;
    fn exercise_payload(&self, cid: &str, choice: &str, arg: &Payload) -> Result<Value, String>;
    fn log(&self, msg: &str);
    fn time(&self) -> Timestamp;                                          // the ledger time
    fn time_before(&self, t: Timestamp) -> bool;                          // ledger time < t
    // Provided: require_before(deadline) and require_not_before(t), each an Err when it fails.
}
```

A body never needs the `*_payload` calls; they are named apart so that `l.create(&tpl)` always
finds the typed method. `ensure!(cond, "message")` returns that message as an `Err` from a body
when `cond` is false, with `format!` arguments allowed, and `ensure!(cond)` returns
`precondition failed: <cond>`.

**`fetch` checks that the contract is the template you asked for**, and fails with both names
when it is not. A typed id rules out the mistake in code that keeps its types, and the run-time
check covers an id that was coerced or arrived from a client as a string.

**`create` takes no code ref.** It is a WIT import, and the payload names its own template, so a
second parameter there could only invent a disagreement rather than detect one. Every payload a
guest builds carries the code ref of the type it came from; a *choice* payload carries its
**template's** code ref beside its own choice name, which is what lets the host reject a command
aimed at another package's contract.

## A complete contract

`Counter` (`example-contracts/counter/src/lib.rs`):

```rust
use altcanton_contract::prelude::*;

#[template(signatory(owner), ensure(count >= 0, "count must be >= 0"))]
pub struct Counter { pub owner: Party, pub count: Int }

#[derive(Payload)]
pub struct Increment;                            // no arguments, and no dummy field
#[choice(controller(owner))]                     // consuming: archives the old Counter…
impl Choice for Increment {
    fn exercise(self, l: &dyn Ledger, t: Counter) -> Update<ContractId<Counter>> {
        l.create(&Counter { count: t.count + 1, ..t })   // …and creates the successor
    }
}

altcanton_contract::guest! {
    module:    "counter",
    templates: [Counter],
    choices:   [Increment, IncrementOther, Recur],
}
```

## Value-dependent logic: reading the ledger mid-body

The reason to run contract code (vs. accept a pre-built transaction) is that a body can **read ledger
state and branch on it**. `Iou::FetchAndFlag` (`example-contracts/iou/src/lib.rs`):

```rust
#[derive(Payload)]
pub struct FetchAndFlag { pub other: ContractId<Iou> }  // another Iou's contract id, and the type says so
#[choice(nonconsuming, controller(owner))]
impl Choice for FetchAndFlag {
    fn exercise(self, l: &dyn Ledger, me: Iou) -> Update<ContractId<Iou>> {
        let other: Iou = l.fetch(&self.other)?;                  // read another contract
        let amount = if other.amount > me.amount { Int::new(999) } else { Int::new(0) };
        l.create(&Iou { owner: me.owner, amount })               // branch on what we read
    }
}
```

Same code, same choice, but the resulting transaction differs based on a value read at execution time —
that is value-dependent bind.

## Semantics (the "Update monad", made imperative)

A body is straight-line imperative Rust calling `ledger` methods; the composition has the properties of
Daml's `Update` monad:

- **Bind** — one operation's result feeds the next (`let cid = l.create(&tpl)?; l.exercise(&cid, Choice { .. })`;
  `let x: T = l.fetch(&cid)?; if x.field { … }`).
- **Nesting** — a body calling `exercise` on another contract produces a nested sub-transaction; the host
  assembles the full consequence tree.
- **All-or-nothing** — return `Err(String)` (or propagate one with `?`) and the *entire* transaction is
  discarded. No partial effects.
- **Consuming vs. not** — `CONSUMING = true` archives the target when exercised; `false` leaves it active.
- **Every template has `Archive`** — `guest!` gives each listed template an implicit choice named
  `Archive`: consuming, controlled by the template's signatories, with no argument, no choice
  observers and an empty body, as Daml's compiler gives every template one. A client archives with
  `altcanton_contract::archive_args::<T, _>(…)`, and a body with `l.archive::<T>(&cid)`.
  Declaring a choice of your own named `Archive` is refused at compile time (`guest!`'s guard 5).
  A guest that hand-writes its dispatch table, as `adversarial-guests/probes` does, gets no
  `Archive`.
- **Describe, don't mutate** — `create`/`exercise`/`fetch` *record* effects into a transaction the host is
  building; the body never writes to storage. The host hands the finished transaction to Layer 1 to
  validate and commit.

## Authorization model

Party roles are computed by the (pure) template/choice functions and recorded on the transaction; Layer 1
trusts them and checks authorization against them:

- **Create** requires the new contract's `signatories`.
- **Exercise** requires the choice's `controllers` (the acting parties).
- **Fetch** requires one stakeholder's authority. Its actors are the parties of the current
  authorization context who are signatories or observers of the fetched contract, and there must be
  at least one. A body cannot read a contract none of whose stakeholders gave it authority. This is
  Canton's `insertFetch` and `authorizeFetch`, adopted on 2026-12-04.
- A submitted command carries its **submitters** (requesters). A root action is well-authorized iff
  its required authorizers are submitters. A consequence of an exercise is well-authorized iff its
  required authorizers are among **that exercise's** target signatories ∪ actors. Authority goes
  down one level only: neither the submitters nor any grandparent's parties reach further. This is
  Canton's rule, adopted on 2026-11-30.
- So a choice body acts with exactly the authority of its contract's signatories and its
  controllers. To let a nested call act for a party, that party must sign the contract being
  exercised or control the choice, the way Daml's propose-accept pattern collects signatures.

`observers`/`choice_observers` widen disclosure (who can see an action) without granting authority.

**The interpreter checks as it goes**, as Canton's does. A create is checked once its signatories
are known, an exercise once its controllers are known and **before its body runs**, and a fetch
when it reads. A command without the authority fails there, so a party without it never sees what
the body's asserts would say. Layer 1 and the confirmation checks still judge the finished
transaction. `docs/superpowers/specs/2026-12-04-altcanton-daml-lf-authorization-gaps-design.md`
has the reasons.

## The guest crate (fixed plumbing you do *not* hand-tune)

A guest is a `no_std` `cdylib` crate built for `wasm32-unknown-unknown` with plain `cargo build`,
with the toolchain's `wasm-component-ld` as the linker, which links a component directly. It opens
with `#![cfg_attr(not(test), no_std)]` and `use altcanton_contract::prelude::*;`, which brings in
`String`, `Vec`, `Box`, `BTreeMap`, `BTreeSet`, `ToString`, `ToOwned`, `format!` and `vec!` from
`alloc`; `altcanton-contract` supplies the heap, and `guest!` defines the panic handler, which
sends the panic's message to the host's `abort` import before it traps, so a rejection reads
`contract aborted: attempt to add with overflow` or your `panic!` text. A guest that hand-writes its
exports instead of calling `guest!` calls `altcanton_contract::panic_handler!();` itself, as
`adversarial-guests/probes` does; without it the guest does not link. `std` is out of reach, so
`std::time`, `std::thread`, `std::collections::HashMap` and every crate that needs `std` are compile
errors. A guest has no WIT bindings of its own: `altcanton-contract` generates them once from the
shared WIT at `crates/altcanton-execution/wit/contract.wit`, at `altcanton_contract::bindings`,
and `guest!` exports through them. The crate root opens with `#![forbid(unsafe_code)]`, so a
guest's own source holds no `unsafe` (B7 of the contract boilerplate design); the generated code
`guest!` expands is `altcanton-contract`'s, and the lint does not reach it. `just lint`,
`just build-contracts` and `altcanton-bundle verify` refuse a guest without that line among the
single-line attributes and comments that open its root. Because rustc does not report the lint
inside another crate's macro, they also refuse a guest crate whose source names `macro_export`: a
library such as `token-lib` could otherwise carry `unsafe` into the component that calls its
macro. The rule covers the publisher's own crates; a registry dependency's source is vendored in
the bundle and reviewed as a dependency. The crate holds one `guest!` invocation,
which derives the WIT world's nine exports from your types: the eight dispatch exports, and
`module()`, which names the module:

```rust
altcanton_contract::guest! {
    module:    "counter",
    templates: [Counter],
    choices:   [Increment, IncrementOther, Recur],
}
```

`module:` declares the package, as `module!` does (below); it is optional, and a crate that
declares `module!` itself leaves it out. `templates` lists every template the package defines, including ones with no choices. `choices` needs
no template annotation, because `Choice::Tpl` carries the pairing. Listing every template is enforced,
not asked for: a choice whose `Choice::Tpl` is absent from the list fails to compile with `the trait
bound '_: ListedIn<AltcantonGuest>' is not satisfied`, which names the type to add.

The macro reserves three item names in your crate: `HostLedger`, `Component` and `AltcantonGuest`.
If you already define any of them, you get a duplicate-definition error.

### Every export can report a fault

All eight dispatch exports carry an error channel; `module()`, which only names the module,
does not. The four party-list exports return `result<list<string>, string>`, `consuming` returns
`result<bool, string>`, `agreement` returns `result<option<string>, string>`, `precond` returns
`result<_, string>`, and `exercise-choice` returns `result<value, string>`.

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
Agreement on probes#Disagrees failed: this guest will not state an agreement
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

Six guards reject a table that cannot dispatch, or one that would override the implicit `Archive`.

- **Listing a template from another package** is a compile error. Guard 1 compares every listed
  template's `MODULE` against this crate's `module!` declaration, so the rule holds wherever the
  offending entry sits in the list.
- **A choice whose template has no row in `templates:`** is one too, by guard 1b.
- **A second template with the same `MODULE` and `NAME`** as one already listed, by guard 2, and **a
  second choice with the same template and `NAME`**, by guard 3.
- **A choice whose template type is not itself listed**, even when a twin with the same key is, by
  guard 4.
- **A listed choice named `Archive`** is refused by guard 5, because `guest!` generates that choice
  for every template and a listed one would override it.

Five of those are `const`-evaluated assertions, and guard 4 is the `ListedIn` trait bound described
above. Each message names the offending type. A dispatch table written by hand gets none of that,
which is why `adversarial-guests/` writes one on purpose.

Two more rejections cover the invocation form itself. An empty `templates:` list is a compile error,
because a package with no template exports nothing a host can reach. A missing `choices:` list is one
too: write `choices: []` to say this package declares none, so a forgotten list cannot pass as a
deliberate one.

**Every rejection `guest!` makes is a test** — the six guards, the two `compile_error!` arms, and
the missing `module!` declaration. `crates/altcanton-contract/tests/ui/` holds one program per case,
beside the exact error it must produce, and several rejections need more than one case to pin.
`tests/compile_fail.rs` runs them through `trybuild`. Removing a rejection makes its program compile, and the suite goes red.
Every case was confirmed to fail that way, one rejection at a time, and each removal turns exactly its
own case red.

### Declaring the module, once

A package declares its module name once, at its crate root, either as `guest!`'s `module:` or,
in a crate with no `guest!`, such as a library crate:

```rust
altcanton_contract::module!("counter");
```

`guest!` reads that declaration too, for guard 1, so **every crate invoking `guest!` declares it** —
including a component crate whose templates all come from a library crate. `module:` expands to
the same `module!` call, so a crate writes one or the other, never both.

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

Writing `const NAME` or `const MODULE` by hand under an attribute is an error that says so,
because two sources for one name is the defect these attributes remove.

A hand-written `impl Template` with its own constants stays legal, and `guest!` accepts it. The
attributes are the recommended surface, not the only one.

Each guest also carries one test that pins the code refs the host registers. The guests are root
workspace members, so `cargo test --workspace` runs those tests, and `just test-contracts` runs them
alone.

A guest is a root workspace member: the root `Cargo.toml` globs `example-contracts/*` and
`adversarial-guests/*`. Its own `Cargo.toml` has no `[workspace]` table, and the guest has no
lockfile. The manifest has `crate-type = ["cdylib"]` for a component, an `altcanton-contract` path
dependency, and a `[package.metadata.altcanton]` table: `guest = true`, which
`just test-contracts` reads, and for a component `fixture = "<name>"`, which
`just build-contracts` reads. `just lint`, `just test-contracts` and `just build-contracts` fail on
a crate in either folder without `guest = true`, a cdylib guest without `fixture`, two
components sharing a fixture name, or a guest whose root does not forbid `unsafe_code`, so a new guest needs no edit outside its own crate. Put it
directly in one of the two folders: the glob does not reach a crate nested deeper.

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

#[template(signatory(issuer), observer(owner), ensure(amount > 0, "amount must be positive"))]
pub struct Token { pub issuer: Party, pub owner: Party, pub amount: Int }
```

```rust
// example-contracts/token/src/lib.rs — the component crate
use token_lib::{Token, Transfer};

altcanton_contract::guest! { module: "token", templates: [Token], choices: [Transfer] }
```

**A component crate declares its module even when it defines no template.** Guard 1 compares every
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
`crate-type = ["cdylib", "rlib"]`, and the build does produce both artifacts. A second guest
depending on that rlib then fails at link with fourteen duplicate symbols. The rlib carries the first
package's `export!` symbols, and the second package exports the same WIT names.

**Two components can carry divergent copies of the library.** Each compiles its own, so a package
whose components are built at different times can have `market.wasm` serializing a `Token` its own
copy defines while `token.wasm` reads it through an older one. `just build-contracts` rebuilds
everything in one pass, so the in-repo workflow is safe; a real deployment shipping independently
released packages is not. Issue #41 carries it.

**The typed payload narrows this without closing it.** Add a field and rebuild only the importer,
and the older component now sees an *unknown* field, which the strict read refuses by name. Remove a
field and the older component sees it *missing*, refused by name too. So a divergent copy fails
loudly in both directions, but it fails at run time, on the first contract it touches.

**Nothing checks that the component lists every template the library defines.** Add a `Bond` to
`token-lib` and forget it in `token`'s `guest!`, and everything compiles: `just test-contracts` and
`just lint` both stay green. The first command built from `create_args(&Bond { .. }, ..)`
then fails at runtime with `Precondition on token#Bond failed: unknown template`, which blames the
template rather than the missing list entry. The split is what makes it forgettable — when the templates and the
`guest!` invocation shared a file, the omission was visible in one diff. Issue #39 carries it.
**Edit the two crates together.**

### The importing package

It depends on the library crate and uses the types directly:

```rust
use token_lib::{Token, Transfer};

// the create direction
l.create(&Token { issuer: t.seller.clone(), owner: t.seller, amount: self.amount })

// the exercise direction
l.exercise(&self.token, Transfer { to: self.to })
```

`l.create` passes `Token::MODULE`, so the host routes the precondition and signatory calls to the
`token` component rather than to this one. `l.exercise` passes only a contract id and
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
helpers, so it never writes a code ref, a choice name, or an untyped payload by hand.

**A client crate depends on three of this workspace's crates to build a typed command**, plus the
package's library crate: `altcanton-contract` for the helpers, `altcanton-model` for `CodeRef`, and
`altcanton-execution` for `Command`. That is one more than the untyped form needs, and it is the
cost of the helpers living in the authoring crate rather than beside `Command`.

**The Layer 3 demo does exactly this, and it is the first thing most readers run.**
`crates/altcanton-participant/examples/demo_network.rs` builds all five of its commands from
`disclosure-lib`'s types, and registers the component under `Shared::MODULE` rather than a literal.
No package, template or choice name is written by hand anywhere in it. That is why the `disclosure`
package is split into a library crate and a component: a submitter can only name a type that lives
in a plain library crate.

**The types are checked; the compiled component is not.** The demo runs against a committed
`.wasm`, and nothing verifies that artifact was built from the `disclosure-lib` in your tree. Issue
#47 carries it. Run `just build-contracts` after editing a library crate.

```rust
use altcanton_contract::{create_args, exercise_args, Int};
use altcanton_execution::interp::Command;
use altcanton_model::{CodeRef, FieldMap};
use token_lib::{Token, Transfer};

let create = create_args(
    &Token { issuer: "acme".into(), owner: "alice".into(), amount: Int::new(3) },
    |module, name, fields| Command::Create {
        code_ref: CodeRef::new(module, name),
        args: FieldMap::from_guest(fields).expect("a guest type writes valid values"),
    },
);

let exercise = exercise_args(
    &Transfer { to: "bob".into() },
    |module, name, choice, fields| Command::Exercise {
        target: "2#0".into(),
        code_ref: Some(CodeRef::new(module, name)),   // the choice's TEMPLATE
        choice: choice.into(),
        arg: FieldMap::from_guest(fields).expect("a guest type writes valid values"),
    },
);
```

**Each helper takes the constructor and calls it.** `altcanton-contract` cannot build a `CodeRef`
or a `Command`: both live in other crates, and this crate must not depend on `altcanton-model`, or
every guest would compile that crate, `sha2` included, into wasm. So the helper stays in the
authoring crate and the host needs no change, which is the shape the dispatch-codegen spec's §14
item 5 asked for.

**Every part arrives in one call, derived from one type.** A client never holds a code ref and an
argument set separately, so it cannot pair one template's ref with another's values. That is what
closes issue #44. The earlier shape returned a pair the client assembled itself, and two
structurally compatible payloads made a crossed pair silent.

**`exercise_args` passes the choice's template beside the choice's own name**, and that is what
closes issue #40. The host resolves the target's own code ref and compares the two:

```
choice Transfer belongs to token#Token, but the target is a market#Listing
```

The check runs before any component is instantiated, so a wrong-target command never reaches
contract code. A guest's nested `exercise` gets the same check for free, because its payload names
its template too.

**Neither helper returns a `Result`.** Writing a payload type's fields is total: the payload traits
reject at compile time what serialization used to reject at run time. The one fallible step is
`FieldMap::from_guest`, which checks what a host value must hold (a numeric's bounds, a gen map's
distinct keys), and a value a derived type wrote passes it.

**A transposed constructor still fails, and that is issue #42's shape, unchanged.** A client
passing `|m, n, l| CodeRef::new(n, m)` — arguments in the wrong order — reaches
`ExErr::MissingModule`. What the helpers remove is the *transposition*: on the ordinary call the
client has no two same-typed values to put in the wrong order.

`altcanton-model` owns the one conversion a client needs, `FieldMap::from_guest`, from the guest's
`Value` to the host's. The edge runs that way round because the reverse is the banned one.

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

## Interfaces

An interface (Daml's `interface`, issue #264, stages I-1 to I-3 of
[the interfaces design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/design/264-interfaces.md)) lets code act on "any asset" without naming the
asset's template. `example-contracts/asset-lib` writes one; `token-lib` and `iou` implement it;
`market`'s `Settle` gives either through it.

**An interface lives in a module of its own, with no template** (design I1). Its view, its
methods and its choices are written once, in a library crate, and its component lists them:

```rust
altcanton_contract::module!("asset", "1.0.0");

#[derive(Payload, Clone, Debug, PartialEq)]
pub struct AssetView { pub owner: Party, pub amount: Int }

#[interface(view = AssetView)]
pub trait Asset {
    fn describe(&self) -> String;                                        // a pure method
    fn give_to(&self, l: &dyn Ledger, to: Party) -> Update<ContractId<dyn Asset>>; // an update method
}

#[derive(Payload)]
pub struct Give { pub to: Party }
#[choice]                                                    // consuming by default, as a template's
impl InterfaceChoice for Give {
    fn controllers(&self, this: &Iface<dyn Asset>) -> Update<Vec<Party>> {
        Ok(vec![this.view()?.owner, self.to.clone()])
    }
    fn exercise(self, l: &dyn Ledger, this: Iface<dyn Asset>) -> Update<ContractId<dyn Asset>> {
        this.give_to(l, self.to)
    }
}

// in the `asset` component crate:
altcanton_contract::guest! { module: "asset", version: "1.0.0", interfaces: [Asset], choices: [Give, Describe] }
```

An interface choice's controllers, observers and body live in the interface, as Daml's do
(Canton's `Compiler.translateInterfaceChoiceBody`); a template cannot override them. A method that
takes `l: &dyn Ledger` right after `&self` is an **update method**: it may create, fetch and
exercise, it runs with the authority of the body that calls it, and what it does lands under that
body's exercise, adding no node of its own. Any other method is **pure**. `#[interface]` refuses a
supertrait (write `requires`, below), a generic interface and a method named `view`, which every
interface declares itself.

**One interface may require another**, Daml's `requires` (design I10):
`#[interface(view = V, requires(Asset))]` on `trait Lockable` says every template that implements
`Lockable` implements `Asset` too. The list is transitively closed, as Daml's: an interface that
requires `Lockable` lists `Asset` as well, and `#[interface]` refuses a list that misses one, or
that names the interface itself. rustc refuses an `#[implements(Lockable)]` for a template without
its `Asset` instance, and `guest!` refuses `instances: [T: Lockable]` without `T: Asset` (guard 7).
Inside the code, `this.to_required::<dyn Asset>()` turns an `Iface<dyn Lockable>` into the same
contract's `Iface<dyn Asset>`, and `asset.from_requiring::<dyn Lockable>()` goes back, answering
`None` for a contract whose template does not implement `Lockable`; both are pure, so a controllers
function may call them. `adversarial-guests/iface-probe-lib`'s `Badge` requires its `Probe`.

**A template implements it with `#[implements]`**, beside the template, and its component lists the
instance:

```rust
#[implements(Asset)]
impl AssetInstance for Token {
    fn view(&self) -> AssetView { AssetView { owner: self.owner.clone(), amount: self.amount } }
    fn describe(&self) -> String { format!("{} tokens issued by {}", self.amount, self.issuer.0) }
    fn give_to(&self, l: &dyn Ledger, to: Party) -> Update<ContractId<dyn Asset>> {
        Ok(l.create(&Token { issuer: self.issuer.clone(), owner: to, amount: self.amount })?.to_interface())
    }
}

altcanton_contract::guest! { module: "token", version: "1.0.0", templates: [Token], choices: [Transfer],
    instances: [Token: Asset] }
```

`guest!` refuses an instance whose template it does not list (guard 6), and an instance listed
twice.

**A caller holds a `ContractId<dyn Asset>`** (`cid.to_interface()` from a `ContractId<Token>`) and
calls `l.exercise_interface(&cid, Give { to })`, `l.fetch_view(&cid)`, `l.fetch_interface(&cid)`,
which answers an `Iface<dyn Asset>`, or `l.fetch_from_interface::<Token, dyn Asset>(&cid)`, which
answers `None` for a contract of another template. An `Iface` is a host handle, not the contract's
data (design Q9): its view and methods run in the template's build, inside the host, so an
interface's code never reads a template's fields. A handle is valid only in the call it was given
to, and numbered there: `this` is 0 and each `fetch_interface`, `to_required` or `from_requiring`
answers the next number, so the
numbers do not depend on what ran before. Any other number traps. An update method's actions
land in the calling body's frame, so an update method that fails aborts the transaction, even
when the body would catch its error.

**What the host checks.** An exercise or fetch through an interface first resolves the contract
and refuses one whose build declares no instance of the interface, Daml's
`ContractDoesNotImplementInterface`, before any interface code runs. The interface's build is the
one its submitter vetted most recently for the interface's module, resolved as a create's build is;
the exercise or fetch records it with the interface (I-1), and a confirmer re-runs exactly that
build, refusing a recorded build of another module. Whether a method is an update method is read
from the interface build's schema, never from the guest, and an update method called from a
controllers or observers function traps; a pure method runs with no ledger at all. At load, the
registry compares every instance's view and method types, deep, against each loaded build of its
interface module and refuses a component compiled against another shape, or one whose template
implements an interface without the interfaces it requires. `tests/interfaces.rs` and
`tests/interface_upgrades.rs` pin each rule, and `adversarial-guests/iface-probe` breaks each on
purpose.

**Vetting and upgrades** (stage I-3). The interface build an exercise or a fetch through an
interface records is a package the view runs, so every host of every informee must have vetted
it, or the view is rejected as `unvetted_package`, as Canton's `packageIds` names the interface's
package beside the template's. With vettings, a recorded interface build must also be the one the
submitting participant's vettings resolve to, as a create's build must (#432). An interface
module's builds never change their interfaces: a later build with another view type, method,
`requires` or choice signature, or with an interface added or removed, is no upgrade
(`TriedToUpgradeIface`), so it may change only the choices' bodies. This departs from Canton on
both sides: its code at `3694e3f` builds that error and discards it, and its documentation asks
for interfaces to move out of a package before they change. Here an interface's identity is
`module:Name`, with no package in it, so two builds that declared it differently would make one
name mean two interfaces (design Q3). A cast between interfaces (`to_required`,
`from_requiring`) runs no interface code; the raw `cast-interface` import answers any interface
the contract's build implements, related or not, where Daml's `toInterface` and
`fromInterface` reach only related ones. A schema
that declares templates and interfaces both is refused at load, where Daml's compiler only warns.
A later template build keeps every instance of the earlier one (`MissingImplementation`), and may
change how it implements one.

**Not built yet.** Clients and the read API naming an interface (I-4). `fetch_from_interface`
records a fetch by template, where Canton records the interface.

## The boundary: a typed ABI carrying a typed payload

The guest and the host meet at the WIT world. That interface is **typed by decision**, and the payload
inside it is a **self-describing value**. These were two separate choices, recorded as divergences 1 and 3
in `docs/design/2026-07-11-wasm-boundary-vs-polyglot-canton.md`. Divergence 3 deferred the payload's
type and kept it opaque. The nested payload values design has since settled it, as the paragraphs
below describe.

**The ABI is typed.** alt-canton uses the WebAssembly Component Model, so
`crates/altcanton-execution/wit/contract.wit` declares every function the host and guest exchange. It
declares the data too, where the data is not a payload: a code ref crosses as a `record code-ref` with a
`module` and a `name`, not as one `#`-joined string, and a payload crosses as a `record payload`. The
toolchain generates both sides and checks them against that declaration. The host cannot call
`signatories` with the wrong arity. `precond` reports failure through `result<_, string>` rather than
through a sentinel return value, and `consuming` returns a real `bool`. Nobody writes marshalling code by
hand.

This diverges from Digital Asset's Wasm work, which passes `(ptr, len)` pairs, exports `alloc`/`dealloc`
from the guest, and dispatches on a function-name convention. DA does that because Chicory, their JVM
runtime, offers no Component Model. Their whitepaper lists a WIT-like ABI description as future work.
alt-canton runs Wasmtime, which does support the Component Model, so we start where DA wants to end up.

**The payload is typed, and it nests.** A template's fields and a choice's arguments cross the
boundary as a WIT `payload`: a code ref, an optional choice name, and its fields as one **value**, a
record. A choice's result crosses as one value too. A value has sixteen kinds, Daml-LF's serializable
kinds except `Uint256`: unit, bool, a 64-bit integer, a numeric, text, a timestamp, a date, a party, a
contract id, and the lists, optionals, text maps, gen maps, records, variants and enums built from
them. WIT has no recursive types, so a value crosses as an **arena**: a list of nodes, the root
first, each child after its parent and named by its index. The nested payload values design
(`docs/superpowers/specs/2026-12-01-altcanton-nested-payload-values-design.md`) decided all of this.
The boundary was untyped when this section was first written, as `list<u8>`, and later carried a flat
list of named scalar leaves; it does neither any more.

**The canonical-encoding half of that divergence has closed.** A payload has one canonical byte form
(`altcanton_model::value`), and contract ids hash it (see [Contract identity](#contract-identity)).
The host knows no payload's type, so the encoding is self-describing: every value starts with a tag
for its kind, and a record or map writes its entries sorted by key. Layer 3 carries those same bytes
on the wire, and the store keeps them as the truth. Read divergence 3 in the older design doc as
history, not as current status.

**JSON has left the payload path.** `altcanton-model::transaction` declares `Create.arguments` and
`Exercise.argument` as `FieldMap`, a record's fields, whose canonical bytes `canonical_bytes` writes.
The guest builds its value through `#[derive(Payload)]`, the host checks the arena and the value at
`crates/altcanton-execution/src/wire.rs`, protobuf carries the canonical bytes, and the store writes
those bytes beside a projection of native SurrealDB values for queries. No conversion to or from JSON
happens anywhere on that path.

**Absence is not `None`.** An `Option` field writes an optional value, present or not, and reading
refuses a missing field even when its type is an `Option`. So `Some(None)` and `None` differ, and an
empty `Vec` is a present, empty list.

**Where interpretation lives.** Five places convert between representations, and none of them
involves JSON:

- `payload_from_wit`, `payload_to_wit`, `value_from_wit` and `value_to_wit`
  (`crates/altcanton-execution/src/wire.rs`), the trust boundary, over `altcanton_model::arena`'s one
  shape check;
- the guest's copy of the arena (`crates/altcanton-contract/src/arena.rs`), because that crate must
  never depend on `altcanton-model`;
- `args_to_bytes` and `args_from_bytes` for a peer's payload, and `value_to_proto` and
  `value_from_proto` for a client command's arena (`crates/altcanton-proto/src/codec.rs`);
- `fieldmap_canon` and `fieldmap_to_value` (`crates/altcanton-store/src/script.rs`), the stored
  bytes and their projection, which `altcanton-view` calls too;
- `value::decode_fields`, the strict decoder every read of the stored bytes goes through.

**What this means for an author.** `encode` and `decode` are gone. A payload field's type is checked
at compile time, so a value that cannot cross the boundary is a compile error rather than a run-time
surprise. `Choice::Tpl` still binds a choice to its template, `Choice::Result` now binds it to what
it answers, and `run_choice::<C>` uses both.

## Build & run

```sh
just build-contracts      # cargo build --release --target wasm32-unknown-unknown, copies fixtures
just demo-contracts-up    # start SurrealDB, build guests, run the Layer 2 demo end-to-end
```

The demo (`crates/altcanton-execution/examples/demo.rs`) registers guests with the interpreter, runs
create/exercise commands, and commits to SurrealDB. See `docs/demo-surrealql.md` for queries to explore
the resulting graph.

### Time: `Ledger::time` and deadlines

A transaction has one **ledger time**, Canton's: the submitting participant picks it before it
interprets the commands, binds it into the root hash, and every confirmer re-runs the body at the
same time, so every body reads the same value. `time()` is Daml's `getTime`; `time_before(t)` is
Daml 3's `isLedgerTimeLT`, and `require_before` and `require_not_before` are `assertWithinDeadline`
and `assertDeadlineExceeded`. Prefer `time_before` and the two `require_` forms for a deadline: they
answer the same today, and a contract written with them keeps working if a later design lets the
ledger time be chosen inside bounds.

**A deadline is soft by the domain's tolerance.** The ledger time is not the time the transaction
was ordered (its record time). A confirmer accepts it when it lies within the tolerance of the record
time, either side, 60 s unless the domain's topology sets another. So a transaction whose body checks
`require_before(deadline)` can commit up to the tolerance after the deadline by the domain's clock,
and one checking `require_not_before(t)` up to the tolerance before. Canton behaves the same way.
A contract that needs a harder edge leaves a margin of the tolerance.

`time()` is an update, as `getTime` is: a signatories, observers, controllers or precondition
function that calls it traps. `Timestamp` and `Duration` are checked microsecond types: `+` and `-`
panic past the storable range (about 262,000 years either side of 1970), and the `checked_` forms
return `None` instead.

## Testing

Because a body depends only on `&dyn Ledger`, test it natively, with no Wasm and no database.
`altcanton_contract::testing::MockLedger`, behind the crate's `testing` feature, is a ledger in
memory. Add the feature as a dev-dependency, so no component carries it:

```toml
[dev-dependencies]
altcanton-contract = { path = "../../crates/altcanton-contract", features = ["testing"] }
```

A test submits commands as some parties, and the mock runs every choice body it reaches, nested
exercises included:

```rust
use altcanton_contract::testing::MockLedger;

#[test]
fn increment_archives_the_old_counter_and_creates_the_next() {
    let l = MockLedger::new();
    let alice: Party = "alice".into();
    let c = l.create_as(&[alice.clone()], &Counter { owner: alice.clone(), count: Int::new(4) }).unwrap();
    let next = l.exercise_as(&[alice.clone()], &c, Increment).unwrap();
    assert!(!l.is_active(&c));
    assert_eq!(l.get::<Counter>(&next).unwrap().count, Int::new(5));
    assert!(l.exercise_as(&["bob".into()], &next, Increment).is_err());   // bob controls nothing
}
```

**It applies the interpreter's rules at each step**: a create needs a non-empty signatory set, all
of it authorized, and the precondition to hold; an exercise needs a contract of the
choice's template and every controller authorized, and a consuming choice archives before its body
runs; a fetch needs an authorizer who is a stakeholder; an archive needs the signatories. The
authorizers are Canton's one level: the submitters at the root, and inside a body the target's
signatories and the choice's controllers. A command that fails leaves the mock as it was, log lines included, where the interpreter's log
events stay emitted.
**Which failures a body may catch follows the interpreter**: a failed create, and any
authorization failure, fail the whole command even when a body catches the `Err`; any other failed
`fetch` or `exercise` reaches the body as an `Err`, and a nested exercise that fails leaves no
effect behind, neither its consumption nor its creates.
`get`, `is_active`, `active`, `logs` and `set_time` read and set the rest.

**The mock is a convenience, not the authority.** It checks no package vetting, no privacy and no
resource limits beyond the exercise depth, and it never encodes a payload, so the value rules (size, depth, storable timestamps,
reserved names) are not applied. An archived contract, whether this command or an earlier one
archived it, fails the whole command when the transaction records a use of it: a fetch, an archive,
or an exercise whose body succeeded, as Layer 1's consistency check rejects it. A use inside a
failed sub-tree is discarded with it, so a body that catches that failure commits. The interpreter
resolves an archived contract like any other and leaves the check to Layer 1, so the message
differs. Nested exercises stop at the interpreter's depth of 100, and the
agreement text is evaluated on every create. `crates/altcanton-execution/tests/mock_parity.rs` runs `token-lib`'s scenarios through
the mock and through the real interpreter and requires the same outcome from both. Run a guest's
tests with `cargo test -p <guest>`, or all of them with `just test-contracts`.

## Payload rules

A payload field's type is the rule. What used to be an author convention nothing checked is now
either a compile error or a host rejection.

**What a payload may hold, checked at compile time** by `ToValue`, `FromValue` and
`#[derive(Payload)]`:

- **The leaves are** `()`, `bool`, `Int`, `Numeric<S>`, `String`, `Timestamp`, `Date`, `PartyId` and
  `ContractId<T>`. An integer is `Int`, never `i64`: the derive refuses an `i64` field and its note
  names `Int`.
- **They nest to any shape.** `Vec`, `Option`, `BTreeMap`, `Box` and tuples of up to five elements
  hold any payload type, themselves included, so `Vec<Vec<Int>>` and `Option<Option<Int>>` are
  legal. A `BTreeMap` keyed by `String` crosses as a text map, and one keyed by any other type as a
  gen map. A tuple crosses as a record `{_1, _2, …}`, as Daml's tuples do.
- **A type of your own derives `Payload`.** A struct with named fields crosses as a record. An enum
  whose variants carry nothing crosses as an enum, and any other enum as a variant, whose
  constructors carry one value, a tuple's record or a struct's record. A generic type derives too,
  because the encoding carries no type name. `example-contracts/market`'s order book holds a list of
  `Order` records, each with a `Side` enum and a `Price` variant.
- **A template or a choice argument is a named, non-generic struct.** Its name is a wire identity,
  and it crosses as a record, so an enum, a tuple struct or a generic one is refused.
- **No floats and no unsigned integers.** `f64` is not a payload type, and neither is `u64`. Amounts
  must be an `Int`, a `Numeric<S>`, or a decimal string.
- **No `HashMap`.** A payload's order must not depend on a hash seed, so a map is a `BTreeMap`.
- **No tuple structs.** A record field needs a name.
- **A field name must be ASCII.** rustc only warns about a non-ASCII identifier, so `аmount`
  (Cyrillic а) and `amount` would render identically.
- **A contract id names its template.** `fetch`, `exercise` and `archive` refuse an id of another
  template at compile time. `coerce` claims another template for an id, as Daml's
  `coerceContractId` does, and checks nothing.

`crates/altcanton-contract/tests/ui/payload_*.rs` holds one `trybuild` case per ban, so each one is
pinned by the exact message an author sees.

**Rejected at run time, so violating these makes the commit fail:**

- **The arena must be well formed.** Each child comes after its parent, which rules out a cycle;
  every node is named exactly once; a key appears once; nesting stops at depth 100; and the root of
  a payload is a record.
- **The value must pass `altcanton_model::value::validate`.** Every field name and constructor is an
  identifier `[A-Za-z_][A-Za-z0-9_]*` of at most 1,000 bytes, a numeric's scale is at most 37, the
  canonical form is at most 1 MiB and 100,000 values, and every timestamp and date is one the store
  can represent. These hold at every depth, in a choice's result as well as in a payload: both come
  from the same untrusted guest.
- **Reserved names.** A payload's top-level field must not be named `contract_id`,
  `template_module`, `template_name`, `offset`, `domain`, `tmp_offset`, `tmp_idx`, `tmp_tx`, `_lock`,
  `reassignment_counter`, `reassigned_to`, or `package`. These were the store's structural fields
  when a payload's fields sat beside them. A payload is now its own object, so none can collide any
  more, and the list stays as the protocol's reserved set. `crates/altcanton-store/src/commit.rs`
  holds the one list, and the boundary, the commit and `altcanton-view` read it. The rule covers every payload, a choice argument too, so you never need to know which writer
  makes a name legal.
- **The guest's read is strict.** The host knows no payload's type; the derived `FromValue` does. A field the type does not have, a missing field, an unknown constructor and
  a value of another kind are each refused, at every level, naming the field. Without that a contract
  could carry data no template ever saw, and the data would reach the contract id and the store.
- **A client's command gets the same rules.** `Interpreter::run_commands` applies them to each
  command before it dispatches, so a bad payload is rejected before any component runs.
- **A payload must name the template the host resolved.** A command, a nested exercise or a `fetch`
  naming another template is rejected.
- **A template's `signatories` and a choice's `controllers` must return at least one party.** An
  empty result rejects the transaction, naming the export and the code ref. A contract nobody
  witnesses would vanish from every participant's projection, so it cannot be created. `observers`
  and `choice_observers` may return nothing.

**A payload is stored as its canonical bytes**, `create_arguments_canon` on a `created` record and
`choice_argument_canon` on an `exercised` one, and every read decodes those strictly. Beside them,
`create_arguments` and `choice_argument` hold a projection in canton-event-graph-syncer's shapes, for
queries and the explorer: a variant is `{constructor, value}`, a gen map a list of `{key, value}`, a
`None` is null and a contract id a string. Nothing reads the projection back, and it stops at 64
levels, because SurrealDB never answers a write of a bound parameter nested about 99 levels deep (4.1.0; about 97 on
4.0.1). See
`docs/demo-surrealql.md` for the graph schema and query examples.

## Contract identity

A contract's id is no longer an offset/index pair — it is a **content-addressed, authenticated** SHA-256
hash (`derive_contract_id` in `crates/altcanton-model/src/ids.rs`), hex-rendered as a 64-char lowercase
string. It's derived from a fixed domain-separation tag (`altcanton-cid-v3`, hashed first, so contract ids
can never collide with a hash computed for another purpose), the create's **salt** (a hash of its
**node seed**, `derive_salt`), the **creation time** (the creating transaction's ledger time), the **package id**
(the SHA-256 of the component that ran the create, so the id names the exact build), the code ref's `module`
and `name` as two length-prefixed fields, the canonical byte encoding of the field map (`canonical_bytes`),
and the sorted signatory and observer sets — so two creates with identical data still get distinct ids
(different node seeds), and the id can't be forged without reproducing all of its inputs. Every
recipient of an input contract recomputes its id from the salt and creation time it travels with, and
refuses a mismatch.

A node seed derives from its parent's seed and the node's position among that parent's consequences
(`derive_node_seed`), and the transaction's seed stands as the parent of every root action. A create's id
therefore depends on the whole path down to it, and on no transaction-wide counter. That is what lets a
participant holding one subtree re-derive every id inside it.

## Current limitations (host/tooling gaps, not language gaps)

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
- **The host does not check a payload against the schema.** A component exports `version` and
  `schema` (its templates, choices, interfaces and their field types, decoded by
  `altcanton_model::schema`), and the host uses the schema for upgrade checks between builds of a
  module and to check each interface instance. When it runs a choice, though, it checks a payload's
  shape, reserved names and limits, not its fields against the schema; the `#[derive(Payload)]`
  code compiled into the guest does that (issue #455).
- Determinism requires bodies to be pure functions of their inputs and ledger reads, and the host
  enforces it when it loads a component (`altcanton_execution::admission`). A component that
  imports anything but `alt:contract/ledger`, or uses a float, SIMD, threads or the component
  model's async builtins, is refused by every participant, whoever compiled it. The host links no
  WASI, so a contract has no clock, randomness, stdio, filesystem or network. The only time a
  contract reads is the transaction's ledger time (`Ledger::time`). A guest built with `std` imports WASI, so it is refused.
- **Integer overflow traps, whatever the build.** A payload integer is `altcanton_contract::Int`
  (in the prelude), a 64-bit signed integer whose `+ - * / %`, negation and `abs` call `checked_*`
  in the contract crate's own code and panic on overflow or division by zero. The panic traps and
  the transaction fails, as Daml's `Int` overflow does. Because the check is in `Int`, not in a
  build flag, a contract its author built without `overflow-checks` still traps:
  `tests/overflow.rs` runs `counter_unchecked.wasm`, built exactly that way, to prove it. Write a
  value as `Int::new(5)` or `5.into()`; `count + 1`, `count < 0` and `amount == 100` work as on
  `i64`. `Int::get()` hands back an `i64`, and arithmetic on that follows the build's flags again,
  so keep arithmetic on `Int`. `just build-contracts` still turns `overflow-checks` on for the rest.
- **A payload carries exactly its type's fields.** The derived decode rejects a field the type has
  no field for, so a create or a choice argument with an extra field is rejected, naming it.
- **Limits are per transaction as well as per call.** Each export call gets at most
  `FUEL_PER_CALL` fuel, and the whole transaction at most `FUEL_PER_TRANSACTION`
  (`altcanton-execution::limits`), at most `MAX_NODES` actions, at most
  `MAX_MEMORY_PER_TRANSACTION` of linear memory across its live stores, and a
  `TRANSACTION_DEADLINE` of wall time as a backstop. Past the fuel, action or memory limit the
  transaction traps. Past the deadline it is a local fault, never a verdict.
- **The guest `log` import is a `tracing` event** on the `altcanton_guest` target, escaped, cut to
  `MAX_LOG_CHARS`, and dropped past `MAX_LOG_LINES` calls per transaction.

## Keeping this current

Update this document when any of these change:

- in `crates/altcanton-contract/src/lib.rs`: the `Template` / `Choice` / `Ledger` trait method sets or
  signatures; the typed helpers (`create` / `fetch` / `exercise`), the client helpers (`create_args`,
  `exercise_args`) or the dispatch helpers (`run_choice`, `tpl_signatories`, `choice_controllers`,
  `choice_observers_of`, `choice_consuming`, `tpl_observers`, `tpl_precond`, `tpl_agreement`,
  `party_strings`); the
  `guest!` macro's invocation form, its reserved item names, and its guards (`str_eq`, `count_pair`,
  `count_triple`, `ListedIn`); the `module!` macro; the `payload_bridge!` macro a hand-written guest
  expands; and in `crates/altcanton-contract/src/payload.rs` the value types, `ContractId<T>`,
  the payload traits (`ToValue`, `FromValue`, `PayloadRecord`, `MapKey`) and which types implement them;
- in `example-contracts/market`: the order book, this document's example of a nested payload;
- in `crates/altcanton-contract/tests/ui/`: which rejection each case covers, or the stand-in
  `bindings` module the `guard*` cases share. A change to the WIT world changes that stand-in too;
- in `example-contracts/token-lib`, `token` and `market`: the cross-package authoring pattern this
  document teaches from, and `crates/altcanton-execution/tests/cross_package.rs`, which asserts it;
- in `example-contracts/disclosure-lib` and `disclosure`, or in
  `crates/altcanton-participant/examples/demo_network.rs`: this document asserts that the demo names
  no package, template or choice as a string, and teaches the split rule from that package. Fold the
  library crate back in, or put a literal back in the demo, and both claims here go stale;
- in `crates/altcanton-execution/src/interp.rs`: `Command`'s variants, which a client assembles from
  what `create_args` and `exercise_args` return, and in `crates/altcanton-proto/proto/participant.proto`:
  the same assembly, made over gRPC;
- in `crates/altcanton-contract-macros/src/lib.rs`: the `#[template]` / `#[choice]` attributes,
  including which constants they derive and which errors they author;
- the guest crate structure (bindings + one `guest!` invocation), the WIT world
  (`crates/altcanton-execution/wit/contract.wit`), or the build/run tasks in `justfile` and `scripts/tasks.nu`;
- in `crates/altcanton-execution/src/interp.rs`: how the host words a guest rejection, in
  `party_list_export`, `consuming_of`, `precond`, `agreement` or `run_choice_body`. The message convention is
  split between the host and the guest, so a change to either half belongs here;
- in `crates/altcanton-model/src/value.rs`: the value's kinds, the canonical encoding and its
  per-kind tags, the strict decoder, or `validate`'s limits; in `src/arena.rs`: the arena's shape
  check; and in `src/fieldmap.rs`: `FieldMap` and the `fm!` builder;
- in `crates/altcanton-execution/src/wire.rs`: the reserved-name check, `check_agreement`, or which
  call sites apply them and `validate`;
- in `crates/altcanton-model/src/ids.rs`: the `derive_contract_id` inputs/algorithm;
- in `crates/altcanton-store/src/commit.rs`: the reserved top-level create-field names, or the
  `create_arguments` and `choice_argument` objects a payload is stored in;
- either boundary decision in `docs/design/2026-07-11-wasm-boundary-vs-polyglot-canton.md`: the typed
  ABI, or the payload encoding, which
  `docs/superpowers/specs/2026-08-22-altcanton-payload-encoding-design.md` and
  `docs/superpowers/specs/2026-12-01-altcanton-nested-payload-values-design.md` now settle;
- any of the "Current limitations" being lifted (e.g. codegen, keys).

Authoritative sources: the spec
`docs/superpowers/specs/2026-07-11-altcanton-layer2-execution-boundary-design.md`, the boundary design
`docs/design/2026-07-11-wasm-boundary-vs-polyglot-canton.md`, and the code above.
