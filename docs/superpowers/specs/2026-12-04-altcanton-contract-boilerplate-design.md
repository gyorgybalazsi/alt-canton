# Less boilerplate in contract code

**Status:** approved in outline 2026-12-04. György asked for all six cuts, placed around the
planned work "in whatever way you think it's best". This note records the shape and the defaults
chosen, so the stages can be built without asking again. Nothing here changes the ledger model:
every cut is on the author's side of `altcanton-contract`, plus the task scripts.

## Where it sits

| Work | Owner | Touches |
|---|---|---|
| N4 (WIT arena), N5 (derive rewrite) | nested-values design | `contract.wit`, `#[derive(Payload)]`, `guest!`'s conversion, every guest |
| N6, typed `ContractId<T>` | nested-values design, V6b | the derive, `fetch`, every guest |
| #207, agreement text | merged (282d446) | `Template`, `guest!`, the WIT |
| #219, static pinning | this note's S3, its own design | `guest!`'s code refs, the host's resolution, the build order |
| Guest SDK fold | its assessment, 2026-12-04 | `wit_bindgen::generate!` moves into `altcanton-contract` |
| **B1-B5 here** | this note | `#[template]`, `#[choice]`, `guest!`, `Ledger`, every guest |
| **B6 here** | this note | `scripts/tasks.nu`, `.github/workflows/ci.yml`, each guest's `Cargo.toml` |

The cut that was item 2 in the thread, typed contract ids, **is N6** and stays there. B1-B5 change
the macros N5 rewrites, so they are one stage built on N5, never beside it. B6 touches neither and
goes first.

## The target

`counter`'s `Increment` today, twelve lines:

```rust
#[derive(Payload)]
pub struct Increment;
#[altcanton_contract::choice]
impl Choice for Increment {
    type Tpl = Counter;
    type Result = ContractId;
    const CONSUMING: bool = true;
    fn controllers(&self, t: &Counter) -> Vec<Party> { vec![t.owner.clone()] }
    fn exercise(self, l: &dyn Ledger, t: Counter) -> Result<ContractId, String> {
        let next = Counter { owner: t.owner, count: t.count + 1 };
        Ok(ContractId(ac::create(l, &next)))
    }
}
```

After B1-B5 and N6:

```rust
#[derive(Payload)]
pub struct Increment;
#[choice(controller(owner))]
impl Choice for Increment {
    fn exercise(self, l: &Ledger, t: Counter) -> Update<ContractId<Counter>> {
        l.create(&Counter { count: t.count + 1, ..t })
    }
}
```

And the template:

```rust
#[template(signatory(owner), ensure(count >= 0, "count must be >= 0"))]
pub struct Counter { pub owner: Party, pub count: Int }
```

## B1. `#[choice]` reads the signature

`#[choice]` already derives `NAME`. It also fills in, when the author left them out:

- `type Tpl` from the type of `exercise`'s third parameter;
- `type Result` from `R` in a return type spelled `Update<R>` or `Result<R, _>`;
- `const CONSUMING: bool = true`, Daml's default. `#[choice(nonconsuming)]` makes it `false`.

An author may still write any of the three. Writing `CONSUMING` and the `nonconsuming` flag together
is a compile error naming both, and so is a written `Tpl` that differs from the parameter's type.
A return type the macro cannot read (an alias of its own, say) asks for `type Result` by name.
Each rejection gets a `tests/ui/` case.

## B2. Typed contract ids

N6. Recorded here only because B3's signatures assume it: `create` returns `ContractId<T>`, and
`exercise` takes `&ContractId<C::Tpl>`, so a choice on the wrong template fails to compile. If B3
lands before N6, the same signatures use the untyped `ContractId`, and N6 adds the parameter.

## B3. Methods on the ledger, `Update<T>` and `ensure!`

- The trait the host implements becomes `LedgerHost`, its payload-level methods named
  `create_payload`, `fetch_payload` and `exercise_payload`. Only `guest!`'s `HostLedger`, the probe
  guest and test mocks implement it.
- `pub type Ledger = dyn LedgerHost;` so a body takes `l: &Ledger`.
- An inherent `impl dyn LedgerHost + '_` carries the typed calls: `l.create(&tpl)`,
  `l.fetch(&cid)`, `l.exercise(&cid, choice)`, beside the existing `time`, `time_before`,
  `require_before`, `require_not_before` and `log`. `create` returns `Update<ContractId<T>>`, so a
  body's last line can be the create.
