# Reading the ledger

A participant serves its parties' ledger the way a Canton participant's Ledger API v2 does: `StateService` for the active contracts at an offset and the ledger end, and `UpdateService` for the stream of updates and for one update by offset or by id. A submission can wait for the transaction it applied and get it back, with each exercise's result. The design is [`docs/design/260-read-api.md`](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/design/260-read-api.md), issue #260.

## The problem

Before it, a client learned only an outcome and a sequence number from a submission. To find a contract it had just created, or a contract another party had shared with it, it read the participant's SurrealDB store directly, in alt-canton's own record shapes. An exercise's result was discarded after interpretation, so a choice that returned the id of the contract it created could not tell anyone.

## How it works

**One offset per participant.** Each synchronizer numbers its sequences from 0, so a sequence says nothing across synchronizers. Every participant keeps its own counter, `counter:['ledger_offset']`, raised by one in the same SurrealDB transaction that writes an applied transaction or reassignment half. The first update is offset 1, there are no holes, and one apply worker writes every synchronizer, so the order needs no lock. Offsets are one participant's: the same transaction has different offsets on different participants.

**An update id names a transaction everywhere.** It is `<domain>:<sequence>`, the sequence its verdict landed at, so every participant that holds a transaction gives it the same id.

**Two shapes, as in Canton.** `ACS_DELTA` shows the creates and archives a requested party is a stakeholder of. `LEDGER_EFFECTS` shows the creates and exercises a party witnesses, each exercise with its result, its node id and its last descendant's. A party sees only what its participant hosted it for when the update applied, so a participant shows nothing for a party it does not host.

**A result is the confirmer's own.** Every participant that receives a view re-interprets it (check 3), so each keeps the results its own interpretation produced, as Canton indexes its own re-interpretation. A witness therefore reads the same result the submitter got back, without trusting the submitter for it.

**The active contracts at any offset.** The store keeps immutable facts: a create or an assignment activates a contract on a synchronizer, a consuming exercise or an unassignment deactivates it there. The ACS at an offset is every contract whose latest activation at or before it has no later deactivation. Each activation is one record, kept in `active` while it is open and moved to `deactivation` when it closes, so the read walks the contracts active at the ledger end and the ones closed after the offset, never the archived history before it (issue #338). This is Canton's head snapshot of active contracts, kept up to date by the write itself. The stream returns the open activations first, then the closed ones, so it is not sorted by contract id. A contract in transit is not returned yet; asking for one is refused as `UNIMPLEMENTED`.

**A stream with no end follows the ledger.** `GetUpdates` without `end_inclusive` reads up to the ledger end, then waits for the apply loop's next outcome and reads again.

**A contract's disclosable form, on request.** A filter, wildcard or template, can set `include_created_event_blob`, as in Canton. Every created event it matches then carries `created_event_blob`: the contract's every field its id commits to (salt, creation time, package, template, signatories, observers, arguments), as a versioned `ContractBlob` around the same `InputContract` a view carries. Where several filters match one event, for one party or several, their flags are ORed. Without the flag the field is empty. The blob is opaque to a client, and a stakeholder hands it to a party that does not see the contract, and that party attaches it to a command: [explicit disclosure](explicit-disclosure.md). A blob proves its own integrity, because its fields recompute its id, but not that the contract exists or is active: that is for the confirmers that hold the contract to judge (issue #364). `ledger_client::blob_contract` decodes one and checks its id.

**Reading by interface.** A filter may name an interface instead of a template, and ask for each matching contract's view of it, which the participant computes as it serves the event. [Interfaces](interfaces.md) describes both.

**Typed clients.** `altcanton_participant::ledger_client` builds commands from a contract's own types and decodes created events and exercise results back into them, so a contract and its client share one type definition. The ticket demo reads every id it needs this way.

A store written before offsets existed, or before the activation records, is refused at startup: start such a participant from an empty database.
