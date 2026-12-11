# #315 — Let a participant allocate parties and upload packages while it runs

**Issue:** [#315](https://github.com/gyorgybalazsi/alt-canton/issues/315), a participant admin API
to allocate parties and upload packages while the node runs, as Canton's participant does.

**Status:** design. György merged it on 2026-12-08 after asking how packages are stored; the
recommended answers to Q1 to Q9 stand unless he changes one. §9 lists the open
questions, each with a recommendation. **Q1 is the decision the issue asks to settle first: who
signs a party allocation.** An independent review on 2026-12-08 found one blocker and six major
gaps in the first draft; this version carries the fixes, and §3 now names what (A) costs.

**Sources.** The repository was read at `180ed96` (main, 2026-12-08), which includes #332 U3's
lineage check. Canton was read on
2026-12-08 at `digital-asset/canton` `3694e3f` (2026-11-23), the revision #260 and #270 read.
Paths are abbreviated: `LA/` is `community/ledger-api-proto/src/main/protobuf/com/daml/ledger/api/v2/admin/`,
`T/` is `community/base/src/main/scala/com/digitalasset/canton/topology/`, `P/` is
`community/participant/src/main/scala/com/digitalasset/canton/participant/`.

- `LA/party_management_service.proto`: `PartyManagementService` (`AllocateParty`,
  `AllocateExternalParty`, `GenerateExternalPartyTopology`, `ListKnownParties`, `GetParties`,
  `GetParticipantId`).
- `LA/package_management_service.proto`: `PackageManagementService` (`UploadDarFile`,
  `ValidateDarFile`, `UpdateVettedPackages`, `ListKnownPackages`).
- `community/ledger/ledger-api-core/.../services/admin/ApiPartyManagementService.scala`,
  `allocateParty` and `generatePartyName`: how the party id is formed and how the call waits.
- `P/sync/CantonSyncService.scala`, `allocateParty` and `uploadDar`; `P/sync/PartyAllocation.scala`;
  `P/topology/PartyOps.scala`, `allocateParty` and `allocateExternalParty`.
- `T/transaction/TopologyMapping.scala`, `PartyToParticipant.requiredAuthInternal` and
  `VettedPackages.requiredAuth`: who authorizes what.
- `community/base/src/main/protobuf/com/digitalasset/canton/protocol/v30/topology.proto`
  (`VettedPackages`, `PartyHostingLimits`) and `.../v30/synchronizer_parameters.proto`
  (`ParticipantSynchronizerLimits`, `OnboardingRestriction`).
- `community/base/.../config/TopologyConfig.scala`, `broadcastBatchSize`, and
  `community/common/.../topology/StoreBasedSynchronizerOutbox.scala`: how a participant pushes its
  topology.

The repository's own readings of Canton's topology, `docs/superpowers/specs/2026-09-27-altcanton-canton-topology-reading.md`
("the topology reading") and the piece 5 design's K7 and K12, are the starting point. **The rule
is reimplement, never port**: the messages below are ours, shaped after Canton's, and every
departure is named.

---

## 1. The problem, in one paragraph

**A participant can neither allocate a party nor take a new package while it runs.** A party is
placed with `just topology <url> add hosting <party> <host>...`, which calls the synchronizer's
`TopologyAdmin` (`crates/altcanton-proto/proto/topology.proto`): the synchronizer fills the
serial, signs with the domain's topology key, and orders the transaction. The participant only
co-signs, from a key file, through the client tool. Packages load at startup from
`--component module=path` (`crates/altcanton-participant/src/config.rs`), and a vetting goes
through the same synchronizer call. **So every onboarding step needs the domain operator's
machine and a restart of the participant.** In Canton, an application allocates a party and
uploads a DAR through the participant's Ledger API, and never talks to the synchronizer.

## 2. What Canton does

**A local party belongs to its participant's namespace, and the participant alone authorizes
it.** `ApiPartyManagementService.allocateParty` forms the id as
`UniqueIdentifier.create(partyName, syncService.participantId.namespace)`, where `partyName` is
the request's `party_id_hint`, or `party-<random UUID>` when the hint is empty
(`generatePartyName`). `PartyOps.allocateParty` builds a `PartyToParticipant` with
`threshold = 1` and this participant at `Submission`, and calls the synchronizer topology
manager's `proposeAndAuthorize` with `expectFullAuthorization = true`. The participant's own
namespace key signs. **No synchronizer key signs**: `PartyToParticipant.requiredAuthInternal`
asks for the party's namespace and the hosting participants, and nothing else.

**The same holds for vetting.** `VettedPackages.requiredAuth` is `RequiredNamespaces(participantId)`,
the participant alone. The synchronizer's owners sign only the synchronizer's own mappings
(`SynchronizerParametersState`, the mediator and sequencer states) and, on a synchronizer with
`OnboardingRestriction` set to restricted, the participant's admission.

**The synchronizer cannot cap parties or packages any more.** `ParticipantSynchronizerLimits`
keeps only `confirmation_requests_max_rate`; `max_num_parties` and `max_num_packages` are reserved
fields. `PartyHostingLimits` survives with its `quota` field reserved. Canton's protection
against a participant flooding a synchronizer is sequencer traffic control
(`TrafficControlParameters`), which charges every submission, topology included.

**The transaction reaches the synchronizer as an ordinary broadcast from the participant.** The
participant's outbox (`StoreBasedSynchronizerOutbox`) sends its authorized transactions to
`AllMembersOfSynchronizer`, up to `broadcastBatchSize` (default 100) per message. Every member,
the participant included, validates it on receipt (the topology reading, §6).

**The call waits until the party is usable.** `allocateParty` tracks the allocation through
`partyAllocationTracker.track(..., managementServiceTimeout)`, which completes when the indexer
sees the party appear, and only then returns `PartyDetails`.

**The synchronizer is chosen by the caller, or inferred when there is one.**
`CantonSyncService.allocateParty` uses `synchronizer_id` when given, the only connected
synchronizer otherwise, and fails with `PartyAllocationCannotDetermineSynchronizer` when there are
several. A party already hosted here fails `MappingAlreadyExists`, reported as "Party already
exists". After a `Remove`, allocation re-creates the party at the next serial (`PartyOps`, "in
case of a REMOVE we let the serial auto detection mechanism figure out the correct next serial").

**An external party is allocated through the same service.** `GenerateExternalPartyTopology`
builds the transactions for a public key, the client signs them with the party's key, and
`AllocateExternalParty` takes the signed transactions; `PartyOps.allocateExternalParty` adds the
participant's signature (`extendSignature`) and submits.

**A DAR upload validates, stores and, by default, vets.** `UploadDarFile` takes the DAR's bytes, a
`VettingChange` (vet all by default, or none) and a `synchronizer_id` (inferred when there is
one); with vetting on, the upgrade-compatibility check runs against the packages already vetted
there. `ValidateDarFile` runs the same checks and changes nothing. `UpdateVettedPackages` vets or
unvets packages already known. `ListKnownPackages` returns each package's id, size, `known_since`,
name and version.

**`ListKnownParties` pages over every party the participant's topology knows**, local or not,
with `is_local` on each. "Subsequent pages use the same topology snapshot as the first page",
through the page token.

**Users, identity providers and party metadata** (`user_id`, `identity_provider_id`,
`local_metadata`) sit on the same messages. They serve Canton's Ledger API authorization, which
alt-canton does not have (§17 of the 3d design ships no authentication).

## 3. The decision first: who signs a party allocation (Q1)

**Today two kinds of key sign a hosting**: the domain's topology key, always (piece 3's T3), and
the owners the mapping names, through `Topology::consent` (piece 5's K7, piece 6's H7). For a
local party the owner is the participant whose member key the party's fingerprint names (K12),
so **the participant's consent is already there**. The question is only whether the topology key
must sign as well.