- `pub type Update<T> = Result<T, String>;` in the prelude. The error stays a `String`: the host
  already turns it into a rejection, and a typed error is a separate decision.
- `ensure!(cond, "fmt", args..)` returns `Err(format!(..))` when `cond` is false, Daml's `assertMsg`.
- The free functions `ac::create`, `ac::fetch`, `ac::exercise` go, and every caller moves. Nothing
  outside the repo uses them (CLAUDE.md, "A public interface is not gated here").
- The prelude gains `Party`, `ContractId`, `Ledger`, `Update`, `Template`, `Choice`, `Payload`,
  `template`, `choice` and `ensure`, so a guest needs one `use` line.

**As built in S2, the trait keeps its name.** Renaming it `LedgerHost` and aliasing
`Ledger = dyn LedgerHost` would have let a body write `l: &Ledger`, but it saves one word per body
at the cost of an alias whose `dyn` is hidden, and every existing `impl Ledger for ...` would have
moved too. So the trait stays `Ledger`, its payload-level methods are renamed `create_payload`,
`fetch_payload` and `exercise_payload` as planned, the typed calls sit on `impl dyn Ledger + '_`,
and a body takes `l: &dyn Ledger`, as before. Until N6, `create` returns `Update<ContractId>` and
`exercise` takes `&ContractId`. `l.archive::<T>(&cid)` joins them, for the implicit `Archive`.

## B4. Parties and preconditions on the struct

`#[template(..)]` on a **struct** generates its `#[derive(Payload)]` and its `impl Template`:

- `signatory(a, b)` and `observer(c)` name fields. A field of type `Party` contributes itself, a
  `Vec<Party>` or `Option<Party>` its elements. The generated code clones, so the author does not.
- `ensure(expr)` or `ensure(expr, "message")`. The expression sees the fields by name. Without a
  message the rejection quotes the expression's source text.
  The expression is typed: the macro pastes it into the generated `precond`, after
  `let Counter { owner, count } = self;`, so rustc checks it and a non-`bool` fails to compile.
  `ensure(Self::valid)` names a method `fn valid(&self) -> Update<()>` instead, for a rule long
  enough to want rust-analyzer's help, which is weaker inside an attribute.
  **As built, the macro rewrites each bare field name to `self.field`** rather than destructuring,
  because a destructured binding would be unused in a template whose rule reads one field and
  rustc would warn. The rewrite works by name, so a closure parameter that shares a field's name
  fails to compile; `docs/contract-language.md` says so.
- `agreement(expr)`, for #207's agreement text: `expr` is anything with `to_string()`, such as a
  `format!` over the fields.

`signatory(..)` must name at least one field, and a template with none is a compile error. A
`Vec<Party>` field can still be empty at run time, where the existing non-empty check rejects it.

`#[template]` on an `impl Template` block keeps today's meaning, for anything computed. The two
forms on one type are a compile error.

`#[choice(controller(..), observer(..))]` on the `impl Choice` block does the same for the party
functions. A bare name is a template field; `self.x` is a field of the choice argument, as Daml
lets a controller come from the choice's own arguments. A choice argument still carries its own
`#[derive(Payload)]`, because the attribute sits on the impl and cannot see the struct.

## B5. One macro per component

`guest! { module: "counter", templates: [..], choices: [..] }` emits what `module!("counter")`
emits today. A library crate such as `token-lib` has no `guest!` and keeps `module!`. A crate with
both is a compile error from the duplicate constant, which the `tests/ui/` case pins with a
readable message.

## B6. A guest registers itself

Each guest's `Cargo.toml` carries:

```toml
[package.metadata.altcanton]
guest = true
fixture = "counter"   # components only
```

