# #284 — Give a choice body the id of the contract it is exercised on

**Issue:** [#284](https://github.com/gyorgybalazsi/alt-canton/issues/284), a choice body has no
`self` contract id.

**Status:** design, merged at György's word on 2026-12-06. He decided that the controller and
choice-observer rules get no contract id (§2). Q4 and Q5 are filed as #304, at low priority. Q1 to
Q3 stand as recommended unless he says otherwise.

**Sources.** The repository was read at `3c1f196` (main). The Daml model the ticket example ports
is canton-event-graph-demo's `daml/daml/Main.daml` at `44f5bd1`. Daml is read from the Daml
Language Reference at docs.canton.network (`appdev/reference/daml-language-reference`, sections
"`this` and `self`" and "Contract Consumption"), read 2026-12-06. Its Daml-LF Reference covers
encodings and packages, not the choice rules, so the one statement in §2 the documentation does
not settle is marked as such.

---

## 1. The problem, in one paragraph

**A body receives its template's fields but not its contract's id.** `Choice::exercise(self, l,
tpl)` (`altcanton-contract/src/lib.rs`) takes the choice argument, the ledger handle and the
decoded template, and the WIT's `exercise-choice` export passes the code ref, the contract argument,
the choice name and the choice argument, never the id (`altcanton-execution/wit/contract.wit`).
The interpreter knows the id: `run_exercise` resolves it as `r.target` before it runs the body
(`altcanton-execution/src/interp.rs`). So Daml's `archive self` cannot be written, and the
`ticket` port made `Transfer` consuming instead of nonconsuming-plus-`archive self`
(`example-contracts/ticket-lib/src/lib.rs`, "Three translations"). Other patterns need the id too:
archiving the contract after other work, passing it to another contract's choice, and a
nonconsuming choice that archives only on some branch.

## 2. What Daml does

- **Every choice has `self : ContractId T`.** The reference: "Within choices, you can additionally
  use the binding `self` to refer to the contract ID of the current contract (the one on which the
  choice is being executed). For a contract of template `T`, the `self` binding is of type
  `ContractId T`." `this : T`, the contract's argument, is in scope in the whole template.
- **`self` is not in scope at the template level.** For template-local definitions the reference
  says "Template parameters as well as `this` are in scope, but `self` is not", and no id exists
  when signatory, observer and ensure are evaluated at creation. **Not settled by the
  documentation:** whether a choice's `controller` and `observer` expressions see `self`. We
  believe they do not (Daml-LF types them over `this` and the choice argument), and S4 keeps them
  without it either way. **György decided 2026-12-06** that the controller and choice-observer
  rules do not get the id.
- **The default is pre-consuming.** "If no qualifier is present, choices are *consuming*: the
  contract is archived before the evaluation of the choice body", and a `preconsuming` choice's
  contract "cannot be fetched by its contract id" in the body. So a consuming body that fetches or
  exercises `self` fails.
- **`postconsuming` is a nonconsuming choice that archives `self` last.** The reference: "Can be
  thought as a non-consuming choice that implicitly archives the contract after the choice has been
  exercised", and for both `preconsuming` and `postconsuming`, "Only the controllers and
  signatories of the contract see all consequences of the action. Other stakeholders merely see an
  archive action", which is exactly the privacy of a nonconsuming exercise with a nested `Archive`.
  The default `consuming` differs there: all stakeholders see all consequences.
  `Cash.Transfer` writes the post-consuming shape by hand:

  ```daml
  nonconsuming choice Transfer : ()
    with newOwner : Party
    controller owner
    do
      create this with owner = newOwner
      archive self
  ```

**What this means here.** Nothing about the protocol changes. The view, the hashes, the wire and
the store already carry each exercise's target. Only the boundary between host and guest, and the
author's trait, are missing one value the host already holds.

## 3. Decisions

- **S1. The id is a parameter of the body, not state on the ledger handle.** Daml's `self` is a
  lexical binder, fixed for the body it belongs to. A parameter is the same: a nested exercise
  cannot change it, a helper function receives it only if passed, and it is typed at compile time.
  The alternative, a `l.self_id::<T>()` method, is §6's option C, and §8 Q1 decides between them.
- **S2. The trait signature becomes**

  ```rust
  fn exercise(self, ledger: &dyn Ledger, tpl: Self::Tpl, self_id: ContractId<Self::Tpl>)
      -> Result<Self::Result, String>;
  ```

  The id is typed by the choice's own template, so `l.archive(&self_id)`, `l.fetch(&self_id)` and
  `l.exercise(&self_id, ..)` type-check without a turbofish, and passing it where another
  template's id is expected is a compile error (N6's `ContractId<T>`). It goes **last**, after
  `tpl`: `#[choice]` reads the template type from `exercise`'s third parameter today
  (`altcanton-contract-macros/src/author.rs`), and keeping it there keeps that rule and its error
  messages. Daml-LF's order (self, this, argument) is not observable to an author, so nothing is
  lost by departing from it.
