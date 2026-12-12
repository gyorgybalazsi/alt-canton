# Upgrading contract code

A contract records the package (the exact build of its module's code) it was created under. Without
upgrading, two builds of one module have no relation: a fix never reaches existing contracts, and a
"version 2" could drop a template or change who signs, and nothing would refuse it. Smart contract
upgrading, as in Canton, relates the builds of a module: each declares a version, each must be a
compatible upgrade of the ones before it, and an existing contract can run under a later build.

**Status: partly built.** Versions, schemas, the compatibility check, the metadata check and the
translation of a contract's own arguments are built (stages U1 to U5 of the
[design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/design/270-smart-contract-upgrading.md),
except U4's translation of payloads that cross between packages, issue
[#366](https://github.com/gyorgybalazsi/alt-canton/issues/366)). Not built yet: a request that
names which build each module runs (U6), vetting checked over the builds that ran (U7), and the
consent rules described below, all under issue
[#332](https://github.com/gyorgybalazsi/alt-canton/issues/332). Until then every node runs an
existing contract under the build that created it, and a new contract under the newest build its
submitting participant vetted.

## A version per build

A contract crate declares its module's name and version in `module!`:

```rust
altcanton_contract::module!("token", "1.0.0");
```

A version is Daml's: dot-separated non-negative integers, compared numerically. The component
exports it through `version()`, and its types through `schema()`: every template's argument type,
every choice's argument type, return type and consuming flag, and every record, variant and enum
they reach, including the types it uses from other modules, with the versions it was compiled
against. The macros generate both exports, so an author writes nothing but the version.

A [vetting](topology.md) names the version as well as the package, signed with the rest of the
mapping, so every participant can order a module's builds, its *lineage*, from the topology alone.
The topology refuses a second active vetting of one module at the same version by the same participant.

## The compatibility check

A later build must be an upgrade of the build before it. alt-canton applies Canton's rules, and
names each failure after Canton's `UpgradeError` case where Canton has one:

| Rule | Failure |
|---|---|
| No template or choice is removed | `MissingTemplate`, `MissingChoice` |
| A choice keeps a compatible return type, and stays consuming or nonconsuming | `ChoiceChangedReturnType`, `ChoiceChangedConsuming` |
| A record keeps every field, in order, with a compatible type; a new field is optional and comes last | `RecordFieldsMissing`, `RecordFieldsExistingChanged`, `RecordFieldsOrderChanged`, `RecordFieldsNewNonOptional` |
| A variant or enum only appends constructors | `VariantRemovedVariant`, `VariantChangedVariantType`, `VariantVariantsOrderChanged`, `EnumRemovedVariant`, `EnumVariantsOrderChanged` |
| A record stays a record, a variant a variant | `MismatchDataConsVariety` |
| An interface instance is never removed | `MissingImplementation` |
| The version goes up | `UpgradeVersion` |
| A template's or choice's argument keeps its type name (ours: a Rust struct can be renamed, a Daml template argument cannot) | `TemplateChangedArgType`, `ChoiceChangedArgType` |
| A type used from another module is not at a lower version than before (ours: Canton's `checkIdentifiers` covers it) | `DependencyDowngraded` |

Controllers, choice observers, choice bodies and the precondition may change freely.

The check runs where Canton's participant runs it, over the whole lineage. (Canton's compiler also
checks a package against the one its `upgrades` field names; alt-canton has no such step.)

- **When a vetting is ordered.** `just topology <url> add vet` with a source bundle rebuilds the
  package, reads which builds of the module the participant already vets, loads them from the
  directory `--lineage <dir>` names, and orders nothing unless the new build upgrades them. The
  bypass form, which names a package and a source id directly, checks nothing.
- **When a participant loads its packages**, at start and on [upload](package-upload.md). A
  participant refuses to run builds of one module that do not form a lineage, so it has the final
  say even over a vetting another tool ordered.

The synchronizer's topology does not run the check: it holds package ids, not code, as Canton's
does.

## Running a contract under another build

The interpreter can run an existing contract under a build other than the one that created it.
Before the build sees the contract, the host translates its stored arguments to the target build's
schema:

- **Upgrading** adds `None` for every optional field the earlier type lacks.
- **Downgrading** drops a trailing field only when it is `None`. A `Some`, or a constructor the
  target lacks, rejects the transaction.

It then reruns the target build's precondition, signatories and observers, and rejects the
transaction as `upgrade_validation` unless the signatories and observers are the ones recorded and
the precondition holds. This is Canton's metadata check (`checkContractUpgradable`), without keys.
The contract id is checked against the creation build and the stored arguments before the
translation, so upgrading changes nothing about how ids are authenticated.

`example-contracts/token-1-1` is a test build of `token` at 1.1.0: `Token` gains an optional
`memo` at its end, a new choice `Annotate` sets it, and its precondition is stricter, so a 1.0.0
token above the new limit fails the metadata check under it.
`crates/altcanton-execution/tests/upgrade.rs` runs those cases.

## Who consents to new code

Upgrading lets new choice bodies run on contracts their signatories signed under older code. In
Canton the only gate is vetting: a party's hosts consent for it by vetting the new build. We
decided (section 5 of the design, 2026-12-07) to keep that rule for local parties, and to add two things that
Canton does not have: a template may declare in its first build that its contracts never leave it,
and an external party's contracts run under another build only with that party's own signed
consent. Neither is built yet.

## Compared with Canton

**Adopted:** a version per package and lineages by name; Canton's compatibility rules and error
names; the check at vetting and at the participant, not in the topology; the translation rules
for upgrade and downgrade; the run-time metadata check.

**Departs:**

- An interface module may not change its interfaces at all (`TriedToUpgradeIface`). Canton's
  documentation forbids upgrading interfaces, but its code does not enforce it.
- A participant may load two builds at one version if their schemas are equal (as `counter` and
  `counter_unchecked` are), where Canton refuses any second package at a version. The topology
  still refuses two active vettings at one version.
- `ChoiceChangedConsuming` follows Canton's documentation; we did not find the rule in Canton's
  code.
- A contract id is authenticated against its creation build before translation; Canton hashes the
  translated argument under the package name.
- Compatibility is structural, because schemas inline the named types; Canton compares types by
  name.

## Limits

- No request names the build each module runs yet (U6), so the translation runs only in tests.
- No contract keys, so none of Canton's key rules apply.
- Payloads that cross between packages, such as a choice argument passed from a `market` 1.0.0
  body to a `token` 1.1.0 choice, are not translated yet (issue
  [#366](https://github.com/gyorgybalazsi/alt-canton/issues/366)).
- A dependency a build calls only from a choice body, with no type of it in any payload, is not
  recorded in the schema (issue [#350](https://github.com/gyorgybalazsi/alt-canton/issues/350)).

## Further reading

- [Design #270](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/design/270-smart-contract-upgrading.md):
  the stages, Canton's rules with their sources, and the consent decision
- [The topology ledger](topology.md): vetting and versions
- Canton's [smart contract upgrades overview](https://docs.canton.network/appdev/modules/m6-overview)
  and [upgrade compatibility](https://docs.canton.network/appdev/modules/m6-upgrade-compatibility)
