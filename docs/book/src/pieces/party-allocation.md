# Allocating parties at runtime

A participant allocates its own parties while it runs, through an admin service of its own, as a
Canton participant does through its Ledger API's `PartyManagementService`. No synchronizer admin
call and no restart is on the path. This is stage P2 of the
[runtime party allocation design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/design/315-runtime-party-allocation.md)
(issue #315). Uploading packages at runtime is stage P3, in
[Uploading packages at runtime](package-upload.md).

## The problem

Until P2, a party was placed with `just topology <synchronizer-url> add hosting ...`: the call went
to the synchronizer's `TopologyAdmin`, from the domain operator's machine, with the participant's
key file beside it. So every onboarding step needed the operator. Since stage P1 a hosting needs
only its owners' consent (see [The topology ledger](topology.md)), and the owner of a new local
party is the participant that creates it, so nothing stood in the way of the participant ordering
the hosting itself.

## How it works

**The party's id.** `AllocateParty` takes a hint, the party's name. The id is
`<hint>::<fingerprint of this participant's member key>`, so the participant is its owner. An
empty hint draws `party-<32 hex digits>`, Canton's `party-<UUID>`. A hint follows Canton's party
name rule: letters, digits, space, `:`, `-` and `_`, at most 185 characters (Canton's identifier limit, so the id fits
255), and never `::`, which separates the fingerprint.

**One key on every domain.** One hint names one party everywhere only if the participant signs
with one key on every domain. A gRPC domain signs with `--signing-keypair` and a chain domain with
its own `--keypair`, so a participant whose keys differ refuses to start.

**Ordering.** The participant builds the hosting, threshold 1 and itself the one host with
submission rights, takes the serial from its own folded state, co-signs it with its member key,
and broadcasts it through the domain's orderer, the one its submissions use, on gRPC and on Solana
alike. A dispatcher per domain collects pending hostings and orders up to 100 in one message, after
waiting at most 5 ms for more, as Canton's topology outbox sends up to `broadcastBatchSize` (100).
Several batches are in flight at once. At most one hosting per party is in flight, so two
requests for one party never compete for a serial.

**The answer waits for the fold.** The call answers once the participant's own apply loop has
read the hosting's sequence and folded it, so the party is usable from the next sequence when the
answer arrives. On the gRPC path the loop can fold before the order's call returns, so the loop
records what it did with each topology transaction it reads, and the call reads that record
rather than listening for it. The answers:

| Case | Answer |
|---|---|
| folded | the party, its domain, and the sequence it was ordered at |
| this participant already hosts it | `ALREADY_EXISTS`, naming its permission |
| another participant hosts it | `FAILED_PRECONDITION` |
| the fold refused it | `FAILED_PRECONDITION`, with the fold's reason |
| a bad hint, an unknown domain, or no domain named with several | `INVALID_ARGUMENT` |
| not folded within 60 s | `DEADLINE_EXCEEDED`: not known yet, so ask `GetParties` before retrying |

A party this participant removed is allocated again at the next serial.

**A deadline frees nothing early.** The work behind a call runs on its own, and keeps the party's
slot for up to twice the wait once it has it, whether or not the caller is still there. A retry
after `DEADLINE_EXCEEDED` therefore waits for the first hosting's outcome rather than ordering a
second one at the same serial, and answers `ALREADY_EXISTS` once the first has folded.

**Which domain.** The request may name one. With none named, a participant with one domain uses
it, and one with several refuses, as Canton's does.

**Listing.** `ListKnownParties` pages over every party the participant's topology knows, its own
and others', in id order, each with whether this participant hosts it and the domains it is hosted
on. **Every page reads the state the first page read**: the page token carries each domain's
sequence, and the topology keeps its history, so a party allocated between two pages never shows
up on the second. `filter_party` keeps the parties whose id starts with a prefix; a page is a key
range read, so it costs its own entries, not the domain. `page_size` follows Canton's rule: 0
lets the server choose, here its maximum of 10,000, and a negative size or one over the maximum
is `INVALID_ARGUMENT`. The token is this participant's own and carries no filter, so a later page
asked with another filter reads the same snapshot under the new prefix. `GetParties` reads named
parties, a party named twice answered once, and `GetParticipantId` the participant's id.

**Where it is served.** On `--admin-listen`, an address of its own, never `--listen`. Allocation
changes the domain's shared state. Without `--auth` anyone who reaches the address may call it.
**With `--auth`, every call needs a token whose user holds `ParticipantAdmin`** (issue #415): the
address verifies tokens as `--listen` does, so a call without a valid one is `UNAUTHENTICATED`, and
any other user is `PERMISSION_DENIED`. The address is plaintext, with no TLS, and the participant
warns at start when it is not a loopback address, since a token would cross the network in clear;
the demos bind it to loopback.

## External parties

Stage P4 onboards an external party, one whose own key signs its submissions, through the same
service, as Canton's `GenerateExternalPartyTopology` and `AllocateExternalParty` do. The party's
key never reaches the participant:

```text
 wallet                                     participant (host)
 GenerateExternalPartyTopology(name, key) ->
                                          <- the party's key set and its hosting here, unsigned,
                                             with their signing hashes and the domain
 check both are exactly what was asked; recompute each hash; sign both with the party's key
 AllocateExternalParty(signed) ----------->  check the shape and the signatures, co-sign the
                                             hosting, order both in one message, the key first
                                          <- the party id and the sequence, once both are folded
```

**What is generated.** The party is `<name>::<fingerprint of its key>`. Its key set holds that key
alone, and its hosting names this participant alone with `Confirmation` at threshold 1: an
external party signs its own submissions, so its host needs only to confirm for it, and Canton
refuses an external party hosted with `Submission`. Each transaction takes the serial after its
key's last one, so a party whose hosting was removed is onboarded again the same way.

**What the wallet checks.** `altcanton-wallet allocate` refuses to sign unless the key set is its
own key alone, the party id is the name it chose with that key, the hosting names the participant
it dialled (as that participant's `GetParticipantId` answers) alone with `Confirmation` at
threshold 1, the domain is the one it asked for when it named one, and each hash is the signing
hash it recomputes for that domain. A participant that answered with anything else gets no signature.

**What the participant checks, before anything is ordered.** Exactly one key set and one hosting,
both replacements, for one party; no `Submission`, this participant the one host, with
`Confirmation`; a key set whose threshold is 1 to its size and one of whose keys names the party;
every key of the set signing the key set, which is how a new key proves possession, and the set's
threshold signing the hosting, each signature verifying over that transaction's hash on this
domain, a signer named twice kept once. Any other request is `INVALID_ARGUMENT`. Under the party's
lock it then refuses a party that is already hosted, as `ALREADY_EXISTS` here or
`FAILED_PRECONDITION` elsewhere, and an onboarding whose serials another transaction has since
taken, as `FAILED_PRECONDITION`: generate it again. Last it dry-runs the key set's fold on the live
state, so a key on a scheme the domain does not accept, or a rotation of an existing key set that
lacks that set's threshold, is refused as `FAILED_PRECONDITION` before ordering too.

**What the fold can still refuse after ordering** is the hosting alone: a participant that is no
longer a member, or a party whose removed hosting named another host (H6 fixes a party's hosts).
The answer then says that the key set folded and the hosting was refused, and the key set stays
without a host until the party's next onboarding rotates it to itself. A folded hosting is always
answered as this call's party, since it folds only on its party's key set.

**One message, the key first.** A hosting folded before its party's key would make the party
local, and a key after a hosting is refused, so the dispatcher never splits a request's
transactions: one that would take a batch past its size opens the next batch, and one larger than
a batch travels alone. The call answers as `AllocateParty` does, once the participant's apply loop
has folded both.

```sh
just party keygen carol.json
just party allocate http://127.0.0.1:50071 carol.json carol
just party submit http://127.0.0.1:50061 carol.json carol --create <module>:<template> amount=3
```

`just party register <synchronizer-url> ...` remains, the older path through the synchronizer's
admin call with the participant's key file beside it.

## Using it

```sh
altcanton-participant --id p1 ... --listen 127.0.0.1:50061 --admin-listen 127.0.0.1:50071

just parties allocate http://127.0.0.1:50071 alice
just parties allocate http://127.0.0.1:50071 alice --domain domain-a
just parties list http://127.0.0.1:50071 --filter al
just parties get http://127.0.0.1:50071 alice::<fingerprint>
just parties id http://127.0.0.1:50071
just parties list http://127.0.0.1:50071 --token-file admin.jwt
```

Under `--auth`, `--token-file <path>`, anywhere after the verb, sends the token in that file.

`allocate` prints the new party's id. The participant must be a member of the domain first;
`just topology ... add member` still admits it, since the domain decides who joins. The network,
ticket and multi-domain demos allocate every local party this way. The multi-host demo still
orders its party through `just topology`, because a party with several hosts is out of P2's scope.

## Compared with Canton

The service, its calls and its field names are Canton's (`party_management_service.proto`,
`ApiPartyManagementService.allocateParty`, `PartyOps.allocateParty`, read at `digital-asset/canton`
`3694e3f` on 2026-12-08). The departures:

- **An existing hosting is not extended.** Canton's `allocateParty` adds this participant to a
  party another participant hosts. Here a party's hosts are fixed at its first hosting, so the
  call answers `FAILED_PRECONDITION`.
- **No users, identity providers or party metadata.** Canton's `user_id`, `identity_provider_id`
  and `local_metadata` fields are reserved; the first waits for issue #317.
- **A separate address.** Canton serves party management on the Ledger API itself. Here it gets
  `--admin-listen`, which verifies tokens under `--auth` as `--listen` does.
- **Every call is the administrator's.** Canton (`PartyManagementServiceAuthorization.scala`,
  read 2026-12-10 at `3694e3f`) lets any user read the participant's id, read the parties it may
  read as, and allocate a party for itself. Here all four calls need `ParticipantAdmin`, because
  the requests carry no `user_id` and rights have no API areas (issue #399).
- **The 5 ms linger is ours.** Canton's outbox sends what it holds; the linger lets allocations
  that arrive together share a message.
- **The 60 s wait is a constant of ours.** Canton bounds the same wait with its configurable
  `managementServiceTimeout`. A call answers `DEADLINE_EXCEEDED` after it, and the work goes on
  behind it, as described above.
- **The answer carries the sequence** the hosting was ordered at, which the demos print.
- **An external party is hosted here alone.** Canton's `GenerateExternalPartyTopology` takes other
  confirming and observing participants and a threshold; here a party's hosts are fixed at its
  first hosting, which every host signs, so a multi-host external party is still ordered with
  `just topology`. The party's key and its hosting are signed one by one: Canton's multi-hash, one
  signature over every transaction, is not offered.
- **An onboarding is exactly a key set and a hosting the party signed.** Canton also takes a
  namespace delegation, a hosting the party did not sign (the host alone authorizing it), or keys
  inside the hosting; here the party's key set is its own mapping, which must come first.
- **Signatures are checked before ordering.** Canton deduplicates them and leaves the rest to its
  topology manager; here a signature by another key, or one that does not verify, is
  `INVALID_ARGUMENT`, and the key set's fold is dry-run, so most refusals order nothing.
- **A party hosted elsewhere is `FAILED_PRECONDITION`**, as for a local party; Canton's
  `ExternalPartyAlreadyExists` is `ALREADY_EXISTS` wherever the party is hosted. Generating the
  topology of a hosted party is refused too, where Canton's call does not look.