- **(A) Canton's rule: the owners alone, for the owners' mappings. Recommended.** `Hosting`,
  `PartyKey` and `VettedPackage` need exactly the consent `Topology::consent` already computes,
  and no topology key signature. `Member` and `DomainParameters` keep the topology key, so the
  domain still decides who joins and what its parameters are. A participant signs a local party's
  hosting with its member key and broadcasts it itself.
- **(B) Keep the topology key on every mapping, and have the participant ask the synchronizer.**
  The participant's `AllocateParty` calls the synchronizer's `TopologyAdmin.Order` with its own
  co-signature. The domain can refuse a party it does not want, which Canton's synchronizer cannot
  do. It keeps the synchronizer process on the path of every allocation, a call Canton does not
  make, and the topology key stays one of the signatures every hosting change needs, though not
  a sufficient one since K7.
- **(C) Make it a domain parameter.** A `DomainParameters` flag chooses (A) or (B) per domain, the
  way Canton's `OnboardingRestriction` chooses for participants. More rules to test for a choice
  nobody has asked for yet.

**Why (A).** It is Canton's rule (§2), and György's standing rule is to follow Canton. It removes
the synchronizer from a call that Canton-scale onboarding makes millions of times. It also narrows
a gap: under (A) the topology key signs no hosting, so a leaked one can no longer change an
existing party's hosting. It can still admit a rogue member, which then creates parties of its
own, and on a chain domain, where the topology key is also the mediator's member key
(`altcanton-sync/src/on_chain.rs`, `genesis`), it can create parties hosted on the mediator.