- **S3. `#[choice]` lets a body leave the id out** (§8 Q1, recommended). A body written
  `fn exercise(self, l, t)` gets the fourth parameter added by the macro, as `_: ContractId<..>`;
  a body written with four parameters is passed through. This is Daml's behaviour, where `self` is
  always in scope and costs nothing unless named, and it leaves the 52 bodies that use `#[choice]`
  (20 of them trybuild cases) unchanged in source. The 3 hand-written `impl Choice` blocks, in
  `altcanton-contract`'s `lib.rs` unit tests, gain the parameter by hand, and so does the `probes`
  guest's hand-written `exercise_choice` export.

  **The macro rule is new machinery.** Today `#[choice]` only adds derived items in front of the
  author's (`altcanton-contract-macros/src/lib.rs`, `expand`); it never rewrites an author's fn.
  The rule pushes one parameter onto the author's `exercise`, named absolutely,
  `_: ::altcanton_contract::ContractId<Self::Tpl>`, so a guest that shadows the prelude still
  compiles (`tests/pass/shadowed_prelude*.rs`). A body with any other parameter count is refused
  with a message naming both accepted forms. On an error `dispatch` emits the original item, so
  rustc adds E0050 for the wrong count beside the macro's own error. The trybuild case for it is
  therefore a documented exception with a second error, as the `author_*` E0046 cases already are,
  and `compile_fail.rs` says why. Every existing `.stderr` is regenerated and its diff read, since
  the synthesized tokens may shift spans.
- **S4. The WIT's `exercise-choice` export gains `cid: string`**, after `code`:

  ```wit
  export exercise-choice: func(code: code-ref, cid: string, contract-arg: payload,
                               choice: string, choice-arg: payload) -> result<value, string>;
  ```

  Only that export. `controllers` and `choice-observers` stay as they are, because Daml's
  controller and observer expressions do not see `self` (§2), and a party set that depended on the
  id would let a contract's controllers differ between two copies of the same argument. `string`
  is how every contract id crosses the WIT today (`create`, `fetch`, `exercise`).
- **S5. The host passes the target it resolved**, `r.target`, in `run_choice_body`. For a contract
  created earlier in the same transaction that is the id `create` returned to the guest, since a
  contract id is final when it is created (L3, L4). A confirmer re-running a view core passes the
  same target, so the body sees the same id at every participant, and conformance needs no change.
- **S6. The guest bridge decodes it into `ContractId<C::Tpl>`.** `guest!`'s `exercise_choice`
  passes `cid` to `run_choice::<C>`, which builds `ContractId::new(cid)` and calls the body. The
  id is the host's own value, not the guest's input, so no identity check applies: this is the
  "export receives what the host built" case in CLAUDE.md's identity rule.
- **S7. `MockLedger` passes the `cid` it was called with.** `exercise_typed` already holds
  `cid: &ContractId<C::Tpl>` and calls `arg.exercise(self, tpl)`; it calls
  `arg.exercise(self, tpl, cid.clone())` instead. Nothing else in the mock changes: it already
  archives a consuming choice's contract before the body runs, and already rejects a recorded use
  of an inactive contract, so `archive self` in a consuming body fails there as in the interpreter
  (§5).
- **S8. The WIT keeps its version, `alt:contract@0.1.0`.** The `agreement` export changed the
  world without a bump, and the loader already refuses a component built against an earlier
  `contract.wit` at instantiation, with a message that says so (`host.rs`). That message gains the
  new signature as its example. Bumping to `0.2.0` would move every refusal into admission as an
  unknown import, `alt:contract/ledger@0.1.0`, which explains less. §8 Q3.

