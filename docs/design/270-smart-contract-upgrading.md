# #270 — Smart contract upgrading, as in Canton

**Issue:** [#270](https://github.com/gyorgybalazsi/alt-canton/issues/270), smart contract upgrading,
as Canton does it.

**Status:** design, for György's review. Nothing is built until he merges it. He decided Q1 (§5)
on 2026-12-07: Canton's rule, a template policy, and the external party's own consent. He
accepted Q2 to Q6 as recommended the same day.

**Sources.** The repository was read at `f82628e` (main). Canton is read from
`digital-asset/canton` at `3694e3f` (2026-11-23), on 2026-12-07:

- `community/daml-lf/validation/src/main/scala/com/digitalasset/daml/lf/validation/Upgrading.scala`,
  `TypecheckUpgrades` (`checkTemplate`, `checkChoice`, `checkKey`, `checkFields`) and the
  `UpgradeError` cases: the static compatibility rules.
- `community/ledger/ledger-api-core/src/main/scala/com/digitalasset/canton/platform/apiserver/services/admin/PackageUpgradeValidator.scala`,
  `validateUpgrade` and `validatePackageLineage`: where and over what the static check runs.
- `community/daml-lf/interpreter/src/main/scala/com/digitalasset/daml/lf/speedy/SBuiltinFun.scala`,
  `unpackValidateDstContract`, `checkContractUpgradable` and `importCreateArg`: the run-time
  upgrade and the metadata check.
- `community/ledger/ledger-api-core/src/main/scala/com/digitalasset/canton/platform/PackagePreferenceBackend.scala`,
  the doc comment of the preference computation: which version runs.
- `community/participant/src/main/scala/com/digitalasset/canton/participant/protocol/validation/ModelConformanceChecker.scala`,
  `buildPackageNameMap` and `checkTxPackageVetting`: how a confirmer re-runs with the submitter's
  choice and which packages must be vetted.

The Canton documentation at docs.canton.network, read 2026-12-07: "Smart Contract Upgrade (SCU)"
(`appdev/deep-dives/smart-contract-upgrade`) and "Upgrade Compatibility"
(`appdev/modules/m6-upgrade-compatibility`). Where the documentation and the source differ, §2
says so.

---

## 1. The problem, in one paragraph

**Two builds of one module have no relation.** A package is the SHA-256 of a component's bytes, a
contract records the package it was created under and runs only that package (`run_exercise`,
`altcanton-execution/src/interp.rs`: "An existing contract runs the build it was created under"),
and a module name resolves to a build only for a new create, through the submitter's newest
vetting (`Topology::vetted_modules`, `altcanton-model/src/topology.rs`). So any bytes can be
vetted as `token`: a "v2" may drop a template, rename a field or change who signs, and nothing
refuses it. Nothing corrupts the ledger, because each contract keeps its build and the strict
decoder refuses a payload of the wrong shape. But a contract can never move to new code, a fix
never reaches existing contracts, and an incompatible v2 breaks its callers at run time.

## 2. What Canton does

**A package carries a name and a version.** `daml.yaml`'s `name` and `version`; packages with one
name are a *lineage*, and two packages of one name may not share a version
(`PackageUpgradeValidator.validateVersion`, error `UpgradeVersion`).

**The static check runs at vetting, on the participant, over the whole lineage.**
`validateUpgrade` takes the participant's next vetting state, groups the vetted packages by name,
sorts each lineage by version, and type-checks every adjacent pair (`validatePackageLineage`,
`sliding(2)`). A failure is a `TopologyManagerError`: the participant refuses to vet. The compiler
runs the same check against the package named in `upgrades:`, but the documentation says it
"cannot be complete, as upgrade validity depends on a participant's package store", so the
participant "has the final say". The synchronizer's topology does not check compatibility; it
carries package ids only.

**The rules** (`TypecheckUpgrades`), comparing the earlier version with the later:

| Rule | `UpgradeError` |
|---|---|
| No module, template or choice is removed | `MissingModule`, `MissingTemplate`, `MissingChoice` |
| A choice's return type stays upgrade-compatible | `ChoiceChangedReturnType` |
| A record keeps every field, with a compatible type, in the same order; a new field is `Optional`, at the end | `RecordFieldsMissing`, `RecordFieldsExistingChanged`, `RecordFieldsNewNonOptional`, `RecordFieldsOrderChanged` |
| A variant or enum only appends constructors; an existing constructor's payload stays compatible | `VariantRemovedVariant`, `VariantChangedVariantType`, `VariantVariantsOrderChanged`, `EnumRemovedVariant`, `EnumVariantsOrderChanged` |
| A record stays a record, a variant a variant | `MismatchDataConsVariety` |
| A key is neither added nor removed, and its type stays compatible | `TemplateAddedKey`, `TemplateRemovedKey`, `TemplateChangedKeyType` |
| A data constructor is not removed; a serializable type stays serializable; a type keeps its parameter count and kinds | `MissingDataCon`, `DatatypeBecameUnserializable`, `DifferentParamsCount`, `DifferentParamsKinds` |
| An interface instance is never removed | `MissingImplementation` |

**Interfaces and exceptions.** The documentation says neither can be upgraded, and `UpgradeError`
has `TriedToUpgradeIface` and `TriedToUpgradeException`, but at `3694e3f` the `fail` calls in
`checkContinuedIfaces` and `checkContinuedExceptions` are commented out behind a compiler warning
flag, so the participant does not refuse them.

**"Compatible" is nominal in Canton.** `checkIdentifiers` accepts a named type when its qualified
name is unchanged and it comes from a package of the same name at an equal or higher version;
structure is checked once per type definition, not at each use. Our schemas inline named types
(U2), so U3 defines compatibility structurally, by name and then by the record, variant and enum
rules above.

A template argument and a choice argument are records, so the record rules cover them
(`TemplateBody`, `TemplateChoiceInput` origins). **The documentation adds that a choice may not
switch between consuming and nonconsuming**; `checkChoice` at `3694e3f` compares only the return
type, so we did not find where that rule is enforced. Controllers, choice observers, bodies and
`ensure` may change freely.

**What the static check cannot see is checked at run time.** Whenever a contract runs under a
package other than its creation package, `unpackValidateDstContract` re-computes the contract's
metadata under the target template, `ensure` included, and `checkContractUpgradable` fails the
transaction (`IE.Upgrade.ValidationFailed`) unless the signatories, the non-signatory stakeholders,
the key and its maintainers, and the package name are all equal to the recorded ones. The payload
itself is translated to the target type by `importCreateArg`, which fails with
`IE.Upgrade.TranslationFailed`. The documentation gives the translation's behaviour: an optional
field the older type lacks reads as `None`; a downgrade drops a trailing field only when it is
`None` ("An optional contract field with a value of Some may not be dropped during downgrading"),
and an enum or variant constructor the target lacks fails.

**Which version runs is the submitter's choice, recorded in the request.** By default, for each
package name, the submitting participant picks the highest version vetted by every party the
command needs ("a party vetting a package" meaning all its hosts vetted it), discarding a candidate
whose dependencies others have not vetted (`PackagePreferenceBackend`). A client may override it
(`package_id_selection_preference`). The choice travels in the view as the root action's
`packageIdPreference`, and every confirmer re-interprets with that same map
(`ModelConformanceChecker.buildPackageNameMap`), so all of them run the same code. Confirmers then
check vetting over the packages the transaction's nodes name (`checkTxPackageVetting`, via
`Blinding.partyPackages`). We read that call site and not `Blinding` itself; we believe a node names
the package that interpreted it, so a contract's creation package need not stay vetted once a
later version runs it.

