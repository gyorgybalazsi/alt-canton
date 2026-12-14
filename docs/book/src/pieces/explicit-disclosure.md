# Using a contract you do not see

A party can use a contract its own participant does not store, if a stakeholder gives it the contract's disclosed form. This is Canton's explicit disclosure (issue #316, [`docs/design/316-explicit-disclosure.md`](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/design/316-explicit-disclosure.md)). It is how reference data, such as a price feed, a token's rules or an event's ticket rules, is shared without making every reader an observer.

**A stakeholder reads the blob.** A [read API](read-api.md) filter that sets `include_created_event_blob` returns each created event with its `created_event_blob`: every field the contract's id commits to. The stakeholder hands the blob to the user off-ledger.

**The user attaches it.** `SubmitCommandsRequest.disclosed_contracts` is a list of `DisclosedContract { created_event_blob, contract_id, template_id, domain, reassignment_counter }`, Canton's message with `domain` for `synchronizer_id` and one field of ours, the counter. `SubmitCommands`, `SubmitAndWaitForTransaction` and `Prepare` all take it. `ledger_client::disclose` builds one from an `ActiveContract` read with the flag, and `disclose_created` from a created event read off the update stream.

**Checked on arrival.** Before anything runs, the participant refuses as `INVALID_ARGUMENT` an empty blob, one that does not decode, a `contract_id` or `template_id` that is not the blob's, and two entries with one id and different contents. Identical repeats are kept once.

**Read before the store, and authenticated on use.** Interpretation reads a disclosed contract before the participant's own store. Each answer must recompute its id from its contents, or the request is refused as `INVALID_ARGUMENT`, naming the contract, before anything is ordered. A disclosed contract the commands never read changes nothing, as in Canton, so a client may attach a standard bundle.

**What a used disclosed contract does.**
- Its copy goes into every view that uses it, exactly as a held input's does, so every recipient checks it.
- Its creation time is a floor under the request's ledger time.
- Its `domain` prescribes the request's synchronizer. Two used ones that name different synchronizers, one that names another synchronizer than the request's, or one that names a synchronizer this participant does not order on, are refused as `INVALID_ARGUMENT`. An empty `domain` reads as unset. A disclosure the commands never read steers nothing. The router then pulls the request's held inputs to that synchronizer, as it does for a named synchronizer. A disclosed contract the participant holds is routed by where the participant holds it, and a disclosure that names another synchronizer is refused as `FAILED_PRECONDITION`: it is usually stale, and the client reads it again.
- A consumed one that the participant does not hold declares its nullifier from the disclosed `reassignment_counter`, 0 when absent. Canton has no nullifiers, so this field is ours. A wrong counter needs no check at the submitter: every holder recomputes the nullifier from its own counter and rejects the request as `undeclared_consumption`.
- Nothing of it is stored. It never enters the submitter's active contracts or its ACS commitments.

**Integrity is not existence.** Anyone can compute a self-consistent blob of a contract that was never created, because the salt is free. What stops it is the confirmers' rule from issue #364, Canton's `InactiveContracts`: a host of a confirming stakeholder of a used contract that it does not hold as active rejects the view as `consistency`. A fabricated contract's signatory's host never stored it, and an archived contract's host holds it archived, so both are rejected after ordering, and nothing commits.

**Visibility, never authority.** Disclosure gives the submitter's participant a copy, not a right. The pattern that works is Canton's guide's: a choice whose controller comes from its argument, with the business checks in its body, which then runs under the contract's signatories' authority. The ticket demo's `TicketRules { organizer, bank, price }` has a nonconsuming `Purchase { buyer, cash_id }`, controller `buyer`, which takes only the buyer's own cash, issued by the rules' `bank`, at the price; `TicketVoucher` has a consuming `Redeem { holder }`.

**Departures from Canton.** `reassignment_counter` is ours (nullifiers), and so is the refusal of one contract disclosed twice with identical blobs but a different synchronizer or counter. The blob is our own encoding, a versioned `ContractBlob` around the `InputContract` a view carries. A held contract whose disclosure names another synchronizer is refused as stale, a case Canton's routing does not have. There is no switch to turn disclosure off, as Canton has none at the commit read.

## Code

- [`disclosure.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-participant/src/disclosure.rs): the arrival checks, the disclosed reader, the prescribed synchronizer
- [`request.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-participant/src/request.rs): the contract index, the input synchronizers and the nullifiers
- [`explicit_disclosure.rs`](https://github.com/gyorgybalazsi/alt-canton/blob/main/crates/altcanton-participant/tests/explicit_disclosure.rs): the tests, end to end on two participants and two synchronizers
