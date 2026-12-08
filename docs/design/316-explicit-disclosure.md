# #316 — Explicit disclosure: use a contract you do not see

**Issue:** [#316](https://github.com/gyorgybalazsi/alt-canton/issues/316), explicit disclosure as
Canton has it. It builds on the read API of [#260](https://github.com/gyorgybalazsi/alt-canton/issues/260)
(design `docs/design/260-read-api.md`, built in PR 340).

**Status:** design. György decided Q1 to Q4 on 2026-12-08, each as recommended (§9). D9 is issue
[#364](https://github.com/gyorgybalazsi/alt-canton/issues/364), which blocks the disclosure build.
The independent review found that today's confirming checks would let a fabricated disclosure
commit; D9 and Q4 carry the fix, which is Canton's own rule.

**Sources.** The repository was read at `7843ba3` (main). Canton was read on 2026-12-08 at
`digital-asset/canton` `3694e3f`:

- the Ledger API v2 protos under `community/ledger-api-proto/src/main/protobuf/com/daml/ledger/api/v2/`:
  `commands.proto` (`DisclosedContract`, `Commands.disclosed_contracts`), `event.proto`
  (`CreatedEvent.created_event_blob`), `transaction_filter.proto` (`include_created_event_blob`),
  and `interactive/interactive_submission_service.proto` (`PrepareSubmissionRequest.disclosed_contracts`);
- `community/ledger/ledger-api-core/.../api/validation/ValidateDisclosedContracts.scala`, what the
  Ledger API checks when a request arrives;
- `community/ledger/ledger-api-core/.../apiserver/execution/StoreBackedCommandInterpreter.scala`
  (`disclosedOrStoreLookup`, `considerDisclosedContractsSynchronizerId`) and
  `ResolveMaximumLedgerTime.scala`, what interpretation does with them;
- `community/participant/.../submission/routing/ContractsSynchronizerData.scala` and
  `protocol/TransactionProcessingSteps.scala` (`lookupContractsWithDisclosed`), routing and the
  view builder;
- `protocol/TransactionProcessingSteps.scala` (the activeness result per view:
  `inactive = unknown ++ notActive`) and
  `protocol/validation/TransactionConfirmationResponsesFactory.scala`
  (`stakeholderOfUsedContractIsHostedConfirmingParty`, `InactiveContracts`), the confirming side;
- the guide page https://docs.canton.network/appdev/deep-dives/explicit-contract-disclosure.

Every Canton name below is from those files on that date. **The rule is reimplement, never port**:
the messages are ours, shaped after Canton's, and every departure is named.

---

## 1. The problem

**A party can only use a contract its own participant stores.** `SubmitCommandsRequest`
(`altcanton-proto/proto/participant.proto`) carries commands and nothing else, and the submitter
reads every input from its own store: `request::contract_index` fails `IndexError::Missing` for a
target the store does not hold, and the interpreter's `StoreReader` answers `NotFound`. So a
contract that many parties need to use, such as a price feed, a token's rules or an event's ticket
rules, has to list every one of them as an observer. That costs a contract rewrite for every new
reader and tells every reader about every other.

**The protocol already carries inputs a participant does not hold.** A view carries the full copy
of every contract its core reads (`InputContract`, §6.3 item 3), because a recipient that is an
informee through `actors` alone has never stored the target. Every recipient checks every copy's
**integrity** before it believes any of it (`check_input_contracts`: the id must derive from the
copy's salt, creation time and fields, and the contract must be no younger than the ledger time).

**Integrity is not existence.** The salt is any 32 bytes the author picks, so anyone can compute a
self-consistent copy of a contract that was never created, naming any party as its signatory. What
stops it in Canton is a confirming-side rule this repository lacks (D9): a participant hosting a
confirming stakeholder of an input must hold it, active. Today that gap is open only to a malicious
participant; disclosure would open it to any client of an honest one. So the design has two
halves: the submitter stops assuming it holds every input (D1 to D8), and the confirmer stops
passing an input it should hold but does not (D9).

## 2. What Canton does

- **A stakeholder reads the blob.** `CreatedEvent.created_event_blob` is "opaque representation of
  contract create event payload intended for forwarding to an API server as a contract disclosed as
  part of a command submission". It is filled only when the filter asks, through
  `include_created_event_blob` on `WildcardFilter`, `TemplateFilter` (and `InterfaceFilter`,
  `ContractIdFilter`), on `GetActiveContracts` and `GetUpdates` alike. The blob encodes the whole
  contract (Canton's `FatContractInstance`: id, template, arguments, stakeholders, creation time and
  the authentication data). It is handed to the user off-ledger.
- **The submitter attaches it.** `Commands.disclosed_contracts` (and the same field on
  `PrepareSubmissionRequest`) is a list of `DisclosedContract { template_id, contract_id,
  created_event_blob, synchronizer_id }`; only the blob is required.
- **The Ledger API checks its shape on arrival** (`ValidateDisclosedContracts`): an empty blob is a
  missing field, an undecodable one is `INVALID_ARGUMENT`; `contract_id` and `template_id`, when
  given, must equal the blob's; a creation time of "now" is refused; two entries with one id and
  different contents are refused (`disclosedContractsConflictingPayloads`), identical repeats are
  not.
- **Interpretation looks there first.** `disclosedOrStoreLookup` answers from the disclosed set and
  only then from the store, and every answer passes the engine's `contractAuthenticator` before it
  is used, so a forged blob fails as `DISCLOSED_CONTRACT_AUTHENTICATION_FAILED` (the guide's name).
  A disclosed contract that interpretation never reads is not used, and nothing more is checked of
  it: `processedDisclosedContracts` keeps only the transaction's inputs.
- **Ledger time** starts no earlier than the latest creation time of the inputs, disclosed ones
  included (`ResolveMaximumLedgerTime`, from the blob's `createdAt`).
- **Routing.** `considerDisclosedContractsSynchronizerId`: the used disclosed contracts that name a
  synchronizer must all name the same one, and it must equal the request's own `synchronizer_id`
  when that is set; it then becomes the prescribed synchronizer. `ContractsSynchronizerData` ignores
  disclosed contracts when it looks up where inputs live, "because they will not be found in the
  stores".
- **The view builder** reads inputs through `lookupContractsWithDisclosed`, so the views carry the
  disclosed copy exactly as they carry any other input. **The confirming side has no
  disclosure-specific code, because its general rule already covers it**: per view, an input the
  participant's activeness check finds `unknown` or `notActive` is inactive
  (`TransactionProcessingSteps`, `inactive = unknown ++ notActive`), and the participant rejects with
  `InactiveContracts` when a stakeholder of that input is one of its hosted confirming parties
  (`TransactionConfirmationResponsesFactory`, `stakeholderOfUsedContractIsHostedConfirmingParty`).
  A fabricated contract naming a real signatory is therefore rejected by that signatory's host,
  which never stored it.
- **Disclosure grants visibility, never authority.** The guide: "the submitted command still needs
  to be well authorized". A non-stakeholder cannot `fetch` the contract at the root (fetch needs a
  stakeholder among its authorizers). The pattern is a non-consuming choice with a flexible
  controller, such as `controller reader`, whose body runs under the contract's signatories'
  authority.
- **No switch at this commit.** The guide page names a
  `participants.participant.ledger-api.enable-explicit-disclosure` setting, but no Scala file at
  `3694e3f` has it (`LedgerApiServerConfig` holds no such field), so current Canton has disclosure
  always on. The guide page predates the code.

## 3. What this repository has today

- `InputContract` (`altcanton-validation/src/view.rs`) is already the disclosable form: id, salt,
  creation time, package, code ref, stakeholders, arguments, and `derived_id()` to authenticate it.
  Its wire form is `altcanton.confirmation.InputContract`, with a strict codec
  (`input_contract_of`) on the untrusted path.
- Every recipient runs `check_input_contracts` (id, then `InputFromTheFuture`) on every copy, and
  issue #71's `check_view_inputs` compares a copy with the stored contract wherever it is held.
- The read API's filters already carry `include_created_event_blob`, which the build of #260 accepts
  and ignores; `CreatedEvent` has no blob field. `ActiveContract` carries `domain` and
  `reassignment_counter`.
- A non-consuming choice with a controller from its argument is supported (`Choice::controllers`
  takes `&self`, as `guest.rs`'s `to` controller shows), so the pattern Canton's guide uses works.
- **The submitter assumes it holds every input** in five places: `request::contract_index` and
  `request::input_domains` (both fail `Missing`), the interpreter's `StoreReader`,
  `request::nullifiers_of` (reads the reassignment counter from the store, once, in
  `order_prepared`, which both `SubmitCommands` and `Execute` reach), and `Submission::inputs_still_on` (refuses an input not on the
  domain).
- **The submitter must run the contract's package.** The interpreter fails `MissingModule` for a
  package it has not loaded, and C5 (`runs_everywhere`) refuses a package an informee's host has not
  vetted. A disclosed contract is no exception: the submitting participant must load and vet its
  build, as Canton's submitter must have the package (`CommandExecutionErrors` names a disclosure
  "produced by a package that hasn't been vetted yet").
- **The confirming side passes an input it does not hold.** Check 4 is the tolerant form
  (`check_view_consistency`: a contract the store does not hold passes), `check_view_domain`
  concedes an unheld contract, and coverage and locks read only held contracts
  (`consumed_and_held`). Each says so in its own comment. A host of a contract's signatory that
  never stored the contract therefore approves an exercise of it, and the one-level authorization
  rule gives the body that signatory's authority.

## 4. Decisions

- **D1. The blob is a versioned, protobuf-encoded `InputContract`.** A new message in
  `ledger.proto`: `ContractBlob { uint32 version = 1; altcanton.confirmation.InputContract contract = 2; }`,
  version 1. Clients treat it as opaque bytes, as in Canton. Decoding it reuses the strict
  `input_contract_of`, so a blob is held to exactly the rules a view's input copy is, and the
  version leaves room for a change of shape (such as #270's upgrade metadata) without guessing.
  The canonical `arguments` bytes inside it are what the id commits to, so the blob needs no
  signature: its integrity checks itself. (Its **existence** is D9's to check.) `ledger.proto`
  imports only `transaction.proto` today, so it gains an import of `confirmation.proto`.

- **D2. The read API returns the blob on request.** `CreatedEvent` gains `bytes created_event_blob`.
  The read path fills it when the matching filter's `include_created_event_blob` is set, on
  `GetActiveContracts`, `GetUpdates`, `GetUpdateByOffset`, `GetUpdateById` and the submission's
  read-back, and leaves it empty otherwise, as Canton does. Every `created` record already holds
  the salt, creation time, package, canonical arguments and stakeholders, so the build reads no new
  field. Where two filters match one event their flags are ORed, as Canton's `Filters` comment says.

- **D3. `SubmitCommandsRequest` gains `repeated DisclosedContract disclosed_contracts`.** So
  `SubmitCommands`, `SubmitAndWaitForTransaction` and `Prepare` (which takes the same request) all
  accept it, as Canton's `Commands` and `PrepareSubmissionRequest` both do. The message:

  ```proto
  message DisclosedContract {
    bytes created_event_blob = 1;                  // required
    string contract_id = 2;                        // optional, checked against the blob
    altcanton.transaction.CodeRef template_id = 3; // optional, checked against the blob
    optional string domain = 4;                    // optional: Canton's synchronizer_id
    optional uint64 reassignment_counter = 5;      // ours, Q1
  }
  ```

  The client copies `domain` and `reassignment_counter` from the `ActiveContract` it read, or from
  the `Transaction` and 0 for a contract it read off the update stream at its creation.

- **D4. Checked on arrival, Canton's rules.** Before anything is interpreted: an empty blob is
  `INVALID_ARGUMENT` (missing field); a blob that does not decode, or decodes to a version other than
  1, is `INVALID_ARGUMENT`; a `contract_id` or `template_id` that differs from the blob's is
  `INVALID_ARGUMENT`; two entries with one id and different blobs are `INVALID_ARGUMENT`, identical
  repeats are kept once. A request whose blobs together exceed the server's message size limit
  never decodes; no separate per-blob limit is added, because the strict decoder already caps a
  value at 1 MiB (`value::validate`). When to **authenticate** (recompute the id) is **Q2**.

- **D5. Interpretation reads the disclosed set first, then the store** (Canton's
  `disclosedOrStoreLookup`). The existing `reader::Layered`, with
  `InMemoryContracts::from_inputs(disclosed)` in front of `StoreReader`, does exactly that; a thin
  wrapper around the front authenticates each answer (Q2). A disclosed answer is `active: true`
  (the interpreter does not read the flag; activeness is the confirmers' to judge, as for any
  input), and anything else goes to the store. Since the id commits
  to every field the copy carries, a disclosed copy of a contract the store also holds is the same
  contract, so the order changes no answer, only which read is spent.

- **D6. The contract index and the ledger-time floor take the disclosed copies.**
  `request::contract_index` inserts the disclosed copy for an input the store does not hold, so
  `decompose` builds views that carry it, exactly as Canton's `lookupContractsWithDisclosed` feeds
  its view builder. `ContractIndex::latest_creation` then covers it, which gives Canton's
  `ResolveMaximumLedgerTime` rule with no new code: the submitter never picks a ledger time a
  recipient would refuse as `InputFromTheFuture`.

  **Only used contracts count**, as Canton's `processedDisclosedContracts` keeps only the
  transaction's inputs. A disclosed contract the interpretation never read reaches no view, no
  routing decision and no ledger time.

- **D7. Routing: a used disclosed contract's `domain` prescribes the request's domain.** Canton's
  `considerDisclosedContractsSynchronizerId`, unchanged: the used disclosed contracts that name a
  domain must all name one (`INVALID_ARGUMENT` otherwise); it must equal the request's `domain` when
  that is set (`INVALID_ARGUMENT` otherwise); and it then acts as the named domain, which the router
  already treats as pulling every other input to it (the router design, G1). It must pass
  `named_domain`'s check too, so a domain this participant does not order on is refused.

  **How it fits the domain choice in `prepare`.** Which disclosures are *used* is known only after
  interpretation, so the used ones' domain is checked by the rule above after each pass and handed
  to `route` as `prescribed`. The two branches of `prepare` then work as follows:
  - **A domain is guessed** (named, or the only route). The guess is read before interpretation,
    with its vettings and time. If the used disclosures prescribe another domain, the request is
    refused as `INVALID_ARGUMENT`, naming both, as Canton refuses a prescribed synchronizer that
    differs from the disclosed one. The guess loop gains an explicit check that the router answered
    the guess, which today's code only asserts in a comment.
  - **No guess** (several routes, none named). Each candidate domain's pass routes with the used
    disclosures' domain prescribed, so only that domain's pass can be kept, under its own vettings
    and time. Nothing else changes.

  The disclosures attached to a request do **not** set the guess. A disclosure the commands never
  read must not steer the request, as Canton's `processedDisclosedContracts` ignores it.

  **Unheld and held disclosures.** A disclosed contract the store does not hold is left out of
  `input_domains`, `held_domains` and `inputs_still_on`, as `ContractsSynchronizerData` leaves it
  out: nothing here knows where it is, so the router never tries to move it. One that names no
  domain, or the wrong one, and sits elsewhere is refused by its signatories' hosts on the domain
  that ordered it, because none of them holds it there. That is D9's rule, not
  `check_view_domain`, which concedes an unheld contract. A disclosed contract the store **does**
  hold is routed by its stored domain, as today; its `domain` field must then agree with it, so the
  two sources cannot quietly disagree. A difference is refused as `FAILED_PRECONDITION`, not
  `INVALID_ARGUMENT`, because it usually means an honest but stale disclosure (the contract moved
  since the client read it), and the client's remedy is to read it again. That check is ours:
  Canton's routing has no case for it.

- **D8. A consumed disclosed contract declares its nullifier from the disclosed counter.** Piece 4's
  nullifier is `H(domain ‖ id ‖ reassignment counter)`, and `nullifiers_of` reads the counter from
  the submitter's store, which does not hold a disclosed contract. Canton has no nullifiers and its
  blob carries no counter, so this is ours: for a consumed input the store does not hold, the
  counter is the `DisclosedContract.reassignment_counter`, 0 when absent. The counter is not
  authenticated and need not be: every holder runs N7's `check_view_coverage` with its own counter,
  so a wrong one is refused as `undeclared_consumption` before anything commits. A client that
  copies the counter from `ActiveContract` gets it right. `Prepared`, which both `SubmitCommands`
  and `Prepare` build, keeps the disclosed counters beside its inputs, because `order_prepared`
  reads the nullifiers at order time and would otherwise take the store's default, 0, for an unheld
  id. **Q1** decides this against the alternatives.

- **D9. A confirmer rejects an input it should hold and does not: Canton's inactive-contract
  rule.** Once per envelope, beside `check_envelope_consistency`: an input contract of any view the
  participant received (one a core exercises or fetches) that is **not created anywhere in the
  views this participant received**, and that its store does not hold as active (unknown, archived
  or reassigned away), is **inactive**. If any stakeholder of it is a party that is
  `Role::Confirming` in that view (the declared roles, which check 7 has already recomputed) and
  that this participant hosts on the ordering domain with confirming permission (`hosted.confirming`,
  not `hosted.all`), the participant rejects as `consistency`, as Canton rejects with
  `InactiveContracts`. The stakeholders are read from the view's own copy, whose integrity
  `check_input_contracts` has already established.

  **Why per envelope, not per view.** `decompose` makes a contract that an earlier root, or a
  sibling subview, created into an input of the view that uses it, and no store holds it before the
  verdict. `tests/two_phase.rs` has exactly that: `acme` mints a token to `alice` in root 0 and
  `alice` transfers it in root 1. Canton removes every contract created in the views the
  participant sees before its activeness check (`ExtractUsedAndCreated`,
  `checkActivenessTxInputs = ... -- maybeCreated.keySet`), and so does D9. A hosted confirming
  stakeholder of such a contract is an informee of its create (a create informs its stakeholders),
  so its host always receives the creating view, and the exemption never hides a contract from the
  host that should judge it.

  **Why confirming permission.** An observation-permission host does not confirm, and today it
  receives `hosted.all` in `validate_envelope`; a rejection from it would block its own write of a
  transaction that committed. D9 takes the confirming subset.

  **What it closes.** The archived and in-transit halves are check 4 as today; the unknown half is
  new, and it is what turns integrity into existence. The signatory a fabricated contract names is a
  confirmer of every exercise and fetch of it (`action_confirmers`), a signatory with no confirming
  host on the domain makes the view unanswerable at the mediator, and every confirming host of it
  never stored the contract, so every honest one rejects and no threshold is met. The same holds
  across domains: hosting is per domain, so a contract active on A, disclosed without a domain (or
  with B) and ordered on B, reaches B's hosts of its signatory, which hold nothing for it on B and
  today concede it in `check_view_domain`. Under D9 each rejects. A held contract on the wrong
  domain is still `wrong_domain`, as today.

  **What it does not close.** Which parties confirm is declared by the submitter, and the mediator
  checks only that each declared confirmer is hosted. A malicious participant can leave a
  fabricated signatory out of every view's informees, so its hosts never see the view; the damage
  then stays in the attacker's own store, as in Canton, where the same is true. D9 is a guarantee
  for correctly declared informees, which an honest participant always produces, disclosure or not.

  **Why every honest confirming host holds what it should.** A participant stores every contract
  whose stakeholder it hosts on that domain from its creation or assignment there on. `HostChanged`
  refuses a new host for a party that already has hosts on that domain (piece 6), a reassignment
  needs every stakeholder hosted on both domains, and the router waits for each reassignment's
  outcome before ordering, so the assignment is applied first everywhere. Pruning (#254) will need
  Canton's answer for a pruned contract when it lands.

  **This is a fix to today's protocol, not only to disclosure**, so it may want its own issue and
  PR ahead of the disclosure build: **Q4**. It needs no new reason code (Canton's
  `InactiveContracts` sits under its consistency rejections; ours is `consistency`), and the other
  confirming checks run unchanged. A recipient still cannot tell a disclosed input from any other.

- **D10. Nothing about the disclosed contract is stored by the submitter**, as in Canton. The
  submitter's participant applies its own views as today: an exercise of a contract it does not
  hold is written with no `target` edge, and #260's R4 fields (`contract_id`, `package`, template,
  `consuming`) and R5 witnesses come from the top's `inputs_deep`, which now carry the disclosed copy.
  No `created` record is written for it, so it never appears in the submitter's ACS and never
  enters its ACS commitments.

- **D11. Authority is unchanged.** Disclosure gives the submitter's participant a copy, never a
  right. A root `Fetch` command on a disclosed contract by a non-stakeholder still fails
  `do_fetch`'s authorization, as in Canton. The docs and the demo show the pattern that works: a
  non-consuming choice whose controller comes from its argument, with the business checks in its
  body, as Canton's guide advises ("add business-logic asserts in the choice body").

- **D12. External parties.** `Prepare` takes `SubmitCommandsRequest`, so it accepts disclosed
  contracts with no change, and the wallet recomputes the root hash from views that already carry
  every input copy. `Execute` needs nothing. `PrepareResponse` already returns the views, which is
  where a wallet sees what it signs over.

- **D13. No switch.** Canton at `3694e3f` has none (§2), so disclosure is always on here too.

- **D14. The client helpers.** `ledger_client` gains `disclose(&ActiveContract) -> DisclosedContract`
  and `disclose_created(&CreatedEvent, domain) -> DisclosedContract`, which copy the blob, id,
  template, domain and counter, and fail when the event was read without the blob.

## 5. The wire

```proto
// ledger.proto
message CreatedEvent { ...; bytes created_event_blob = 11; }   // empty unless asked (D2)
message ContractBlob { uint32 version = 1; altcanton.confirmation.InputContract contract = 2; }  // D1

// participant.proto
message SubmitCommandsRequest { ...; repeated DisclosedContract disclosed_contracts = 6; }  // D3
message DisclosedContract {
  bytes created_event_blob = 1; string contract_id = 2; altcanton.transaction.CodeRef template_id = 3;
  optional string domain = 4; optional uint64 reassignment_counter = 5; }
```

**Named departures from Canton's messages.** `synchronizer_id` is `domain`, this repository's word.
`template_id` is our `CodeRef`; the package is inside the blob, so it is not repeated.
`reassignment_counter` has no Canton counterpart (D8, Q1). The blob's contents are ours (D1), and
are opaque to clients in both. Canton's `include_interface_view`, `ContractIdFilter` and
`prefetch_contract_keys` have no counterpart here: interfaces are #264, and this repository has no
contract keys.

## 6. What changes, by crate

| Crate | Change |
|---|---|
| `altcanton-proto` | `ContractBlob`, `CreatedEvent.created_event_blob`, `DisclosedContract`, `SubmitCommandsRequest.disclosed_contracts`; the blob's encode and strict decode, on `input_contract_of`. |
| `altcanton-execution` | Nothing in the interpreter. The `DisclosedReader` (D5) can live beside `StoreReader` in `store_reader.rs`. |
| `altcanton-view` | The read path fills `created_event_blob` when asked (D2). |
| `altcanton-participant` | Arrival checks (D4), the reader (D5), `contract_index`, `input_domains`, `held_domains`, `inputs_still_on` and `nullifiers_of` take the disclosed set, `route` takes the used disclosures' domain as prescribed and the guess branch checks it, `Prepared` keeps the counters (D6 to D8), the confirmer calls D9's check with its hosted confirming parties, the `ledger_client` helpers (D14). |
| `altcanton-validation` | D9's inactive-input check, once per envelope beside `check_envelope_consistency`, given the envelope's created set and the hosted confirming parties. |
| `altcanton-sync`, `altcanton-store` | Nothing. |
| `example-contracts/ticket-lib`, `ticket` | The demo's template and choice (§7), and the fixture it moves. |

## 7. Tests and demo the build must include

- **The round trip, on two participants.** `organizer` reads a contract through `GetActiveContracts`
  with `include_created_event_blob`, `buyer`'s participant (which does not hold it) exercises a
  non-consuming flexible-controller choice on it with the blob attached, the request commits, and
  `buyer` reads the exercise through `LEDGER_EFFECTS`. Read without the flag, the blob is empty.
- **The same request without the blob** fails before ordering, naming the missing contract, as today.
- **A forged blob** (one argument changed, id kept) is refused before ordering. **Sabotage row:**
  skip the submitter's authentication (Q2); the request is then ordered and the signatories' hosts
  reject it as `contract_id`. Both outcomes are asserted, so the row shows which layer refused.
- **An archived contract's blob** is ordered and rejected by the signatory's host as `consistency`,
  and nothing commits anywhere.
- **A consuming choice on a disclosed contract that was reassigned once** (counter 1) commits with the
  counter attached. **Sabotage row:** send the counter as 0; the holders reject it as
  `undeclared_consumption`. The fixture's counter must be non-zero, or a dropped field reads as
  correct (the measurement discipline's round-trip rule).
- **Routing.** Two used disclosed contracts naming different domains, and one naming a domain other
  than the request's `domain`, are each refused as `INVALID_ARGUMENT`. A disclosed contract that
  names domain B pulls a held input from A to B.
- **Arrival checks.** A mismatched `contract_id`, a mismatched `template_id`, an undecodable blob and
  two different blobs under one id are each refused; two identical entries are accepted.
- **Unused disclosures.** A request that attaches a contract its commands never read commits, and
  the contract appears in no view (behaviour under a forged unused blob follows Q2).
- **The ledger time floor.** A disclosed contract created later than the domain's current time pushes
  the request's ledger time up to its creation, and no recipient refuses it as
  `InputFromTheFuture`. **Sabotage row:** leave disclosed copies out of `latest_creation`; the
  recipients' check reddens the test.
- **A fabricated contract** (a fresh salt, a real party as signatory, never created; its id
  derives correctly) is ordered and rejected by that party's host as `consistency`, and nothing
  commits. **Sabotage row:** make D9's check pass unknown inputs (today's behaviour); the request
  commits, and the test reddens. This row is the proof that D9 is load-bearing.
- **A contract on another domain**, disclosed with no domain and ordered on B where its signatory
  has a different host: rejected by B's host. With the signatory multi-hosted on B at threshold 1,
  every B host rejects, so it does not commit. **Sabotage row:** as above.
- **D9 rejects nothing honest.** The whole existing suite passes with D9 on, including the
  multi-host, reassignment and router tests. A test whose hand-built inputs name a hosted
  confirming stakeholder the store does not hold has to seed the store, and the PR lists each such
  test. `two_phase.rs`'s mint-then-transfer (a token created in root 0 and consumed in root 1) is
  the named case D9 must pass. **Sabotage row:** drop the envelope-wide created set from D9's
  exemption; that test reddens.
- **An observation-permission host** of a stakeholder that does not hold an input raises no
  rejection.
- **A stale disclosure** of a held contract that moved since the client read it is refused as
  `FAILED_PRECONDITION`.
- **Prepare then Execute** of a consuming exercise on a disclosed contract with counter 1 declares
  the counter-1 nullifier at order time.
- **External party.** `Prepare` with a disclosure returns views whose inputs carry the copy, and
  `Execute` commits it.
- **The demo** (**Q3**), with `buyer`'s participant loading and vetting the new `ticket` build: a step in which a party exercises a choice on a contract it does not see,
  with a blob another party read from its ACS and gave it.

## 8. Build plan and size

Under Q4's recommendation, D9 is its own issue and PR first, since it closes a gap that exists
today. Then one build issue and one PR for disclosure, as #260's Q7 chose, in two commits: (1) the
blob on the read side (D1, D2, D14's read half); (2) disclosure on the submit side (D3 to D8, D14)
with the tests and the demo. D9 is small in code but touches every confirmation, so its PR's
weight is the full suite and the list of tests that needed a seeded store; together the two fit a
day shift. The fixture rebuild
for the demo's template needs `just build-contracts` and its CI check, as any guest change does.

## 9. Questions for György, decided 2026-12-08

György chose the recommended option for each question below.

**Q1. How does a consumed disclosed contract get its nullifier?** (recommended: **(a)**)
- **(a) A `reassignment_counter` field beside `domain` on `DisclosedContract`** (D8), copied from
  `ActiveContract`, default 0. A wrong value is refused by every holder's coverage check, so it
  needs no authentication. It is one field Canton does not have, because Canton has no nullifiers.
- (b) Put the counter inside the blob. The blob would then change whenever the contract moves, and
  a blob read from the update stream at creation would go stale after the first reassignment, with
  no way for the client to refresh it short of reading the ACS again; under (a) the client updates
  one number.
- (c) Refuse a consuming exercise of a disclosed contract. Simple, but it rules out a common use,
  such as a disclosed offer that a non-stakeholder accepts, and Canton allows it.

**Decided: (a).**

**Q2. When does the submitter authenticate a disclosed contract?** (recommended: **(a)**)
- **(a) As it is used, Canton's way.** The reader (D5) recomputes the id on every answer from the
  disclosed set and fails the request with `INVALID_ARGUMENT` naming the contract. A forged blob
  that the commands never read is ignored, as Canton ignores unused disclosures. A forged blob that
  is read never leaves the submitter.
- (b) All of them on arrival. Stricter, and it catches a client bug in an unused blob, but a client
  that attaches a standard bundle of disclosures (Canton apps do this for token rules) would see
  failures Canton would not give it.

Either way, recipients check every copy's integrity and, under D9, its existence, so the choice
changes only where an honest submitter stops, never what can commit.

**Decided: (a).**

**Q3. Where does the demo step go?** (recommended: **(a)**)
- **(a) In the ticket demo.** `ticket-lib` gains `TicketRules { organizer, event, price }`,
  signatory `organizer` and no observers, with a non-consuming `Purchase { buyer }` choice,
  controller `buyer`, that creates a `TicketAgreement`. The organizer reads the rules' blob from
  its ACS and gives it to `buyer`, whose participant has never seen the rules, and `buyer` buys a
  fourth ticket on its own. It is Canton's "rules contract" pattern (a token's or an app's rules
  disclosed to every user), it fits the demo that #277's video shows, and `bank` still sees no
  purchase, so the demo's existing check holds. It moves the `ticket` fixture.
- (b) A new `quote` guest and a demo of its own, with Canton's guide's `PriceQuotation` example.
  It touches no existing fixture, but it is one more guest and one more demo to keep.

**Decided: (a).**

**Q4. How does D9, the confirmer's inactive-input rule, land?** (recommended: **(a)**)
- **(a) Its own issue and PR, before the disclosure build**, which is then blocked by it. The gap
  exists today against a malicious submitting participant that declares informees correctly, so it is a fix worth reviewing on its
  own, with the full suite as its evidence, and disclosure never exists without it.
- (b) Inside the disclosure build, as its first commit. One PR fewer, but a protocol fix hides in a
  feature PR.
- (c) Not at all, and disclosure ships without it. Not recommended: any client could then have an
  honest participant use a contract that was never created, under the authority of whichever
  party it names as signatory.

**Decided: (a).**

## 10. Not in this design

`ContractIdFilter` and `GetContract`-style point reads of one contract by id; interface filters
(#264); contract keys (none in this repository); disclosure on `Reassign` (Canton's reassignments
have no disclosed contracts either); the in-transit ACS entries (#260's Q4); authentication and
`CanReadAs` on the read calls (#317); anything that lets a confirmer accept a view it could not
accept today.

## 11. Acceptance criteria

- `GetActiveContracts` and `GetUpdates` return a `created_event_blob` on each `CreatedEvent` when the
  filter asks for it, and none otherwise.
- `SubmitCommands`, `SubmitAndWaitForTransaction` and `Prepare` accept `disclosed_contracts`; a used
  disclosed contract is authenticated, feeds interpretation, the views, the ledger-time floor,
  routing and the nullifiers as D4 to D8 say, and an unused one changes nothing.
- A participant that holds no copy of a contract submits a request that exercises it, and the
  request commits.
- A confirmer hosting a confirming stakeholder of an input it does not hold rejects the view (D9),
  and the existing suite still passes with it.
- A forged, a fabricated, an archived, a wrongly placed and a wrongly counted disclosure each fail,
  at the layer §7 names.
- The tests and sabotage rows of §7 are in the PR, each row with what it reddened, and the demo step
  of Q3 runs.