**On consent, Canton says nothing explicit.** The documentation describes new choices on existing
contracts as a feature, and the only gate is vetting: every participant hosting an informee of an
action must have vetted the package that runs it. §5 works out what that means.

## 3. What alt-canton has today

- `module!("token")` and the `module()` export name the module; the registry refuses a component
  configured under another module's name.
- `Mapping::VettedPackage { participant, module, package, source }` (code identity part 3, O2):
  keyed by participant and package, so a participant can vet several builds of one module.
- A create runs the submitter's newest vetted build of its module; a recipient resolves the same
  way through the *sender's* vettings at the request's sequence (`Interpreter::with_packages`).
- An exercise or fetch runs the target's recorded package. `Exercise` and `Fetch`
  (`altcanton-model/src/transaction.rs`) name no package; only `Create` does.
- `check_view_vetting` (`altcanton-validation/src/checks.rs`) requires every host of every informee
  to vet every created package and every input's creation package (`unvetted_package`).
- A contract id commits to its creation package and arguments, and every recipient recomputes it
  (the ledger time design, T3).
- **No type information crosses the boundary.** Unlike a Daml-LF archive, a component exports
  functions over untyped payloads. The `Payload` derive knows each field's Rust type, but nothing
  exports it. **This is the one ingredient Canton has and we lack**, and U2 adds it.