**What (A) gives up, in three places:**

1. **The domain's say over which parties a member hosts**, which is what K7 rejected "owners
   alone" for in piece 5 ("the domain admits whoever asks"). Under (A) the domain still admits
   every *member*, and a member can create parties only in its own namespace (K12), so the domain
   admits a participant and with it whatever that participant hosts, as in Canton. **This
   reverses that line of K7**, which György approved on 2026-10-02.
2. **The domain's power to evict a member.** A member that hosts a party or vets a package cannot
   be removed (`Topology::check`, `MemberHostsParty` and `MemberVetsPackage`, which piece 3's T5
   added to close Canton's dangling-host gap), and only the owner or the sole host removes a
   hosting. Today the operator co-signs every hosting, so no member reaches that state without
   it. Under (A) a member makes itself unremovable by allocating one party. Canton has no such
   lock: it removes the member (and `disableMember` on the sequencer), and a snapshot silently
   drops a host that is no longer a member (the topology reading, §5). Q8 asks how to restore
   eviction.
3. **The operator's gate on vettings.** The fold pins a package's module and version for every
   participant on its first vetting (`PackageModuleChanged`, `PackageVersionChanged`). Today the
   topology key signs each vetting, so only the operator can trip that pin. Under (A) any member
   that learns a package's hash can vet it under a wrong module or version first, and every honest
   vetting of that package on the domain is refused after it. R16 scopes the pin to each
   participant, which is safe because each participant checks `module()` and `version()` itself
   at load and when it runs a build.

So it is György's to decide, with Q8 alongside.

## 4. Decisions

Each assumes Q1 is (A). Under (B), R1 and R3's ordering path change and the rest stands.

- **R1. The topology key is required on `Member`, `DomainParameters` and `DomainKey` only.**
  (`DomainKey`, the domain's own key mapping, was left out of this list until P1 built it; it is
  the synchronizer's own mapping in Canton's sense too.) `check_and_fold`
  (`crates/altcanton-validation/src/topology.rs`) requires the topology key's signature on a
  domain-owned mapping. **On an owner's mapping it is optional: verified when present, and the
  transaction refused when it does not verify**, so nothing unchecked is stored (K8's aim). It
  cannot be refused outright: every hosting, party key and vetting ordered before this change
  carries it, and **a chain mediator re-folds its whole history with `check_and_fold` at every
  start** (piece 3's T9, `on_chain.rs`), as does a member admitted later that reads earlier
  broadcast leaves. `consent_and_fold`, which a restarted participant uses to rebuild from its
  store (`rebuild_topology`), never checked the topology signature. The signing hash does not
  change.
  **The wire and the store change with it**: `SignedTopologyTransaction.signature` becomes an
  `Option`; the decoder (`altcanton-proto/src/topology.rs`) accepts an absent field 6 and the
  store's `signature` property (`altcanton-view/src/topology.rs`) becomes optional.
  `TopologyAdmin.Order` keeps working for every mapping: for an owner's mapping the synchronizer
  orders the client's co-signatures without adding its own, so `just topology` still drives
  multi-host parties and member admission.
  **A topology envelope must travel alone.** A participant's apply loop drops the other envelopes
  of a delivery that carries topology (`altcanton-participant/src/run.rs`, after the topology
  fold), on the premise that the synchronizer orders topology in a message of its own; the
  mediator processes them. Any member can now order topology, so both sides refuse a topology
  transaction in a message whose **broadcast** envelopes carry anything else, and R6's
  dispatcher sends topology-only messages. The rule reads the broadcast envelopes only, because
  a node sees the broadcast envelopes and the ones addressed to it, never another member's (§7.1):
  a rule over every envelope would let two nodes judge one message differently, and their
  topologies would part. (P1 found this; the first wording said "anything else".)
  **A synchronizer with no topology key still folds nothing**, as today. Only tests build one: the
  binary already refuses to start without `--topology-keypair` (`altcanton-sync/src/config.rs`).
- **R2. A local party's id is `<hint>::<fingerprint of this participant's member key>`.** An empty
  hint becomes `party-<128 random bits, hex>`, Canton's shape with our spelling of its UUID. The
  hint follows Canton's party-name rule, US-ASCII letters, digits, space, colon, minus and
  underscore, at most 255 characters, and must not contain `::`; `PartyId` itself checks only the
  last two (`altcanton-model/src/ids.rs`, `split`). **One hint gives one id on every domain only
  if the participant signs with one key everywhere.** K2 intends one keypair per process, but the
  configuration does not hold it: gRPC domains sign with `--signing-keypair` and each chain domain
  with its own `--keypair` (`altcanton-participant/src/config.rs`). Then one hint names two
  parties, and the second domain's hosting fails K12's `FingerprintMismatch`, so the router
  cannot host one party on both. **P2 refuses at start a participant whose member keys differ
  across its domains** (Q7). Canton gets this from the participant's one namespace.
- **R3. `AllocateParty` orders the hosting itself and waits until it has folded it.** It builds
  `Hosting { party, threshold: 1, hosts: {self: Submission} }`, Canton's `PartyOps` shape, takes
  the serial from its own folded state (1 for a new party, the next one after a `Remove`), signs
  with its member key over the domain-bound hash, and submits a broadcast through the domain's
  `Orderer`, the one the router already holds, on the gRPC and the Solana path alike. It then
  waits until its own apply loop has read that sequence. **Folded: it returns the party, usable
  from the next sequence (T2). Refused: it returns the fold's `TopologyRejection` as
  `FAILED_PRECONDITION`. Not read within `ADMIN_WAIT` (60 s): `DEADLINE_EXCEEDED`.** On the gRPC
  path the apply loop can fold the sequence before `Orderer::submit` returns, so the outcome is
  kept, not only announced: the apply loop writes each topology envelope's outcome, a decode
  failure included, into a map keyed by `(domain, sequence, index)` with bounded retention, and
  the call reads it after the submit returns or waits on it. The existing `outcomes` broadcast
  channel drops messages for a slow reader, so it is not that map. Today a refusal is only logged
  (T11).
- **R4. The domain is named or inferred, as in Canton.** `domain` is optional; with one configured
  domain it is that one, with several it is `INVALID_ARGUMENT`, "cannot determine the domain".
  Allocating an existing party on a second domain is a fresh hosting there, and allowed.
- **R5. An existing hosting decides the answer before anything is ordered.** Active and naming
  this participant: `ALREADY_EXISTS`, whose details name this participant's permission, since a
  hosting `just topology` made may give it less than `Submission`. Active and not naming it:
  `FAILED_PRECONDITION`. **This departs from Canton**, whose `PartyOps.allocateParty` adds this
  participant to an existing `PartyToParticipant`; here H6 fixes a party's hosts at creation.
  Removed: re-created at the next serial, which the fold allows because the owner signs (H7).
  **The dispatcher (R6) holds at most one transaction per mapping key in flight** and tracks its
  pending serial, so an allocate and a remove, a vet and an unvet, or two identical requests never
  take one serial. A `BadSerial` can still come from `just topology` ordering on the same key at
  once; the call then re-reads the state and answers what it finds, never a guess.
- **R6. Allocations are batched into one ordered message.** A dispatcher per domain collects
  pending transactions and sends up to 100 per message, one envelope each, flushing when the batch
  is full or after a short linger (5 ms). This is Canton's outbox and `broadcastBatchSize`. The
  fold already reads every envelope of a message in order, so one sequence carries many parties.
  **Batches are pipelined, several in flight at once**, because R5 keeps each mapping key to one
  of them. That matters on Solana, where one submit takes 2.4 to 2.7 s (CLAUDE.md): one batch at a
  time would allocate about 40 parties a second, and a million in about 7 hours.
- **R7. Topology gets the indexes a million parties need.** Several reads scan every mapping key
  in `history` (`altcanton-model/src/topology.rs`), and once members can allocate freely they run
  over every party:
  - `consent` calls `owner_latest` on every hosting, so the n-th allocation costs O(n) and a
    million cost O(n²);
  - every delivery calls `parties_of` and `confirming_parties_of` (`run.rs`), and both go through
    `parties_with`; `hosted_anywhere` scans the same way;
  - `members(seq)` scans every key, for every batch the relay and the chain readers attribute;
  - the vetting pin and the `DuplicateKey` check walk the whole history;
  - the synchronizer's admin dry run clones the whole `Topology` per call (`sync/topology.rs`).
  P1 adds history-aware indexes beside `history`, each answering "as of sequence": fingerprint to
  member, host to hosted parties, and the member list by sequence; the pin moves to R16's
  per-participant index; the dry run checks against the live state without a clone. **P1's PR
  measures one delivery's cost, one batch attribution and one allocation's fold at 10⁵ and 10⁶
  parties, before and after.**
- **R8. `ListKnownParties` reads one snapshot across its pages.** Each page is ordered by party id
  and filtered by an optional prefix. The page token carries the last party id and, per domain,
  the sequence the first page read, and every later page reads the state as of those sequences,
  which `Topology` already answers (`parties_of(member, seq)`, `hosts(party, seq)`). This is
  Canton's guarantee, and it costs nothing here because the fold keeps history. Each entry carries
  the party, `is_local`, and the domains it is known on. `GetParties` reads named parties, and
  `GetParticipantId` returns the node's id.
- **R9. `UploadPackage` takes a component and its source id, and the participant runs every check
  it can run on bytes.** In order: admission (`altcanton-execution::admission`), the `module()` and
  `version()` exports, and #332 U3's lineage check, which the registry runs at load
  (`altcanton-execution/src/host.rs`, `check_lineage`). Then it stores the component
  and registers it, and, unless asked not to, vets it (R11). **The source bundle is rebuilt by the
  client, not the participant** (Q4): `just packages upload <url> <bundle-dir>` runs
  `altcanton_bundle::vetting`, as `just topology vet` does today, and sends the rebuilt bytes with
  the bundle's `SourceId`. A component is about 200 KB (the fixtures run 183 to 245 KB), so the
  call is unary under tonic's default 4 MiB decode limit, which stays: without `--auth` the address is
  unauthenticated, and a larger limit only widens what one call can make the node hold. Uploading a package already
  known answers OK and changes nothing, as re-uploading a DAR does. `ValidatePackage` runs the
  same checks and stores nothing.
- **R10. A package is stored in the participant's database and joins the running registry.** A
  `package` table holds the package id, module, version, source id, the bytes and `known_since`,
  so a restart loads every uploaded package beside the `--component` ones, and a participant's
  whole state is in one database, as Canton keeps DARs in its own. **The registry becomes one
  long-lived object.** Today `Interpreter::new` (`altcanton-execution/src/interp.rs`) builds a
  `ComponentRegistry` from `(module, path)` pairs on every request: it reads each file, runs
  admission, compiles through the cache and instantiates each component for `identity_of`, from
  two copies of the list (the apply loop's and the submission service's) plus a startup check in
  `main.rs`. Packages are never removed, so that per-request cost would grow with every upload.
  **`--component` goes through the same path as an upload** (György, 2026-12-08): at start each
  `--component` file is checked as R9 checks an upload and written to the `package` table, a
  package already there being a no-op, so the database is the one place a participant's packages
  live and the files are only a way to import them. P3 then builds one registry at start from the
  `package` table alone, shares it between the apply loop and the submission service, and has an
  upload build the next registry from the current one plus the new component and swap it in
  atomically, so a request in flight keeps the one it started with. The registry then loads from
  bytes, not paths. **A package is registered before it is vetted**, so this participant never
  vets what it cannot run. Nothing unloads a package: a contract runs the build it was created
  under. `--store-uri` and `--listen` stop requiring a `--component` (`config.rs`), so a
  participant can start empty and take its packages by upload.
- **R11. Vetting is the participant's own transaction, ordered the same way.** `UploadPackage`
  vets by default on the named or inferred domain (`vetting: VET` or `DONT_VET`, Canton's
  `VettingChange`), and `UpdateVettedPackages` vets or unvets a package already loaded. Both build
  `VettedPackage { participant: self, module, package, version, source }`, sign with the member
  key (its consent today) and order it as R3 does. Since U3 the lineage check runs at load, so a
  build that reaches vetting already fits its module's lineage.
- **R12. `ListKnownPackages` lists every loaded package**: id, module, version, source id, size,
  `known_since`, and the domains it is vetted on.
- **R13. The admin services are Canton's, on an address of their own.** A new
  `crates/altcanton-proto/proto/admin.proto` holds `PartyManagementService` and
  `PackageManagementService`, with Canton's service, call and field names where the field exists
  here. **Authorization follows #317** (the API auth design, PR #352): with `--auth` on, every
  call here requires Canton's `ParticipantAdmin` right, checked by #317's auth layer. **They are
  served only on a separate `--admin-listen` address**, and not at all without it, so a node
  never offers them on its client port (Q3). **Amended by #415 (PR 437):** this section first
  moved them to `--listen` under `--auth` and refused `--admin-listen` there, as Canton serves
  them beside the Ledger API. #415 instead keeps `--admin-listen` under `--auth`, behind the same
  auth layer as `--listen`, so a client keeps one admin URL whether `--auth` is on or off and the
  admin calls never share the client port; no unauthenticated admin door is left open, because
  the layer refuses a call without a valid token and each handler requires `ParticipantAdmin`.
  This is a named departure from Canton. Canton's
  `user_id` field, which grants the new party's act-as right to a user, waits for #317's users
  and is reserved until then.
- **R14. External parties are allocated through the participant too** (Q2). `GenerateExternalPartyTopology(domain, public_key, hint)`
  returns the `PartyKey` and `Hosting` transactions with their serials and the hashes to sign;
  `AllocateExternalParty(domain, transactions, signatures)` checks the party's signatures, adds
  this participant's co-signature, orders both in one message, and waits as R3 does. The wallet
  (`altcanton-participant::wallet`) signs. This replaces the key-file path for the common case;
  `just topology` keeps the rest (multi-host, rotation).
- **R15. The demos allocate through the participant.** Each demo's `add hosting` lines become
  `AllocateParty` calls, and its vettings become `UploadPackage` calls where the demo starts a
  participant with no `--component`. Member admission stays with `just topology`.
- **R16. A vetting pins a package's module and version per participant, not domain-wide.** The
  fold refuses a participant's vetting whose module or version differs from that participant's
  own earlier vetting of the same package, and no longer compares across participants. A wrong
  claim by one member then binds only that member, and its own registry refuses to run the build
  under the wrong module (`module()` at load) or version (`Interpreter::with_vetted`). The
  domain-wide pin was safe only while the operator signed every vetting (§3, cost 3).

## 5. The wire, in outline

```proto
service PartyManagementService {
  rpc GetParticipantId(GetParticipantIdRequest) returns (GetParticipantIdResponse);
  rpc AllocateParty(AllocatePartyRequest) returns (AllocatePartyResponse);
  rpc GetParties(GetPartiesRequest) returns (GetPartiesResponse);
  rpc ListKnownParties(ListKnownPartiesRequest) returns (ListKnownPartiesResponse);
  rpc GenerateExternalPartyTopology(...) returns (...);   // P4
  rpc AllocateExternalParty(...) returns (...);           // P4
}
message AllocatePartyRequest  { string party_id_hint = 1; reserved 2, 3, 4, 6; string domain = 5; }  // 6: user_id, after #317
message AllocatePartyResponse { PartyDetails party_details = 1; uint64 sequence = 16; }
message PartyDetails { string party = 1; reserved 2, 4, 5; bool is_local = 3; repeated string domains = 16; }
message ListKnownPartiesRequest  { string page_token = 2; int32 page_size = 3; string filter_party = 4; }
message ListKnownPartiesResponse { repeated PartyDetails party_details = 1; string next_page_token = 2; }

service PackageManagementService {
  rpc UploadPackage(UploadPackageRequest) returns (UploadPackageResponse);
  rpc ValidatePackage(UploadPackageRequest) returns (ValidatePackageResponse);
  rpc UpdateVettedPackages(UpdateVettedPackagesRequest) returns (UpdateVettedPackagesResponse);
  rpc ListKnownPackages(ListKnownPackagesRequest) returns (ListKnownPackagesResponse);
}
message UploadPackageRequest { bytes component = 1; reserved 2; VettingChange vetting_change = 3;
                               string domain = 4; bytes source = 16; }
```

**Departures from Canton's messages:** the domain field is `domain`, this repository's word; a
package is a component plus its source id, not a DAR; `AllocatePartyResponse` adds the sequence
the hosting was ordered at, which a test and the demo narration read; users, identity providers
and local metadata are left out (§8). Field numbers follow Canton's where the field exists,
Canton's numbers for the fields left out are reserved, and our own fields start at 16.

## 6. Stages

Each stage is one PR, with its tests, its sabotage rows, a `CHANGELOG.md` entry and its book
chapter (`docs/book/`), which says how an operator onboards a party and a package.

1. **P1, the authority split and the indexes (R1, R7, R16).** The fold, the optional signature
   through the decoder, the store and `SignedTopologyTransaction`, the topology-alone rule on both
   sides, the synchronizer's admin call ordering owner mappings unsigned, the indexes with their
   measurement, and the per-participant pin. No new service.
2. **P2, `PartyManagementService` (R2 to R6, R8, R13).** The outcome map in the apply loop, the
   dispatcher, `--admin-listen`, and `just parties allocate|list <url>`. The demos switch (R15) here.
3. **P3, `PackageManagementService` (R9 to R12).** The `package` table, the shared component list,
   `just packages upload|list <url>`.
4. **P4, external parties (R14)**, if Q2 keeps it in #315.

P2 and P3 both change the participant's `main.rs`, `run.rs` and `submission.rs` (the outcome map,
the shared registry), so they run one after the other, after P1.

## 7. Tests the plan should carry

- **A participant allocates a party and submits as it** on the gRPC and the Solana orderings, with
  no synchronizer admin call, and the other participant sees the party from the next sequence.
- **The fold takes a hosting with no topology signature, refuses one whose present topology
  signature does not verify, and refuses a `Member` without one.** Sabotage rows: skip verifying a
  present signature on an owner mapping (expected to redden the bad-signature test); drop the
  domain-owned requirement (expected to redden the `Member` test).
- **A history ordered before P1 re-folds after it**: a chain mediator restarted over a history
  whose hostings carry the topology signature keeps every party.
- **A topology envelope in a mixed message is refused on both sides**, by the mediator and by a
  participant alike.
- **One member's wrong vetting of a package does not block another's** (R16).
- **A participant with different member keys on two domains refuses to start** (R2).
- **The call does not answer before the fold.** A row that answers on `Orderer::submit`'s return
  instead of the fold must redden a test that submits as the party at the answered sequence.
- **A refused allocation reports the fold's reason**, for a removed member's party and a hint that
  names another participant's fingerprint (it cannot: R2 builds the id, so the test calls the fold
  directly).
- **Two concurrent allocations of one party**: one succeeds, the other answers `ALREADY_EXISTS`.
- **A restart keeps uploaded packages and allocated parties**, with no `--component` for them.
- **A request in flight during an upload finishes on its own list**, and the next one sees the new
  package.
- **`ListKnownParties` reads one snapshot**: a party allocated between page 1 and page 2 does not
  appear on page 2. A row that reads page 2 at the latest state must redden it.
- **P1's measurement**: folding 100,000 single-host hostings, before and after the index, in the
  PR body.

## 8. Accepted gaps

- **Nothing rate-limits a member's topology broadcasts.** Under (A) a participant can order as
  many hostings as its domain's ordering accepts. Canton's answer is sequencer traffic control,
  which charges every submission; alt-canton has none for any message. A follow-up issue,
  "Traffic control for sequencer submissions", records it.
- **Without `--auth`, the admin address is unauthenticated**, as every service is today (§17).
  R13's separate address, bound to loopback in the demos, is the fence until #317 is built.
- **No identity providers or party metadata**, and no `user_id` on `AllocateParty` until #317's
  users exist. Rights are #317's.
- **A package is never removed.** Canton's admin API can remove a DAR under checks; nothing here
  asks for it.
- **Rotating a member key orphans the parties it created.** `owner_latest` finds a local party's
  owner by the fingerprint of a *current* member key, so after a rotation the party has no owner:
  re-creating it after a remove and changing its threshold both fail `NoOwner`. This holds today
  too; runtime allocation makes it common. Canton separates the namespace root key from the
  signing keys, which is the fix, and a follow-up issue, "A participant namespace key apart from
  its signing key", records it.
- **The participant trusts its admin's source id.** R9's client rebuilds the bundle; the
  participant checks the bytes, not that they came from the named source. That is the bypass the
  overflow guarantee design accepts for `vet <hex> <source>` today. Q4 offers the stronger form.

## 9. Open questions for György

- **Q1. Who signs a party allocation?** (§3) **Recommended: (A), Canton's rule.** The owners sign
  their own mappings (`Hosting`, `PartyKey`, `VettedPackage`), the topology key signs only
  `Member` and `DomainParameters`, and a participant orders its own allocations. This reverses
  the "owners alone" rejection in piece 5's K7. Alternatives: (B) keep the topology key on every
  mapping and route allocation through the synchronizer; (C) a per-domain parameter choosing.
- **Q2. Are external parties in #315?** **Recommended: yes, as stage P4.** Canton allocates them
  through the same service, and the wallet already signs. Alternative: a follow-up issue, which
  keeps #315 to the issue's acceptance criteria.
- **Q3. Where are the admin services served?** **Recommended: Canton's place, on `--listen`
  behind #317's `ParticipantAdmin` right when `--auth` is on, and only on a separate
  `--admin-listen` when it is off.** `--listen` already lets any unauthenticated client submit as
  any hosted party, so the fence is thin, but loading code runs it on the node and allocation
  changes the domain's shared state. Alternative: always a separate address, which departs from
  Canton even with authentication on.
- **Q4. Who rebuilds the source bundle on upload?** **Recommended: the client**, as `vet` does
  today, sending the rebuilt bytes and the source id; the participant needs no cargo or toolchain.
  Alternative: the participant takes the bundle (about 55 MB, streamed) and rebuilds it itself,
  which proves the source on the node at the cost of a toolchain and 20 s per upload there.
- **Q5. Does an upload vet by default?** **Recommended: yes**, Canton's default
  (`VETTING_CHANGE_UNSPECIFIED` vets all), with `DONT_VET` to opt out.
- **Q6. Batching (R6): 100 per message and a 5 ms linger?** **Recommended: yes**, Canton's default
  batch size; the linger is ours, and only adds latency when a single allocation is alone.
- **Q7. Must a participant sign with one key on every domain?** (R2) **Recommended: yes**, refused
  at start otherwise, so one hint names one party everywhere, as Canton's one namespace does.
  Alternative: allow different keys and accept that a party's id differs per domain, which the
  router cannot use.
- **Q8. How does the domain evict a member under (A)?** (§3, cost 2) **Recommended: Canton's
  way, as a follow-up issue outside #315.** The topology key may remove a member that still hosts
  parties, and a host that is no longer a member drops out of every hosting at read time, as
  Canton's snapshot drops it. That reopens the dangling-host gap piece 3's T5 closed, which is
  why it is a decision of its own. Alternative: a removal by the topology key cascades, removing
  the member's local parties' hostings in the same fold. Until either lands, the operator evicts a
  member only with its cooperation, which is the price of choosing (A) now.
- **Q9. Rollout over existing history.** (R1) **Recommended: the optional, verified-if-present
  signature**, so every stored and chain history re-folds unchanged. Alternative: an activation
  sequence per domain from which the rule changes, which keeps K8's "exactly the required
  signatures" but adds a parameter for a project with no deployed ledgers.

## 10. Out of scope

- Multi-host local parties through the participant API, and party replication (adding a host to
  an existing party): Canton does both through its admin API and party replication, and H6 keeps a
  party's hosts fixed. `just topology` keeps driving multi-host creation.
- Member admission through the participant (Canton's `SynchronizerTrustCertificate`, signed by
  the participant alone on an open synchronizer): the topology key keeps admitting members.
- Topology updates in `UpdateService.GetUpdates` (#260 left them out).
