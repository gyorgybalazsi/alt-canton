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
| #207, agreement text | open PR | `Template`, `guest!`, the WIT |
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
- `agreement("..")` if #207 has merged by then, with `{field}` substitution as #207 defines it.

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

`scripts/tasks.nu` builds its `guests` and `components` tables from `cargo metadata --no-deps
--format-version 1` instead of two hand-kept lists, and CI's `fixtures` job reads the same metadata
with `jq` instead of `sed` over `tasks.nu`. The root `members` globs `example-contracts/*` and
`adversarial-guests/*`, so adding a guest means the crate itself and nothing else. A workspace member under `example-contracts/` or `adversarial-guests/` without the
`guest` key fails `just lint` and `just build-contracts`, so a forgotten line is loud.

## Staging

1. **S1 = B6.** Now, on a local branch. No guest's source or bytes change.
2. **N4, N5**, in their own thread.
3. **S2 = B1, B3, B4, B5**, one PR on top of N5, migrating every guest to the new forms. The
   fixtures move once. `docs/contract-language.md` follows.
4. **N6**, typed ids, in the nested-values thread, using B3's call shapes.
5. **S3 = the SDK fold**, after #219 is decided, as its assessment proposed. Each guest loses its
   `mod bindings;` and its wit-bindgen dependency.

No PR opens until the coordinator reports the open queue merged.

## Sabotage rows to write and run

- B1's consuming default flipped to `false`: a test that exercises `Increment` and expects the old
  counter archived must redden.
- B4's `ensure` negated: `counter`'s negative-count create must stop being rejected, and a test
  must redden.
- B4's signatory list emptied for one field: the empty-signatories rejection must fire in a test.
- B6's metadata read returning no components: the `fixtures` job's "read no components" guard must
  fail, as the `sed` version's does today.