- alt-canton has no contract keys and no interfaces (#264), so Canton's key and interface rules
  have nothing to apply to yet.

## 4. The design

### U1. A version per build

`module!("token", "1.2.0")` declares a version, and a new export `version: func() -> string`
returns it. A version is Daml's: dot-separated non-negative integers, compared numerically.

`VettedPackage` gains `version`, signed with the rest of the mapping, so every participant orders a
lineage from the topology alone, without loading the components. At load, the registry calls
`version()` and refuses a component whose version differs from its vetting, as it refuses a wrong
`module()` today. **The fold refuses a vetting that repeats the version of another active vetting
of the same participant and module** (Canton's `UpgradeVersion`); that check needs no bytes.

### U2. A schema export

A new export, `schema: func() -> list<u8>`, returns the package's type description in the
canonical byte convention (`altcanton-model::canon`): each template's argument type, each choice's
argument type, return type and consuming flag, and every named record, variant and enum they
reach. The type language is the payload value's kinds (unit, bool, int64, numeric with its scale,
text, timestamp, date, party, contract id, list, optional, text map, gen map, record, variant,
enum).

`#[derive(Payload)]` gains a `PayloadType` trait that describes the type, and `guest!` assembles
the schema from its `templates:` and `choices:` lists, so an author writes nothing. **The schema also covers the types a build uses from other modules.** A
component that calls `token` compiles some version of `token-lib`'s types; the schema records
them under `token`'s module name together with the version that `token-lib`'s `module!`
declares. That is this build's declared dependency, which Canton gets from the archive's static
links and which U4 and U6 need.

**A schema
cannot lie to anyone but its own package.** A wrong schema lets an incompatible build pass the
check, but the host still translates payloads by the target's schema and the guest still decodes
strictly, so the failure is a rejected transaction, never a corrupted contract. And O2's source
bundle lets anyone rebuild the component and see the schema the source generates.

### U3. The compatibility check, at vetting, on the participant

`altcanton-model::schema` holds a pure `check_upgrade(earlier, later)` with Canton's rules (§2's
table), minus keys and interfaces, plus **the consuming flag stays the same** (the documentation's
rule; our `consuming` export makes it cheap). Each error names the rule as Canton's `UpgradeError`
case does.

It runs where Canton's does, over the lineage, in two places:

- **The `vet` tool** (`altcanton-topology ... add vet`). Its bundle form already rebuilds the bundle
  and loads the result. It then reads the participant's active vettings of the module from the
  synchronizer, loads their components from a directory the operator names (`--lineage <dir>`:
  the tool talks to the synchronizer, not to the participant), sorts the lineage with the new build
  by version and checks every adjacent pair. It orders nothing on a failure. The bypass form
  (`vet ... <package> <source-hex>`) loads nothing, so it must name the version itself and skips
  the check; the participant's own check below still applies.
- **The participant's `ComponentRegistry`**, over the builds it loads per module, so a participant
  has the final say even when a vetting was ordered by another tool. At start, an incompatible
  lineage among its configured components stops it, as a component with the wrong `module()` does
  today. A vetting that arrives later for a build that fails the check is logged as an error and
  the build is not run: views that need it are rejected as for a missing module.

**The synchronizer's fold does not run it**, deliberately: the fold has no component bytes, and in
Canton the topology carries ids while the participant checks compatibility. The issue suggested
the fold; we follow Canton instead (§8, Q4).