`scripts/tasks.nu`'s `guests` and `components` read `cargo metadata --no-deps
--format-version 1` instead of two hand-kept lists, and CI's `fixtures` job reads the same metadata
with `jq` instead of `sed` over `tasks.nu`. The root `members` globs `example-contracts/*` and
`adversarial-guests/*`, so adding a guest means the crate itself and nothing else. A workspace member under `example-contracts/` or `adversarial-guests/` without the
`guest` key fails `just lint`, `just test-contracts` and `just build-contracts`, and so does a
cdylib guest without `fixture` and two components sharing one fixture name, so a forgotten or
copied line is loud. The glob reaches one level down: a crate at `example-contracts/group/foo` is
not a member, and no task sees it.

## B7. No `unsafe` in a guest's own code

A guest's own source may not use `unsafe`. A macro cannot inject a crate attribute, so the rule is
checked where the source is in hand: `check-guests` (`just lint`, `just build-contracts`) and
`altcanton-bundle verify` require `#![forbid(unsafe_code)]` at each guest's crate root, so a
vetted build's source carries it. Unsafe code generated by `guest!` and wit-bindgen must stay legal
under it, and that is measured before anything is built: rustc reports `unsafe_code` in some
macro expansions from other crates and not others. If the generated code trips it, B7 waits for
S4, which moves the bindings into `altcanton-contract`, where `unsafe` is allowed.
**Measured 2026-12-04 at fd16318:** `counter` under `#![forbid(unsafe_code)]` fails with four
errors, all inside the guest's own `wit_bindgen::generate!` as `guest!`'s export expands it: an
`unsafe` fn, an `unsafe` block, `export_name` and `link_section`. So B7 goes with S4, the fold, and is measured
again there, since the export macro will then expand from `altcanton-contract`. Admission and
the sandbox already contain a guest's `unsafe`; this rule is about reviewable source, not safety
of the host.

## B8. Testing a contract next to its source

`altcanton_contract::testing::MockLedger`, behind a `testing` feature, lets an author unit-test a
choice body natively, without building Wasm. It holds contracts seeded by the test, a settable
ledger time, and the transaction tree the body builds. Because B3's calls are generic over the
template and choice types, the mock runs a nested `l.exercise` itself: it decodes the target as
`C::Tpl`, asks for its controllers, and runs `C::exercise`. It applies Canton's one-level
authorization rule at each create, exercise and fetch, the same rule the interpreter applies, so a
test sees the authorization failure a holder-signed token would hit. Each example guest gains tests
in its own crate: the happy path, the precondition, and one authorization failure. The mock is a
convenience, not the authority: the execution crate's fixture tests and conformance stay the
proof, and one test there runs a scenario both ways and compares the trees, so the mock cannot
drift from the interpreter unnoticed.

**As built in S2, the mock holds no tree, and parity compares outcomes.** A test asserts on what
committed: the contracts created and archived, or the refusal and its cause. `mock_parity.rs`
compares exactly that, against the interpreter's tree read the same way, so a tree the mock does not
build would add nothing a test could read. The mock also follows the interpreter on which failures a
body may catch: a failed create and every authorization failure fail the command, and a nested
exercise that fails is undone. The independent review found both gaps in a first version.

## Staging

1. **S1 = B6**, PR #262. No guest's source or bytes change.
2. **N4, N5**, in their own thread; both merged (#259, c37cee4) before S1 opened.
3. **S2 = B1, B3, B4, B5, B8**, one PR on top of N5, migrating every guest to the new forms and
   giving each its own tests. The fixtures move once. `docs/contract-language.md` follows.
4. **N6**, typed ids, in the nested-values thread, using B3's call shapes.
5. **S3 = #219, dependencies pinned at build time**, Daml's static resolution, after N6. György
   added it to this work on 2026-12-04. Unlike B1-B8 it changes the ledger model: a guest's nested
   create and exercise name a package id fixed when the guest was built, not a module name the
   topology resolves, so it gets its own short design, approved before it is built. `build-contracts`
   and `altcanton-bundle` then build in dependency order, which B6's metadata can carry.
6. **S4 = the SDK fold**, after S3, so the fold moves the code-ref construction once, in its final
   shape. Each guest loses its `mod bindings;` and its wit-bindgen dependency. B7 lands here at the
   latest, sooner if the measurement allows it in S2.

S1 opened once the coordinator reported the open queue merged, and S2 follows S1.

## Sabotage rows to write and run

- B1's consuming default flipped to `false`: a test that exercises `Increment` and expects the old
  counter archived must redden.
- B4's `ensure` negated: `counter`'s negative-count create must stop being rejected, and a test
  must redden.
- B4's signatory list emptied for one field: the empty-signatories rejection must fire in a test.
- B6's metadata read returning no components: the `fixtures` job's "read no components" guard must
  fail, as the `sed` version's does today.
