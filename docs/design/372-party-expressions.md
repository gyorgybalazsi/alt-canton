# #372 — Expressions in the signatory, observer and controller shorthands

**Issue:** [#372](https://github.com/gyorgybalazsi/alt-canton/issues/372), accept expressions in
`#[template(signatory(..), observer(..))]` and `#[choice(controller(..), observer(..))]`.

**Status:** design, for György's decision. Q1 to Q6 (§9) carry a recommendation each. No build
starts until this document is merged.

**Sources.** The repository was read at `7e5fd09` (main), and the interface language build at
`interfaces-language-i2` (PR 410, open). Daml and Canton were read on 2026-12-10:

- the Daml Language Reference, https://docs.canton.network/appdev/reference/daml-language-reference
  (sections on signatories, observers, choices, choice observers, `this` and `self`);
- `DA/Internal/Template/Functions.daml` in `digital-asset/daml` `main`, the `IsParties` class;
- `digital-asset/canton` `3694e3f`,
  `community/daml-lf/interpreter/src/main/scala/com/digitalasset/daml/lf/speedy/AuthorizationChecker.scala`
  (`authorizeCreate`, `authorizeExercise`: `NoSignatories`, `NoControllers`) and
  `.../speedy/SBuiltinFun.scala` (`extractParties`).

**The rule is reimplement, never port**, and every departure is named in §7.

---

## 1. The problem

**A Daml author writes a party list as any expression; an alt-canton author can write only field
names in the shorthand.** Daml accepts

```haskell
choice Pay : ()
  with amount : Decimal
  controller if amount > limit then [owner, approver] else [owner]
```

and `signatory issuer, map fst holders` on a template. alt-canton's shorthands take field paths
only: `owner`, `terms.issuer`, and in a choice `self.to`. `party_list`
(`crates/altcanton-contract-macros/src/author.rs`) refuses anything else with "each controller is a
field name or a path into one". So the author of a conditional controller has to leave the
shorthand and write the whole method:

```rust
#[choice(nonconsuming)]
impl Choice for Pay {
    fn controllers(&self, t: &Account) -> Vec<Party> {
        if self.amount > t.limit { vec![t.owner.clone(), t.approver.clone()] } else { vec![t.owner.clone()] }
    }
    fn exercise(self, l: &dyn Ledger, t: Account) -> Update<()> { .. }
}
```

**Nothing is lost in what can be expressed**, because the hand-written method takes any Rust. What
is lost is the shape: the rule that says who may act moves out of the line that declares the
choice, and the reader has to find it in the impl. Daml keeps it on that line, and so should we.

**Who it affects:** contract authors. Nothing on the wire, in the store or in the protocol changes.
The guest exports `signatories`, `observers`, `controllers` and `choice-observers` already return
whatever list the guest computes, and the host already treats that list as a set
(`interp::party_set`, #382) and refuses an empty required list (`interp::required_parties`).

## 2. What Daml does

- **Each clause is a comma-separated list of expressions**, "each expression denoting a `Party` or
  collection thereof" (the reference, on `signatory`). The type class behind it is `IsParties`,
  with instances for `Party`, `[Party]` and `Optional Party` (`Functions.daml`). The clause's value
  is the concatenation of every item's parties.
- **The template's fields are in scope by name in every template clause, and `this` names the
  whole contract** ("Within the body of a template we implicitly define a local binding `this` to
  represent the data of the current contract"). Choice clauses see the template's fields and the
  choice argument's fields by name.
- **A choice argument may not share a name with a template field** (the reference: choice
  arguments "cannot share names with template parameters"). That rule is what lets Daml put both
  sets of names in scope bare without ambiguity.
- **`self`, the contract id, is in scope in a choice body but not in its controller or observer
  clause.** The #284 design settled that for alt-canton too: the controller rules get no id.
- **The clauses are pure.** They are ordinary Daml expressions, not `Update`s, so they cannot
  create, fetch or exercise. One can fail (`error`), which aborts the transaction.
- **Empty is refused at run time, not compile time.** Canton's engine checks
  `signatories.nonEmpty` on every create (`FailedAuthorization.NoSignatories`) and
  `actingParties.nonEmpty` on every exercise (`FailedAuthorization.NoControllers`), in
  `AuthorizationChecker.scala`. Observers and choice observers may be empty.
- **The value is a set.** `extractParties` (`SBuiltinFun.scala`) builds a `TreeSet`, so a party
  named twice counts once.

## 3. What alt-canton does today

| Shorthand | Accepts | Becomes |
|---|---|---|
| `#[template(signatory(..))]`, `observer(..)` | `field`, `field.nested` | `Parties::extend_into(&self.field, ..)` per item, in `fn signatories(&self)` / `fn observers(&self)` |
| `#[template(ensure(..))]`, `agreement(..)` | **any expression** | the expression with every bare template field rewritten to `self.field` (`rewrite_fields`) |
| `#[choice(controller(..))]`, `observer(..)` | `field`, `field.nested` (the template's), `self.field...` (the argument's) | `extend_into(&__tpl.field, ..)` or `extend_into(&self.field, ..)` per item, in `fn controllers(&self, __tpl: &Self::Tpl)` |

`Parties` (`crates/altcanton-contract/src/lib.rs`) is implemented for `PartyId`, `Vec<PartyId>`,
`Option<PartyId>` and `BTreeSet<PartyId>`, so a field of any of those types can be named.

The host half already matches §2: the exports run in `Mode::Pure`, where any ledger call traps;
the result is read as a set; an empty signatory or controller set is rejected as
"`Controllers` on `<code ref>` returned no parties"; and the export is metered against the
transaction's fuel like any other guest call. **So the whole change is in the two proc macros,
plus a few `Parties` impls.**

## 4. Why a choice is the hard half

**`#[template]` can rewrite bare names because it sees the struct.** The attribute sits on the
struct, so it knows the field list and rewrites `count` to `self.count` and nothing else. That is
how `ensure` takes any expression today.

**`#[choice]` sits on an `impl Choice for X` and sees only tokens.** It does not see the template's
struct, which may live in another module or another crate (`ticket` uses `ticket-lib`'s templates),
and a proc macro runs before name resolution, so it cannot ask what `owner` means. In
`controller(if big { owner } else { approver })`, `big`, `owner` and `approver` could each be a
template field, a constant, a function or a name the expression binds itself. The path form works
today only because it is narrow: a bare root there can only be a field.

The issue lists three ways out. A fourth was considered.

- **(a) Name the contract.** In an expression, the template is `this` and the argument is `self`,
  as in Daml (`this`) and in the choice body (`self`). Bare names are not rewritten in an
  expression. The path form keeps its bare names.
- **(b) Have `#[template]` export its field list** for `#[choice]` to read. A proc macro can only
  pass tokens to another through a generated `macro_rules!`, which `#[choice]` would invoke by the
  template's path. That needs `#[macro_export]` for a template in another module or crate, and B7
  (the contract boilerplate design) forbids a guest library from exporting a macro, because one could
  carry `unsafe` past `#![forbid(unsafe_code)]`; `check-guests` and `altcanton-bundle verify` refuse
  the text `macro_export` in guest source. The macro would also need the template's path before
  `type Tpl` resolves, which today is read from `exercise`'s third parameter as written, an alias
  included. **Not feasible without weakening B7.**
- **(c) Leave the shorthand as it is** and document the hand-written method. Costs nothing and
  leaves the problem of §1.
- **(d) Rewrite every free lowercase name to a template field.** The macro would find the names the
  expression binds itself (closure parameters, `let`, `match` and `if let` patterns), treat every
  other bare lowercase identifier as a field, and rewrite it to `this.field`, so a wrong guess fails
  with rustc's "no field `x` on type `&Account`". It reads most like Daml. But it is a guess about
  Rust syntax made without a parser's scope: a struct literal's shorthand `Pay { owner }`, a type
  after `as` (`as u64`), a lowercase `const` or `static`, and names bound inside a macro's tokens
  (`matches!(x, Some(owner))`) are each a case to get right, and a missed case is a confusing
  error or, for a lowercase constant that shares a field's name, a silently different meaning.

**We recommend (a)** (Q1). It is the one form whose meaning a reader can see without knowing the
template: `this.limit` is the contract's, `self.amount` the argument's, and anything else means
what it means in Rust. It also matches the interface design (`docs/design/264-interfaces.md`, I2),
whose interface-choice sketch writes `controller(this.view()?.owner)`.

## 5. The design

### E1. A clause item is a field path or an expression

Each comma-separated item of `signatory(..)`, `observer(..)` and `controller(..)` is parsed as a
Rust expression, as today.

- **A field path** is what today's `party_list` accepts: a bare identifier, or a chain of `.field`
  accesses rooted at one, or in a choice at `self`. It generates **exactly today's tokens**, so
  every guest that uses only paths compiles to the same bytes (the acceptance criterion's fixture
  check).
- **Anything else is an expression.** It generates
  `Parties::extend_into(&(<expr>), &mut __parties);` after the rewrite E2 or E3 names.

Items mix freely, as in Daml: `controller(owner, if self.urgent { Some(this.approver.clone()) } else { None })`
is two items, one path and one expression. The list keeps its order and is read as a set by the
host, as today.

### E2. In `#[template]`, bare fields are rewritten, as in `ensure`

An expression item in `signatory(..)` or `observer(..)` goes through `rewrite_fields`, the function
`ensure` and `agreement` already use. So `signatory(if co_signed { vec![issuer.clone(), owner.clone()] } else { vec![issuer.clone()] })`
reads the template's own `co_signed`, `issuer` and `owner`.

`this` is accepted in a template clause too and means `self` (Q2), so the contract has one name in
every party clause of both macros. **`self` stays refused in a template's party clauses**, as
`author_self_on_template` refuses it today (Q6): in a party clause `self` means the choice
argument, and a template has none, so a `self` there is most likely a clause copied from a choice.
The macro refuses any `self` token in a template party item, path or expression, with a message
naming `owner` and `this.owner`. `ensure` and `agreement` keep accepting `self`, as today. The macro rewrites the token `this` to `self`; a template with a field
named `this` keeps `this.this` meaning that field, because a name after a `.` is never rewritten.

`rewrite_fields` works by name, not by scope (its own doc comment says so), so a closure parameter
or pattern binding that shares a field's name is rewritten too. That rewrite never yields valid
code (`|self.owner|` and `Some(self.owner) =>` are syntax errors), so the limit costs a compile
error, never a changed meaning. The rustdoc names it, as it does for `ensure`.

### E3. In `#[choice]`, `this` is the template and `self` the argument

An expression item is placed in

```rust
fn controllers(&self, __tpl: &Self::Tpl) -> Vec<Party> {
    let this: &Self::Tpl = __tpl;
    let mut __parties = Vec::new();
    Parties::extend_into(&(<expr>), &mut __parties);
    __parties
}
```

with the expression's tokens unchanged. `this` is bound only when some item is an expression, so a
path-only choice keeps today's body. A path item may also be rooted at `this` (`controller(this.owner)`,
rewritten to `__tpl.owner`), so an author can use one spelling everywhere; the bare form stays
because every existing guest uses it.

A bare name in an expression means what it means in Rust. When the author meant a template field,
rustc reports E0425, "cannot find value `owner` in this scope". When the choice argument has a
field of that name, rustc's own help adds (checked with rustc 1.100.0, the pin) "you might have meant to use the available field:
`self.owner`". The rustdoc for `#[choice]` and the book say, next to the first example, that a
template field in an expression is `this.field` (Q3).

### E4. `Parties` for references and arrays

`if c { this.owner } else { this.approver }` moves a field out of a borrowed contract, which rustc
refuses (E0507). Daml has no such problem, because its values are immutable and shared. So that a
branch can name a field without `.clone()`, `altcanton-contract` adds

```rust
impl<T: Parties + ?Sized> Parties for &T { .. }
impl<T: Parties, const N: usize> Parties for [T; N] { .. }
```

which make `if c { &this.owner } else { &this.approver }` and `[&this.owner, &this.approver]`
legal. **The existing `Vec<PartyId>`, `Option<PartyId>` and `BTreeSet<PartyId>` impls stay as they
are**, so no code that compiles today changes. Branches that yield lists of different lengths use
the clone form, `if big { vec![this.owner.clone(), this.approver.clone()] } else { vec![this.owner.clone()] }`;
a slice of references (`&[&this.owner][..]`) does not work there, because the array is a
temporary that dies at the end of its branch (E0716). The expression runs once per exercise, so
the clones cost nothing that matters. All three forms were compiled with rustc 1.100.0 against a
stand-in `Parties` before this was written. Q4 asks whether to generalise the collection impls
instead.

### E5. What the expression may do

- **No ledger.** The generated method takes no `&dyn Ledger`, so the expression has none to call.
  A helper that reaches one some other way still runs in `Mode::Pure`, where the host traps every
  ledger import (`host.rs`). This is unchanged.
- **No contract id.** `self_id` is not in scope, as #284 decided and as Daml has it.
- **It may fail by panicking.** `controllers` returns `Vec<Party>`, not a `Result`, so a fallible
  step is written `unwrap_or` or `expect`. A panic traps the guest and aborts the transaction, as
  Daml's `error` aborts it. Q5 asks whether the four methods should return `Result` instead; we
  recommend not in this issue.
- **An empty answer is refused at run time** for signatories and controllers, as Canton does
  (`required_parties`, "returned no parties"). The compile-time refusal of an empty
  `signatory()` or `controller()` stays: it catches a list with no items, which is never meant.
  An expression that evaluates to an empty list is caught only at run time, as in Daml.
- **It is metered.** The four exports already charge the transaction's fuel, so an expensive
  expression costs what any guest code costs.

### E6. Error messages

`party_list`'s refusal goes away for choices and templates alike, because every expression is now
accepted. What the macros still refuse, with their compile-fail cases:

| Case | Message (the build settles the wording) |
|---|---|
| `controller()` / `signatory()` with no item | unchanged: names at least one party |
| an item that does not parse as an expression (`controller(let x = 1)`) | syn's parse error, at the item |
| `self` in a `#[template]` party clause | as today, plus the new spelling: the template's fields are `owner` or `this.owner`; `self` is a choice's argument |

`author_self_on_template` keeps its case and gains the new wording; the build reads the
`TRYBUILD=overwrite` diff, as CLAUDE.md asks.

### E7. Interface choices

PR 410 (#264 I-2, open) gives interface choices no party shorthand: they write
`fn controllers(&self, this: &Iface<dyn I>) -> Update<Vec<Party>>` by hand, and
`interface_choice_items` refuses `controller(..)`. Its parameter is already named `this`. Once 410
merges, stage S3 adds the same `controller(..)` and `observer(..)` shorthand there, with `this` as
the interface value and `self` as the argument, and with `?` allowed because the method returns
`Update`. That makes the I2 sketch's `controller(this.view()?.owner)` real.

## 6. Build stages

Each stage is one PR against main, with its CHANGELOG entry, its rustdoc and its book change.

- **S1, templates.** E1 and E2 in `template_struct`, the `this` rewrite, the two `Parties` impls
  of E4, compile-fail and pass cases, a template in `crates/altcanton-contract/tests/pass/` with a
  conditional signatory, and the book's contracts chapter. Fixtures unchanged, checked by counting
  `Compiling` lines and comparing hashes, as CLAUDE.md describes.
- **S2, choices.** E1 and E3 in `choice_items`, the conditional-controller test of §8, compile-fail
  cases for the remaining refusals, and the rustdoc for `#[choice]`.
- **S3, interface choices** (blocked by PR 410's merge). E7.

S1 and S2 are small and touch one file each in `altcanton-contract-macros`; they may ship as one PR
if György prefers. Each is a well-specified build that fits a night shift.

## 7. Departures from Daml

1. **A choice names the template's fields as `this.field`, not bare** (E3). Bare names stay
   available in the field-path form. Reason: §4, a proc macro on a choice cannot know the fields.
2. **A choice argument may share a name with a template field.** Daml refuses that; here the two
   are told apart by `this.` and `self.`, so nothing is ambiguous. We do not add the refusal.
3. **A clause cannot fail with a message.** Daml's `error` aborts with an interpretation error; a
   panic here traps the guest, which also aborts the transaction, under a different error kind
   (`ExErr::Trap`, not `Reject`). Q5.
4. **A clause is given once** (`once` in `author.rs`). Daml lets `observer` repeat and concatenates.
   Unchanged by this design: a second clause is refused with "list every party in one argument",
   which loses nothing now that one clause can hold any expression.
5. **Unchanged from today:** a party that is both signatory and observer stays in both lists
   (`party_set`'s documented departure).

## 8. Tests

- **The conditional controller, both branches** (the issue's criterion). A test crate under
  `crates/altcanton-contract/tests/` defines `Account { owner, approver, limit }` and
  `Pay { amount }` with `controller(if self.amount > this.limit { vec![this.owner.clone(), this.approver.clone()] } else { vec![this.owner.clone()] })`,
  and runs it on `MockLedger`, which applies the interpreter's controller rule natively:
  below the limit, `owner` alone succeeds and `approver` alone is refused; above it, `owner` alone is
  refused and `owner` with `approver` succeeds. It also calls `controllers` directly and compares
  the list, so the test does not rest on the mock alone.
- **The same for a conditional signatory** on `create`, both branches.
- **A mixed list** (a path item and an expression item) yields both items' parties.
- **Fixture bytes:** S1 and S2 leave every committed fixture unchanged. CI's `fixtures` job checks
  it; the PR also records the local `Compiling <name>-guest v` count and the hashes.
- **Sabotage rows** (S2): make the expression branch generate the path form's tokens (the
  conditional test must fail to compile, or fail); drop the `let this` binding (every expression
  case fails); swap `>` for `>=` in the test's guard and run the boundary amount (the row over a
  comparison boundary that CLAUDE.md asks for, to prove the test reads the expression and not a
  constant).

No interpreter test is added. The host path does not change, and `mock_parity.rs` already pins the
mock's controller rule to the interpreter's. Adding a guest fixture for one choice would move the
fixture set for no new coverage of the host.

## 9. Questions for György

**Q1. How does a choice expression name the template?**
(a) `this.field` for the template, `self.field` for the argument, bare names only in the field-path
form; (b) the template exports its fields (needs B7 weakened); (c) no change, document the
hand-written method; (d) rewrite every free lowercase name to a template field.
**Recommend (a)**: readable without the template in view, sound, and the interface design's
spelling. (d) is closer to Daml's look but guesses at Rust scope in a macro.

**Q2. Should `this` also work in template clauses (meaning `self`)?**
**Recommend yes**, so the contract is `this` in every clause, as in Daml. `self.` keeps working.

**Q3. Is rustc's "cannot find value `owner`" an acceptable error for a bare template field in a
choice expression?** The macro cannot tell a field from a mistyped local (§4).
**Recommend yes**, with the rustdoc and the book saying `this.field` next to the first example.

**Q4. `Parties` for references and arrays only, or generic collections too?**
Generic `Vec<T: Parties>`, `Option<T>` and `BTreeSet<T>` would let `vec![&this.owner]` work, but
replace impls every guest uses and may move fixture bytes.
**Recommend references and arrays only** (E4); generalise later if authors ask.

**Q5. Should `controllers`, `choice_observers`, `signatories` and `observers` return
`Result<Vec<Party>, String>`, so a clause can fail with a message (Daml's `error`)?**
That changes the `Template` and `Choice` traits and every hand-written impl, though not the WIT,
whose exports already return `result`.
**Recommend not in this issue.** A panic already aborts. File it as its own issue if wanted.

**Q6. Keep refusing `self` in a template's party clauses (E2, E6)?**
`ensure` accepts `self.count`, so accepting it in `signatory(..)` too would be consistent with
`ensure`; refusing it keeps `self` meaning the choice argument in every party clause.
**Recommend keep refusing**, as today: `this` covers the contract, and the refusal catches a clause
copied from a choice.

## 10. Acceptance criteria

From the issue, for option (a):

- `#[choice(controller(..))]` and `observer(..)` accept any expression over `this` (the template)
  and `self` (the argument) whose type implements `Parties`, such as a conditional controller list.
  `#[template(signatory(..), observer(..))]` accept any expression over the template's fields,
  bare or through `this.`; `self` stays refused there.
- Existing field-path forms compile unchanged, and every committed guest fixture's bytes are
  unchanged.
- A test exercises a choice with a conditional controller and checks that each branch authorizes
  the right party and refuses the other (§8).
- The `tests/ui/` cases are updated and the `TRYBUILD=overwrite` diff is read. A refusal that
  remains names the accepted forms.
- The `#[choice]` and `#[template]` rustdoc (`crates/altcanton-contract-macros/src/lib.rs`) and the
  book's contracts chapter (`docs/book/src/concepts/contracts.md`) describe the accepted forms,
  `this` and `self`, and the bare-name limit of E3.
- S3 only: an interface choice takes `controller(..)` and `observer(..)` with `this` as the
  interface value.
