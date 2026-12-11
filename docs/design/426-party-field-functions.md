# #426 — Daml-style party field functions: research report

**Issue:** [#426](https://github.com/gyorgybalazsi/alt-canton/issues/426), whether `#[template]`
should generate one function per party field, so that `signatory`, `observer` and `controller`
read as Daml's do.

**Status:** research report, decided by György on 2026-12-11. Q1: drop the generated functions,
as recommended. Q2: keep #372's stage S2b, the refusal of a choice argument that shares a field
name with its template, so #372 is built exactly as designed. No implementation follows from
this issue.

**Sources.** alt-canton was read at `09cb2af` (main). The prototype is the throwaway branch
[`prototype-party-field-functions-426`](https://github.com/gyorgybalazsi/alt-canton/tree/prototype-party-field-functions-426)
(`f3ac943`), which must never merge. Daml was read on 2026-12-11 in `digital-asset/daml` at
`430a2e5` (main, 2026-12-10):

- `sdk/compiler/damlc/daml-opts/daml-opts/DA/Daml/Options.hs`, `xExtensionsSet`, the GHC
  extensions every Daml module compiles with;
- `sdk/compiler/damlc/tests/daml-test-files/ChoiceShadowing.daml` and its
  `ChoiceShadowing.EXPECTED.desugared-daml`, the compiler's golden output for a template and a
  choice;
- the Daml Language Reference,
  https://docs.canton.network/appdev/reference/daml-language-reference.

Every measurement below used rustc 1.100.0, the pin.

---

## 1. The answer in short

- **Daml's `signatory owner` is not a field function applied to the contract.** The compiler
  binds every field of the contract as a local name and evaluates the clause in that scope (§2).
  `#[template]` already does the same, by rewriting a bare field to `self.field`.
- **The generated functions work.** The prototype compiles in a `no_std`,
  `#![forbid(unsafe_code)]` guest for `wasm32-unknown-unknown`, in `signatory`, `observer`,
  `controller` and a choice's `observer`, and native tests show each clause returns the right
  parties (§3).
- **They add nothing a reader or rust-analyzer lacks today, and they cost something.**
  rust-analyzer already resolves `owner` in `#[template(signatory(owner))]` and in
  `#[choice(controller(owner))]` to the field's declaration (measured, §5 Q6). The functions
  move 7 of the 10 committed fixtures, break a choice on a hand-written template, and bring three
  new compile errors and one silent precedence (§5 Q3).
- **They do not solve #372's hard half.** A `#[choice]` still cannot tell whether a bare name in
  an expression is a template field (§5 Q4). #372's `this.owner` stays the shorter and clearer
  spelling.
- **Recommendation: drop** (§6). #372's build needs no change from this issue.
- **A finding for #372's stage S2b:** Daml's compiler accepts a choice argument that shares a name
  with a template field, and the argument wins (its test silences the `ambiguous-fields`
  warning, so a default build may warn). The language reference says the opposite (§2,
  §7 Q2).

## 2. What Daml does

**Field selectors exist, but the clauses do not use them.** Daml compiles with
`DuplicateRecordFields`, `DisambiguateRecordFields` and `RecordWildCards` on, and does not turn
off GHC's `FieldSelectors` (`xExtensionsSet`), so a record field `owner` is also a function
`owner : T -> Party`, ambiguous when two records in scope share the name. The record dot syntax
(`cash.owner`) goes through generated `GetField` instances instead.

**A template clause binds the fields as locals.** The golden desugaring of

```haskell
template T with
    p : Party
    p2 : Party
  where
    signatory p
    observer [p, p2]
```

is

```haskell
instance DA.Internal.Desugar.HasSignatory T where
  signatory this@T {..}
    = DA.Internal.Desugar.toParties (p)
instance DA.Internal.Desugar.HasObserver T where
  observer this@T {..}
    = DA.Internal.Desugar.toParties ([p, p2])
```

`this@T {..}` is a record wildcard pattern: it binds `this` to the contract and every field, `p`
and `p2`, as a local variable. The `p` in `toParties (p)` is that local, not the selector. So
"field names are functions" is not how Daml reads `signatory owner`; "field names are in scope" is.

**A choice clause binds both records.** In the same file, `choice Call with p : Party` and
`controller p2` desugar to

```haskell
\ this@T {..}
  -> DA.Internal.Desugar.bypassReduceLambda
       \ arg@Call {..}
         -> let _ = this in
            let _ = arg in DA.Internal.Desugar.toParties (p2)
```

The template's fields are bound first and the choice argument's inside them, so **where the two
share a name, the argument's wins**.

**Shared names compile.** `ChoiceShadowing.daml` is that case: the template and the choice both
have a field `p`. Its header says "Check that name shadowing is allowed in choices, and that the
argument takes precedence over the template", and its script asserts the new contract takes the
argument's `p`. The language reference, read the same day, says instead "A template parameter
can't have the same name as any choice arguments inside the template". The file turns off
`-Wambiguous-fields` (`{-# OPTIONS_GHC -Wno-ambiguous-fields #-}`), so a default build may warn on
the case, but it compiles. We could not run `damlc` here, so the compiler's own test is the
stronger evidence; it is at `main`.

## 3. The prototype

The branch changes `crates/altcanton-contract-macros/src/author.rs` only:

- `#[template]` emits, for every field, an associated function without a receiver, with the
  field's visibility and the field's span:

  ```rust
  impl Cash {
      #[allow(dead_code)]
      pub fn owner(this: &Self) -> &Party { &this.owner }
      // one per field
  }
  ```

- A bare name in a party clause calls it: `Self::owner(self)` in a template,
  `<Self::Tpl>::owner(__tpl)` in a choice, which reaches the template's function through the
  choice's associated type, so the choice needs no field list and no exported macro (B7 holds).
  `terms.issuer` becomes `&Self::terms(self).issuer`.
- A function path (`TicketOffer::buyer`, `crate::terms_issuer`) is applied to the contract, which
  is Daml's reading of `signatory owner` taken literally.

`prototype-426/guest/src/pass.rs` on the branch holds the ticket model's `Cash`, `TicketOffer`
and `TicketAgreement` with `Transfer` and `Accept`, using all three forms, plus an
`Option<Party>` field and a nested record. It builds as a component for `wasm32-unknown-unknown`
under `#![forbid(unsafe_code)]` and `no_std`, and its two native tests compare each generated
`signatories`, `observers`, `controllers` and `choice_observers` against the expected parties;
both pass.

One adjustment was needed: the function returns `&Party`, and the clause code takes a reference
of what it is given, so `Parties` was asked for `&PartyId` (E0277 in `counter`). The prototype
passes the function's result without the extra `&`. #372's E4 adds `impl Parties for &T`, which
would remove the need.

## 4. Side by side

The issue asks for one real template and two of its choices against its Daml original. The
ticket model's Daml (`daml/daml/Main.daml` in canton-event-graph-demo) has no template with two
choices, so the comparison takes two of its templates, each with its one choice, against that
original, and then `market`'s `Listing` for one template with two choices, whose Daml column is
our own translation. Only the party clauses differ between the alt-canton columns.

**`Cash` and `Transfer`**

| | Template | Choice |
|---|---|---|
| Daml | `signatory issuer` / `observer owner` | `nonconsuming choice Transfer … controller owner` |
| alt-canton today | `#[template(signatory(issuer), observer(owner))]` | `#[choice(nonconsuming, controller(owner))]` |
| #372 (merged design) | the same, or `signatory(this.issuer)` | the same, or `controller(this.owner)` |
| Functions, bare | `#[template(signatory(issuer), observer(owner))]` | `#[choice(nonconsuming, controller(owner))]` |
| Functions, by path | `#[template(signatory(Cash::issuer), observer(Cash::owner))]` | `#[choice(nonconsuming, controller(Cash::owner))]` |

**`TicketOffer` and `Accept`**

| | Template | Choice |
|---|---|---|
| Daml | `signatory organizer` / `observer buyer` | `choice Accept … controller buyer` |
| alt-canton today | `#[template(signatory(organizer), observer(buyer))]` | `#[choice(controller(buyer))]` |
| #372 | the same, or `this.organizer`, `this.buyer` | the same, or `controller(this.buyer)` |
| Functions, bare | unchanged text | unchanged text |
| Functions, by path | `signatory(TicketOffer::organizer), observer(TicketOffer::buyer)` | `controller(TicketOffer::buyer)` |

**One template with two choices, `market`'s `Listing`**, where one controller comes from the
choice argument. It has no Daml original; the Daml column is our translation.

| | `Resell` | `Settle` |
|---|---|---|
| Daml | `controller seller` | `controller seller, buyer` (`buyer` is the argument's) |
| alt-canton today | `controller(seller)` | `controller(seller, self.buyer)` |
| #372 | `controller(seller)` or `controller(this.seller)` | `controller(this.seller, self.buyer)` |
| Functions, bare | `controller(seller)` | `controller(seller, self.buyer)` |
| Functions, by path | `controller(Listing::seller)` | `controller(Listing::seller, self.buyer)` |

**What the tables show.** For a plain field the bare form is already Daml's text, and the
function design leaves the text as it is: only the generated code changes. The path form is
longer than both. Where the clause is more than a field, a conditional controller for instance,
#372's `if self.amount > this.limit { .. }` is the form that reads; the functions would write it
`Account::limit(this)`, which no reader prefers to `this.limit`.

## 5. The issue's six questions

**Q1. Shape.** Three shapes were tried.

- **Free functions** (`fn owner(this: &Cash) -> &Party` beside the template) cannot work in
  general: two templates with an `owner` field in one module emit two `fn owner`, which rustc
  refuses as E0428, "the name `owner` is defined multiple times" (case `c1`). `ticket-lib`
  already has that pair: `Cash` and `TicketAgreement` both have `owner`, and four of its
  templates have `organizer`.
- **A generated module per template** (`mod cash { pub fn owner(..) }`) avoids E0428 but needs a
  module name derived from the type, which collides with the author's own items, and a choice
  would have to derive that module's path from `type Tpl`, which fails for an alias. Not tried
  further.
- **Associated functions without a receiver** (`Cash::owner(&c)`) are the one shape that works:
  no clash between templates, reachable from a choice as `<Self::Tpl>::owner`, and no method
  syntax added (`c.owner()` stays an error). This is the prototype.

The spelling closest to Daml's `signatory owner` stays the bare `signatory(owner)`, which is
today's text.

**Q2. Which fields.** The prototype generates one function per field, of any type, because a
proc macro sees a type only as written: `type Owner = Party` would hide a party field from a
filter on `Party`. `Option<Party>`, `Vec<Party>` and `BTreeSet<Party>` fields work through the
existing `Parties` impls (the pass case's `witness: Option<Party>`). A nested record works as
`terms.issuer`, a field access after the call. Daml's composition (`owner . account`) has no Rust
equivalent short of a closure, which is #372's expression form, `this.account.owner`.

**Q3. Naming and hygiene.** Proc-macro hygiene does not help: an item a proc macro emits resolves
at the call site under every stable span (`Span::mixed_site()` hides only locals, labels and
`$crate`), so a generated `fn owner` can always meet an author's name. Each case below is on the
branch under `prototype-426/cases/`, built for `wasm32-unknown-unknown`:

| Case | Result with the functions | Today |
|---|---|---|
| `c1` two templates with `owner`, free functions | E0428 "the name `owner` is defined multiple times" | no item, no clash |
| `c2` the author's own `impl Cash { fn owner(&self) }` | E0592 "duplicate definitions with name `owner`", pointing at the field, and E0034 "multiple applicable items in scope" at the clause | compiles |
| `c3` the author's trait `Holder { fn owner(this: &Self) }` implemented for `Cash` | compiles; `Cash::owner` now names the generated function, and the trait's is reachable only as `<Cash as Holder>::owner` (a test pins both) | `Cash::owner` named the trait's |
| `c4` fields named `signatories` and `from_fields` | compiles; the SDK calls the traits through generic bounds, which inherent functions cannot shadow | compiles |
| `c5` a choice argument with a field `owner`, on a template with `owner` | compiles; bare `owner` is the template's, `self.owner` the argument's (a test pins both) | the same |
| `c6` a misspelt `isuer` / `ownr` | E0599 "no associated function or constant named `isuer` found for struct `Cash`", with "there is an associated function `issuer`" | E0609 "no field `isuer` on type `&Cash`", with "a field with a similar name exists" |
| `c7` a choice on a hand-written `impl Template for Ticker` | E0599 "no associated function or constant named `owner` found for struct `Ticker`" | compiles (`adversarial-guests/probes` does this) |
| `c8` a private field named in a choice in another module | E0624 "associated function `issuer` is private" | E0616 "field `issuer` of struct `Cash` is private" |

`c3` is the only silent change: a guest whose own code calls `Cash::owner(..)` meaning its trait
function would call the generated one, with no error where the signatures agree. `c7` breaks a
committed guest: `probes` stops compiling, so the bare form in a choice would need a fallback to
`__tpl.owner`, which is today's code.

**Q4. Choices.** The functions are reachable from a choice by path, `<Self::Tpl>::owner(__tpl)`,
with nothing exported (B7 holds), and the prototype does it. But that is no gain: today's path
form already reaches the field as `__tpl.owner` without knowing the field list. What #372 could
not do is let a bare name inside an *expression* mean a template field, and the functions do not
change that. In `controller(if big { owner } else { approver })` the macro still cannot tell a
template function from a local, a constant or a free function, and if `owner` did resolve to the
function, the expression would hold a function where a party is expected. Daml gets this by
binding the fields as locals (§2), which needs the field list the choice does not have (#372 §4,
option (b)).

**Q5. Interaction with #372's `this` and `self`, and its Q7.** The functions neither worsen nor
remove the shared-name problem. In the path form a bare name is the template's field with or
without them (`c5`); in Daml the argument's would win (§2). That precedence is opposite to
Daml's, today and under #372, and the refusal #372 calls S2b is what keeps an author from meeting
it. But S2b was adopted as "Daml's rule", and Daml's compiler does not refuse (§2). §7 Q2 asks
whether to keep it as a deliberate departure.

**Q6. Cost.**

- **Fixtures.** The ten components were rebuilt with the recipe of `just build-contracts`
  (`prototype-426/build.sh`); on main every hash matches the committed fixture. With the
  functions, `counter`, `disclosure`, `iou`, `market`, `ticket`, `token` and `token_1_1` change;
  `asset` and `iface_probe` do not; `probes` fails (`c7`). The functions alone, with the clauses
  unchanged, give the same seven hashes, so it is the extra items, not the calls. In `counter`
  261 bytes differ, at the same size, and the strings show the data section's constants in
  another order: the code is the same and the layout moved. Each of those seven
  guests would get a new package id, and so need a new vetting, a cost to deployments for no
  change in behaviour.
- **`schema()`.** Unchanged: the schema comes from `#[derive(Payload)]`, and associated functions
  are not part of it.
- **Compile errors.** Slightly different, not better (Q3, `c6`, `c8`), plus three new ones (E0592,
  E0034, E0599 on hand-written templates).
- **rust-analyzer.** The issue's premise was that nothing in an attribute can be followed. That
  is not so today. A `rust-analyzer lsif` dump, read with `prototype-426/lsif_defs.py`, resolves every party
  name in both attributes to the field's declaration, on main and on the prototype alike. Main's
  macro refuses `pass.rs`'s function paths, so the main dump is of
  `prototype-426/guest/src/main_compatible.rs`, the same guest with only bare names and
  `terms.issuer`; the prototype's dump is of `pass.rs`. In both, `#[template(signatory(issuer, terms.issuer),
  observer(owner, witness))]` resolves `issuer`, `terms`, `owner` and `witness` to their fields,
  and the `Transfer` choice's `controller(owner)` resolves `owner` to `Cash`'s field.
  The macro keeps the author's spans, and rust-analyzer maps through them.

## 6. Recommendation: drop

**Do not generate party field functions.** The reasons, in order of weight:

1. **Daml's look comes from binding fields as names, not from functions** (§2), and
   `#[template]` already binds them (the path form and `rewrite_fields`). The function design
   changes no clause's text.
2. **The motivation is already met.** rust-analyzer follows a party name in either attribute to
   its field today (Q6).
3. **It does not help the choice half of #372** (Q4), which is the hard part.
4. **It costs:** a new package id for every guest that uses `#[template]`, a broken hand-written
   template case, two new collision errors, and one silent change of meaning (`c3`).

"Adopt only for templates" is the same answer: a template clause already reads like Daml's, and
the functions would change its generated code and its fixture bytes, not its text.

**For #372:** no change to S1, S2 or S3. S2b is affected by the Daml finding only, §7 Q2.

**If the point-free form is ever wanted** (`signatory(Cash::issuer)`, or a user function
`observer(crate::auditors)`), it needs no generated items: #372's expression form already writes
`crate::auditors(this)`, and a clause item that is a path with `::` could be applied to the
contract by the macro alone, without touching `#[template]`. We do not recommend it now; nobody
has asked for it.

## 7. Questions for György

**Q1. Drop the generated functions?**
(a) Drop, as §6 recommends; close #426 when this report merges.
(b) Adopt the associated-function shape for templates and choices, accepting the fixture moves
and the `c2`, `c3`, `c7` cases.
(c) Adopt only the point-free clause item (§6, last paragraph), with no generated functions.
**Recommend (a).**

**Q2. #372 stage S2b refuses a choice argument that shares a field name with its template, as
"Daml's rule". Daml's compiler accepts it and lets the argument win (§2). Keep S2b?**
(a) Keep the refusal, named in #372's design as a departure from Daml's compiler that matches its
language reference. alt-canton's bare names resolve to the template, the opposite of Daml's
precedence, so a refusal keeps an author coming from Daml from meeting either reading.
(b) Drop S2b and document that a bare name in a party clause is the template's field.
(c) Follow Daml's compiler: make the argument's field win. This has no build path: the macro on
the choice sees neither record's fields, and a load-time schema check can only refuse a
component, not change which field the guest's code reads. It would also change the meaning of
today's path form.
**Recommend (a):** the rustc help hazard of #372's E3 stays real, and refusing cannot surprise
anyone. If György agrees, #372's design gets a one-line amendment in E8 and §7 naming the
departure.
