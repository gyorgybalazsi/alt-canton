# Uploading packages at runtime

A participant takes new packages while it runs, through an admin service of its own, as a Canton
participant takes DARs through its Ledger API's `PackageManagementService`. No restart and no
synchronizer admin call is on the path. This is stage P3 of the
[runtime party allocation design](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/design/315-runtime-party-allocation.md)
(issue #315), after [allocating parties](party-allocation.md).

## The problem

Until P3 a participant loaded its packages from `--component module=path` flags at start, and the
apply loop and the submission service each read and compiled those files again for every request.
A new package meant a restart with one more flag, and a vetting meant `just topology ... add vet`
from the operator's machine.

## How it works

**A package is a component and its source.** An upload carries the component's bytes and the id
of the source bundle it was rebuilt from (see [Smart contracts in WASM](../concepts/contracts.md)).
The participant does not rebuild the bundle: `just packages upload` rebuilds it on the operator's
machine under the pinned recipe, as `just topology vet` does, and sends what it rebuilt.

**Checked, stored, loaded, then vetted.** The participant runs every check it can run on the
bytes, the ones a start runs: admission, the `module()`, `version()` and `schema()` exports, the
module's lineage of upgrades, and each interface instance against its interface. The component
names its own module. The participant then writes the bytes to its database's `package` table,
loads the component, and only then vets it, so it never vets what it cannot run. A refused
component leaves nothing behind.

| Case | Answer |
|---|---|
| a new package, vetted | the package's details, `stored`, and the sequence the vetting was ordered at |
| a known package | not stored again; vetted when asked and not vetted yet |
| a component the checks refuse | `INVALID_ARGUMENT`, with the reason |
| a source that is not 32 bytes, or all zeros | `INVALID_ARGUMENT` |
| a known package under another source | `INVALID_ARGUMENT` |
| the vetting refused by the fold | `FAILED_PRECONDITION`, with the fold's reason; the package stays stored and loaded, and a retry vets it |
| the vetting not folded within 60 s | `DEADLINE_EXCEEDED`; the package stays stored and loaded |
| a vetting of a package imported from a file, with no source | `FAILED_PRECONDITION` |

"Leaves nothing behind" holds for a refused component and for a store that fails: the registry is
swapped only after the bytes are stored. Once stored, a package stays, whatever its vetting does.

**One registry, shared.** The participant keeps one set of loaded components for its whole life,
shared by its apply loop, its submission service and this service. An upload builds the next set
from the current one plus the new component, compiling only the new one, and swaps it in. A
request takes the set in place when it starts, so a request in flight during an upload finishes
on its own set, and the next request sees the new package. Uploads run one at a time.

**The database is the one source.** At start the participant loads every package its `package`
table holds, then imports each `--component` file the table lacks, with the same checks. A file
already stored is skipped, and one stored under another module name stops the node. So a restart
keeps every uploaded package with no flag for it, and a store-backed participant may start with
no `--component` at all. A package leaves only through `RemovePackage` (below).

**What a kept build means.** A module that gains a second build, by an upload or by a changed
`--component` file on a store that ran before, has no single default build any more, so a create
on a domain with no vetting of the module fails as a missing module; with a vetting, the vetted
build runs, as before. And a start refuses a store that holds a package this build of the node
cannot load: one whose new build is no lineage of the old, or one built against an earlier
`contract.wit`. The way out is to remove its row, with `DELETE package:⟨package id⟩` in the
participant's database (the node does not run at that point, so `RemovePackage` is not reachable),
or to start on a fresh one.

**Removing a package** (issue #443). `RemovePackage` takes a package id and a `force` flag. Without
`force` it is refused, as `FAILED_PRECONDITION`, while this participant vets the package on any
domain (unvet it first), and while a contract created under it is active here (in the ACS, as
Canton's `checkPackageUnused` reads it), because a contract whose build is not loaded fails every
later use as a missing module. With `force` it goes regardless, and the answer lists the vettings
and whether an active contract was left behind. A package that was never taken, or was removed already, is `INVALID_ARGUMENT`. The
removal builds the registry without the package first, and every check a registry passes runs
again over what is left; it then deletes the row, and then swaps the registry in. So a refusal or
a store that fails changes nothing, the running registry never holds a package a restart would not
load, a request in flight finishes on the registry it started with, and a restart does not load
the package. A removal and a vetting take one lock, so a package removed since is not vetted
afterwards. The vetting is not unvetted by the removal, as in Canton: `UpdateVettedPackages` does
that. The package can be uploaded again, and is then stored and loaded as new.

**A file has no source.** A package imported from a `--component` file has no source bundle on
record, so it cannot be vetted through this service until an upload of the same bytes names its
source, which is then kept. Vetting such a package with `just topology ... add vet` still works.
A source, once recorded, is never replaced through the service; a wrong one is corrected by
editing the row.

**Vetting is the participant's own transaction.** An upload vets by default, on the named domain
or the participant's one domain. `UpdateVettedPackages` vets or unvets known packages. Each vetting
is a `VettedPackage` signed with the participant's member key and ordered through the same
dispatcher as a party's hosting, and the call answers once the participant's own apply loop has
folded it. A change the state already holds orders nothing. The changes run one after another
and are not atomic: one that fails ends the call with its error, and the ones before it stand.
A call that names no package is `INVALID_ARGUMENT`.

**Validating** runs the checks and stores and loads nothing, but the compiled component joins the
node's on-disk compilation cache, as every component the node has seen does. A named domain must
be one the node is on; the lineage is checked against every build loaded here.

**Listing.** `ListKnownPackages` returns every stored package in the order it became known: its
id, module, version, size, the time it became known, its source, and the domains this participant
vets it on now.

**Where it is served.** Beside `PartyManagementService`, on `--admin-listen` only.

## Using it

```sh
altcanton-participant --id p1 ... --admin-listen 127.0.0.1:50071

just packages upload http://127.0.0.1:50071 bundles/counter
just packages upload http://127.0.0.1:50071 counter.wasm <source-hex> --no-vet
just packages validate http://127.0.0.1:50071 bundles/counter
just packages list http://127.0.0.1:50071
just packages vet http://127.0.0.1:50071 <package-hex> --domain domain-a
just packages unvet http://127.0.0.1:50071 <package-hex>
just packages remove http://127.0.0.1:50071 <package-hex> [--force]
```

A bundle comes from `cargo run -p altcanton-bundle -- pack <guest-crate> <out-dir>`.

## Compared with Canton

The service and its field names follow Canton's (`package_management_service.proto`, read at
`digital-asset/canton` `3694e3f` on 2026-12-10). The departures:

- **A package is one component and its source id, not a DAR.** The calls are `UploadPackage` and
  `ValidatePackage`, not `UploadDarFile` and `ValidateDarFile`.
- **The responses say what happened.** Canton's upload and validate responses are empty; here they
  carry the package, whether it was stored, and the vetting's sequence.
- **A vetting names packages by id only**, with no validity window, no dry run and no force flags.
  Each package named is one topology transaction, ordered in the order given.
- **The bytes are checked by the participant, the source by the client.** Canton's participant
  holds the DAR's sources itself.
- **A separate address**, as for parties. Under `--auth` it verifies tokens as `--listen` does, and
  every call needs `ParticipantAdmin` (issue #415); `--token-file <path>` sends one.
- **The lineage is checked against every build loaded**, not against the builds vetted on one
  domain, so `ValidatePackage`'s domain only has to name a domain the node is on. Canton checks
  upgrade compatibility against what is vetted on the synchronizer.
- **`UpdateVettedPackages` is not atomic**, and its answer lists each package's outcome rather
  than Canton's past and new vetted sets.
- **`known_since` is microseconds since the epoch**, not a `Timestamp`.
- **`RemovePackage` is on `PackageManagementService`**, not on Canton's participant admin
  `PackageService` (`package_service.proto`, with the checks in `PackageService.scala` and
  `PackageOps.scala`, read at `3694e3f`), beside the upload it undoes. Like Canton's, without
  `force` it refuses a package that is vetted and one an active contract uses, and `force` skips
  both. Canton's `TODO(#17635)` says removal is unsafe against the Ledger API in flight; so is
  this: a node that creates under a package it does not vet (a domain with no vettings runs a
  module's one configured build) can create a contract between the check and the swap.
- **An unknown package is `INVALID_ARGUMENT`.** Canton's removal of one passes its checks and is
  idempotent.
- **The answer lists what `force` left behind**, where Canton's is empty.
- **The use check reads templates' packages.** A package that only an interface's module holds
  is not counted as used.
- **The use check walks the ACS**, so it is not free on a large ledger.
- **An upload can fill in a source** that a `--component` import left unknown.