### U4. Run-time upgrade and downgrade

When an action runs a contract under a build other than its creation build, the host translates
the contract argument from the creation build's schema to the target's, in
`altcanton-execution`, before the guest sees it. Upgrading appends `None` for each optional field
the earlier type lacks, recursively. Downgrading drops a trailing field only when it is `None`; a
`Some`, or a variant or enum constructor the target lacks, rejects the transaction. Choice arguments, results and fetched payloads that cross between packages (a `market` 1.0.0 body
exercising a `token` 1.1.0 choice) are translated the same way: from the caller's view of
`token`'s types, which U2's schema records, to the running build's, and back for the result.

**Creation builds stay loaded.** U4 reads the creation build's schema and §5's option D reads its
policy, even when that build is no longer vetted (U7). So a participant keeps every build it has
vetted loaded, as Canton keeps every uploaded package in its store ("Uploaded packages cannot be
removed"). A confirmer that lacks a creation build rejects as `MissingModule` does today.

**A contract id is authenticated before the translation**, against its creation package and stored
arguments, exactly as today, so T3 does not change. The stored payload and its projection stay in
the creation build's shape, as Canton's Ledger API returns a contract in its creation version.

**This departs from Canton on purpose.** Canton's typed-normal-form hashing authenticates after
the translation: `unpackValidateDstContract` hashes the translated argument under the package
*name*. Our id commits to the creation package id (T3), which every recipient can recompute from
the view's input contract without a translation, so we keep it.

### U5. The metadata check

Before a choice body, a fetch or a nested exercise runs a contract under another build, the host
recomputes `signatories`, `observers` and `precond` under the target build and rejects unless the
signatories are equal, the observers that are not signatories are equal, and the precondition
holds: `checkContractUpgradable`'s comparison, without keys. A new reason code,
`upgrade_validation`, joins `ReasonCode::ALL` (26 to 27); the translation failures of U4 report it
too. The result is cached per contract and target package within a transaction.

### U6. Which build runs

We replace "the submitter's newest vetted build" with Canton's preference, for creates and
exercises alike:

- For each module the command reaches, the submitting participant picks **the highest version
  vetted by every host of the submitters and of the stakeholders of the command's input
  contracts**, as of the topology it submits against. A client may name a build instead
  (Canton's `package_id_selection_preference`).
- **The request carries the preference**, a map from module to package, under the root hash, as
  Canton's `packageIdPreference` rides in the view. Every confirmer re-interprets with that map,
  so all run the same code, and the vetting check rejects a choice an informee's host has not
  vetted. A client that is refused may retry with a lower build.
- One build per module per transaction. **This is stricter than Canton**: Daml code is statically
  linked, so `fetchTemplate` runs the package its `templateId` names and one transaction can run
  several versions of one name; only the preference set is one per name
  (`buildPackageNameMap`'s `toNonConflictingMap`). A guest has no static links, so the map is the
  only thing naming a build, and one entry per module keeps it unambiguous.
- **Declared dependencies filter the choice**, as Canton's preference drops a candidate whose
  dependencies are not vetted: a build is eligible only if its version is at least every version
  that the other chosen builds declare for its module (U2). Without that, a `market` 2.0.0 that
  calls a choice new in `token` 1.1.0 could be paired with `token` 1.0.0 and fail at run time.
- **The parties known before the run are a lower bound.** Informees of new creates and choice
  observers appear only after interpretation, so a choice that one of their hosts has not vetted
  is refused by the vetting check. The submitter re-runs the preference with those parties added
  and submits again, once; a second refusal reaches the client.
- **The map is in every view, under its view hash**, as Canton's `packageIdPreference` is in each
  view's `RootAction`, so a confirmer that sees only a subview re-runs with the same map. A
  confirmer rejects a map with two entries for one module, an entry whose package is not a build
  of that module, and a run that reaches a module the map lacks.
- **The recipient rule goes.** Today a recipient resolves builds through the sender's vettings
  (`with_packages(topology.vetted_modules(&msg.sender, ...))` in the participant's apply loop).
  The map replaces it, and so does it replace `vetted_modules` for the submitter.
- **`Exercise` and `Fetch` gain `package`**, the build that ran, covered by the view hash, so
  conformance compares it and the explorer can show "created under 1.0.0, exercised under 1.1.0".

### U7. Which builds must be vetted

`check_view_vetting` changes from "every created package and every input's creation package" to
**every package that ran**: creates', exercises' and fetches' packages, as
`checkTxPackageVetting` checks the nodes' packages. That is what lets an operator unvet 1.0.0 once
1.1.0 is out, without stranding 1.0.0's contracts.

### U8. Reassignment

#256 made a reassignment check that the target domain's hosts vet the contract's package. Under
SCU the question becomes whether they must vet the creation build or only some compatible build.
**#256's rule conflicts with U7**: once 1.0.0 is unvetted everywhere, its contracts can run under
1.1.0 but never be reassigned. So we propose relaxing it to "the target's hosts vet a build of the
contract's module at a version no lower than its creation build". We have not read Canton's
reassignment vetting, so the build reads it first (§8 Q5).

### U9. Interfaces are not a prerequisite

Daml recommends interfaces for stable cross-package APIs, but Canton's upgrade machinery works by
package name without them, and U4 translates cross-package arguments by schema. #264 can follow.

## 5. Consent: who agrees to new code on a signed contract

**The concern.** A signatory authorized a contract under build 1.0.0. Under SCU, 1.1.0 can add a
choice that the signatory never saw, and the contract can then be exercised through it. The
concern is wider than new choices: **1.1.0 may also change the body, controllers or choice
observers of an existing choice**, which Canton allows. So the act that needs consent is "this
contract runs code other than its creation build", whatever that code adds.

**What Canton already guarantees.** A signatory is an informee of every action on its contract,
and every host of every informee must have vetted the package that runs (§2). So no contract runs
1.1.0 until every host of every signatory has vetted 1.1.0, and those hosts confirm the
transaction. **In Canton, consent to an upgrade is the vetting by each signatory's hosting
participants.** The same holds here: `projection.rs` makes a target's signatories informees and
confirmers of every exercise and fetch, and `check_view_vetting` requires every host of every
informee to vet, so under piece 6's threshold hosting one host that has not vetted blocks the
upgrade rather than being outvoted. The operator answers for what it vets, as it answers for every confirmation it
gives on a party's behalf.

**Where that leaves a gap.** For a party hosted on its own participant, the party and the operator
are the same organization, and vetting is a reasonable consent. For an **external party** (piece 5,
own key, possibly on several hosts, piece 6), the party keeps its key precisely so that its hosts
do not act for it; yet under Canton's rule its hosts decide which code its contracts run. And in no
case does the person who signed see, at signing, that the contract can change under them.

### Options

- **A. Canton exactly.** Vetting by every signatory's hosts is the consent. No new mechanism.
  *For:* parity, no cost at scale. *Against:* the gap above, unaddressed.
- **B. No new choices on old contracts.** A contract runs a later build's code only for choices its
  creation build has. *Against:* it does not answer the concern, because changed bodies still run;
  it removes most of what SCU is for; Canton has no such rule. Not recommended.
- **C. Explicit party consent in the topology.** A new mapping
  `UpgradeConsent { party, module, package }`, signed by the party's own key for an external party
  and by its hosts for a local one. A contract runs a build other than its creation build only if
  every signatory has an active consent to that build at the request's sequence; every confirmer
  checks it from the topology, so the check is deterministic. *For:* explicit, per party, on the
  ledger as evidence. *Against:* one topology transaction per party per version, which at Canton
  scale (millions of parties) is heavy; a departure from Canton.
- **D. The policy is part of what the signatory signs.** A template declares its upgrade policy in
  its first build: `#[template(upgrades = "vetted")]` (the contract follows builds its signatories'
  hosts vet, Canton's rule) or `upgrades = "none"` (the contract runs only its creation build, as
  every contract does today; a migration goes through an explicit consuming choice its signatories
  authorize). The policy is in the schema, the compatibility check refuses changing it, and the
  `agreement` text can state it. A signatory who authorizes a create agrees to the amendment
  procedure the contract names, as a standard-form contract names its own. *For:* consent is given
  at signing, per contract, at no run-time cost; a contract that must never change can say so.
  *Against:* a template-level flag Canton lacks (a strict extension: `"vetted"` is Canton's
  behaviour).

### Decision: A + D, and C for external signatories

**György decided on 2026-12-07 (Q1): the strong option for external parties.** So:

- **A** stays the rule for local parties: their hosts' vetting is their consent, as in Canton.
- **D**: a template declares `upgrades = "vetted"` (the default) or `"none"` in its first build.
  A `"none"` contract never leaves its creation build, whatever anyone vets or consents to.
- **C, for external signatories only.** An external party's contracts run a build other than their
  creation build only with that party's own signed consent. This is a departure from Canton, which
  has no such rule, and we mark it as one.

**Canton knows of this gap and keeps it.** We checked the Canton Network forum on 2026-12-07:

- "SCU - consent to Choice implementation changes"
  (https://forum.canton.network/t/scu-consent-to-choice-implementation-changes/8284, 2025-11-18). A
  user asked whether parties learn of a changed choice body and can block it pending consent.
  Digital Asset's answer: a party can block only through its node not vetting; "There is no way to
  limit the DAR vetting to specific parties"; "There is no builtin way to provide an 'indication'
  to the parties"; and "In short, the entities represented by the parties trust the node
  operators."
- The hardware-wallet thread
  (https://forum.canton.network/t/architecting-an-interoperable-hardware-wallet-trezor-via-cip-103-topology-validator-multi-tenancy-and-custom-dapp-dar-handling/9123,
  2026-09-24), on external parties, from the Canton Foundation: "A validator operator choosing
  which code to vet is a trust decision, not a missing feature."

So both answers acknowledge the gap and state no plan to close it. **György decided on
2026-12-07 to close it here, as a documented difference from Canton.** The book's upgrading
chapter (§7, part 6) lists it among the places where alt-canton departs from Canton, with these
two threads as the reason.

**C in detail.**

- **The mapping.** `UpgradeConsent { party, module, package }`, keyed by party and package, added
  and removed like other topology transactions. Only the party's active `PartyKey` can sign it
  (`consent` in `altcanton-model::topology`): no host, and not the topology key, can sign it for
  the party. The fold refuses it for a party that has no `PartyKey`, and refuses a package that is
  not vetted as that module by at least one of the party's hosts at the sequence it takes effect.
- **The rule.** When an action runs a contract under a build other than its creation build, every
  signatory that has a `PartyKey` must have an active `UpgradeConsent` for that module and build at
  the request's sequence. This applies at every depth: root exercises, nested exercises and
  fetches inside a body. A consent names one build, so 1.2.0 needs a consent of its own even when
  the party consented to 1.1.0.
- **Who checks.** Every confirmer checks the views it receives, from the topology alone, so all of
  them reach the same answer. The submitter checks before ordering. A missing consent rejects the
  view with a new reason code, `upgrade_consent` (27 to 28 with U5's `upgrade_validation`).
- **The preference avoids it.** U6's choice skips, for each module, a build that an external
  signatory of the command's input contracts has not consented to. So a submitter falls back to the
  newest build that every party involved has accepted, and a rejection happens only for contracts
  reached during the run that the preference could not see.
- **Withdrawal.** Removing the mapping takes effect at its sequence. Contracts that already ran
  under 1.1.0 keep their history. Their later actions need either a consent again or a build the
  party still accepts, and the creation build always qualifies.
- **What the party's signature already covers.** When the external party submits, its wallet signs
  the root hash, which covers U6's preference map. So its own submissions are consented to
  directly, and C covers the remaining case: someone else acts on a contract it signed.
- **Cost.** One topology transaction per external party per build it accepts, not one per contract.
  Local parties add nothing.

## 6. Scale

- The static check runs once per vetting, over one lineage, and is linear in the schemas' size.
- The run-time translation and the metadata check run only when a contract runs under a build
  other than its creation build, once per contract and target build per transaction, as Canton's
  cache does. A contract that runs its own build pays nothing new.
- U6's preference is computed once per submission from the topology; recipients read it from the
  request.
- C (if chosen) adds one topology lookup per signatory per upgraded input contract.

## 7. Build plan

Each part is its own PR, in order.

1. **U1 + U2.** `module!` version, `version()` and `schema()` exports, `PayloadType`, the
   schema's canonical encoding, `VettedPackage.version` on the wire and in the store, the fold's
   duplicate-version check, the registry's `version()` check. Fixtures rebuild.
2. **U3.** `check_upgrade` with one test per rule, each test failing under the sabotaged rule;
   `vet --lineage`; the registry's lineage check.
3. **U4 + U5.** Translation and metadata check in the interpreter, `upgrade_validation`, and a
   `token` 1.1.0 test guest (an appended optional field and a new choice) exercising 1.0.0
   contracts, plus a downgrade with `None` and one with `Some`.
4. **U6 + U7.** The preference map in the request and its root hash, `package` on `Exercise` and
   `Fetch` in the view hash, the vetting check over packages that ran, the explorer's projection.
5. **§5's consent**: D's template policy, then C's `UpgradeConsent` mapping, its fold checks, the
   confirmer and submitter checks, `upgrade_consent`, and the preference's skip.
6. **Docs.** A book chapter on upgrading (#261 holds the Daml comparison page), and a demo step:
   vet 1.1.0 and exercise its new choice on a 1.0.0 contract.

## 8. Questions for György, all decided 2026-12-07

Q1 is decided as §5 says. Q2 to Q6 are decided as recommended.

- **Q1. Consent. Decided 2026-12-07: A + D + C for external signatories.** The other choices were A + D, A alone, or C for all
  parties.
- **Q2. D's default policy.** `"vetted"`, Canton's behaviour (recommended), or `"none"`, which
  makes every upgrade opt-in by the template author.
- **Q3. Which build runs (U6).** Replace "the submitter's newest vetted build" with Canton's
  highest version vetted by every host involved, carried in the request (recommended).
- **Q4. Where the compatibility check runs (U3).** On the participant, at `vet` and at load, as
  Canton (recommended), rather than in the synchronizer's fold as the issue suggested.
- **Q5. Reassignment (U8).** Relax #256's rule to "a build at a version no lower than the creation
  build's" (recommended, so unvetting an old build does not strand its contracts), after the build
  reads Canton's reassignment vetting; or keep #256's rule and accept that.
- **Q6. Interfaces (U9).** Build SCU without waiting for #264 (recommended).

## 9. Acceptance criteria

- A build declares its module and version; the topology orders a module's vetted builds by
  version, and two active vettings of one participant and module never share a version.
- `vet` refuses a build that breaks any rule of §2's table (minus keys and interfaces) or changes a
  choice's consuming flag, against its neighbours in the participant's lineage; the participant
  refuses the same at load. One test per rule, each shown to fail when its rule is removed.
- A 1.0.0 contract is exercised and fetched under 1.1.0, an optional field 1.0.0 lacked reads as
  `None`, and a new 1.1.0 choice runs on it.
- A downgrade succeeds when every dropped field is `None` and is rejected with
  `upgrade_validation` otherwise.
- An exercise under a build whose signatories or non-signatory observers differ for the contract,
  or whose precondition fails for it, is rejected with `upgrade_validation`.
- The preference picks the highest version every involved host vets, respects declared
  dependencies and a client's override, and a confirmer rejects a map with two entries for a
  module, a package that is not a build of its module, or a missing module.
- A 1.0.0 contract is exercised after every host has unvetted 1.0.0 and vetted 1.1.0.
- A vetting that repeats an active version is refused by the fold; the bypass `vet` form names
  the version and the participant still checks the lineage.
- The request names the build each module runs, every confirmer re-runs with it, the view names
  the build of every exercise and fetch, and the vetting check covers exactly the builds that ran.
- A `"none"` template's contract never runs a build other than its creation build.
- A contract with an external signatory runs under 1.1.0 only while that party's `UpgradeConsent`
  for 1.1.0 is active. Without it, every confirmer rejects with `upgrade_consent`, the preference
  falls back to a build the party accepts, and the same contract with only local signatories
  upgrades on its hosts' vetting alone.
- Only the party's own key can sign an `UpgradeConsent`. A host-signed one is refused by the fold.