## 4. The ticket example after the change

`Transfer` becomes the Daml's, except for its result:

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

The body's authority is the cash's signatory (the bank) and the controller (the owner), so the
nested `Archive`, controlled by the signatories, is authorized. The purchase tree becomes Daml's:

```text
Accept (on TicketOffer, consuming)
├── fetch Cash
├── Transfer (on Cash, nonconsuming)
│   ├── create Cash, owned by the organizer
│   └── Archive (on Cash, consuming)
└── create TicketAgreement
```

The informees do not change: the bank and the owner are the stakeholders of both `Transfer` and
`Archive`. SurrealDB Explorer's own integration test already models `Transfer` as nonconsuming
(`surrealdb-explorer/tests/integration/canton.rs`), and the explorer's ticket query names only
`Accept` and `TicketAgreement`, so `just demo-tickets-up`'s check should hold unchanged. The
implementation PR runs it to confirm. `Transfer` keeps answering the new cash's id where Daml's
answers `()`. That and `Decimal` as `Numeric<10>` are the two translations left, which the module
comment keeps.

## 5. What does not change

- **A consuming body that uses `self` is still rejected**, as in Daml. The interpreter does not
  mark the target inactive before the body. §9's check 4 (`check_view_consistency` and
  `check_envelope_consistency` in `altcanton-validation/src/checks.rs`, which reuse Layer 1's
  consistency walk) records a consuming exercise's target before its children, so a nested fetch,
  exercise or archive of `self` is refused at every confirmer, for a stored contract and for one
  created earlier in the transaction. The mock marks the contract inactive before the body and
  rejects the archive as a reuse. The outcome matches Daml's pre-consuming rule, but the moment
  differs: the submitter runs no consistency check, so such a transaction is ordered and then
  rejected by the confirmers, where Daml fails it in the engine. That already holds today for an
  id passed in as an argument. A test pins the rejection; closing the timing gap is out of scope.
- **No wire, hash, proto or store change.** The id was always in the view as the exercise's target.
- **No change to `signatories`, `observers`, `precond`, `agreement`, `controllers` or
  `choice-observers`.**

## 6. Options considered

- **A. A fourth parameter that every body writes.** One form, no macro rule, but every `#[choice]`
  body gains an unused `_self_id`, and Daml authors never write `self` unless they use it.
- **B. A fourth parameter that `#[choice]` adds when absent** (S3). The trait has one signature,
  hand-written impls write it, macro-written bodies name it only when used. Costs one macro rule
  and one trybuild case. **Recommended.**
- **C. A ledger-handle method, `l.self_id::<T>()`, backed by a new import.** No signature change,
  but the id becomes ambient state: the host keeps a stack of running exercises, the template type
  is a turbofish the compiler cannot check against the body's template (a runtime code-ref check
  would have to stand in), and a helper that receives `l` can read an id it was never given.
  It also changes the WIT, so it saves no fixture rebuild.

## 7. Fixtures, bundles and what else moves

- **Every component fixture changes.** The `exercise-choice` export's type is part of every
  component, and `altcanton-contract` is a path dependency of every guest, so all seven
  components (`counter`, `disclosure`, `iou`, `market`, `probes`, `ticket`, `token`), and
  `counter_unchecked.wasm` beside them, are rebuilt with `just build-contracts` and
  committed. CI's `fixtures` job checks they reproduce. Count the `Compiling <name>-guest v` lines
  before trusting an unchanged hash.
- **`hostile/` keeps its two files and gains a third.** `counter_without_agreement.wasm` now lacks
  two things the host needs, and its test keeps passing, but only because the host's own message
  names `agreement` whichever export wasmtime reports, so it proves nothing about the new failure.
  The common real case is a component that has `agreement` and the old `exercise-choice`: every
  fixture committed today. So today's `counter.wasm` is kept as
  `hostile/counter_without_self.wasm`, never rebuilt, with its own test that the load refuses it
  and the message names `exercise-choice`. The host's message lists `exercise-choice`'s `cid` as
  the latest change.
- **Existing demo databases stop working.** Their contracts name packages built before the
  change, which the new host can no longer load, so an existing contract fails at its next exercise.
  Wipe and replay the demos; `CHANGELOG.md` says so.
- **Package ids change** with the bytes. `fixture_package` and `fixture_source` derive from the
  fixture, so tests follow by themselves; nothing pins a hash literally.
- **Source bundles.** `altcanton-bundle`'s `build.rs` records `altcanton-contract`, its macros and
  the WIT, so a bundle packed before the change no longer verifies against a tool built after it.
  That is the intended refusal. CI packs and verifies all seven again.
- **Text that names the old shape.** The compiler finds the stand-in `altcanton-contract/src/bindings.rs`,
  the `Component::exercise_choice` calls in `guest.rs`'s tests and the `run_choice` test in
  `lib.rs`. It does not find the prose: `docs/contract-language.md` (the book's reference chapter
  includes it) gets the new trait signature, `self_id` in "The three concepts" and the ticket's
  `Transfer` as the example of `archive self`. Also `docs/book/src/guide/demos.md` and
  `docs/book/src/concepts/contracts.md`, the demo narration in `demo_tickets.rs` ("the Transfer
  that consumes it"), ticket-lib's module comment and tree diagram, and `ticket_purchase.rs`'s doc
  comment. `tests/toolchain.rs` has its own `bindgen!` but never calls `exercise_choice`.

## 8. Questions for György

- **Q1. Shape.** B: a fourth parameter, which `#[choice]` supplies when a body leaves it out (S3).
  A makes every body write it; C makes it a ledger method. **Recommend B**: it is Daml's "always in
  scope, written only when used", with one typed trait signature.
- **Q2. Name in examples and docs.** `self_id`. Rust reserves `self` and the choice argument
  already holds it. **Recommend `self_id`**; authors may name it anything.
- **Q3. WIT version.** Keep `@0.1.0`, as the `agreement` export did (S8). **Recommend keep.**
- **Q4. Daml's `postconsuming`.** With `self` it becomes expressible: a nonconsuming choice ending
  in `l.archive(&self_id)`, which the reference describes it as (§2). A `#[choice(postconsuming)]` flag
  would write that line for the author. **Recommend not now**: file it as a backlog issue if you
  want it, since no example needs it.
- **Q5. Daml's `preconsuming` keyword, and its privacy.** The reference (§2) separates the default
  `consuming`, whose consequences every stakeholder sees, from `preconsuming`, whose consequences
  only the signatories and controllers see, and other stakeholders an archive. alt-canton's
  `consuming` is the default. `self` does not depend on this, so **recommend** leaving it out of
  #284 and filing a backlog issue to compare alt-canton's consuming-exercise informees with the
  reference's rule, together with Q4 if you want `postconsuming`.

## 9. Acceptance criteria

1. `Choice::exercise` takes `self_id: ContractId<Self::Tpl>` last; `#[choice]` accepts a body with
   three or four parameters and refuses any other count, with a trybuild case.
2. `contract.wit`'s `exercise-choice` takes `cid: string` after `code`; the interpreter passes the
   resolved target; `guest!` and `run_choice` hand it to the body; the `probes` guest follows.
3. `MockLedger` passes the exercised id.
4. A host test shows a body reads its own id for a stored contract and for one created earlier in
   the same transaction, and that a consuming body exercising `Archive` on `self_id` is rejected.
   Each assertion is shown to fail under a sabotage (pass another id; drop the id), listed in the PR.
5. `ticket`'s `Transfer` is nonconsuming and ends in `l.archive(&self_id)`. `ticket_purchase.rs`
   asserts the nested `Archive` under a nonconsuming `Transfer`, and the ticket-lib unit tests pass
   on `MockLedger`.
6. `mock_parity.rs` gains a scenario that archives `self` from a nonconsuming choice and runs it both ways.
7. All component fixtures are rebuilt and reproduce in CI's `fixtures` job;
   `hostile/counter_without_self.wasm` is today's `counter.wasm`, refused at load by a test whose
   assertion names `exercise-choice`; `just demo-tickets-up` still passes its check.
8. `docs/contract-language.md` and `CHANGELOG.md` describe the change.
