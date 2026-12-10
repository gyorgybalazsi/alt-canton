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
| the vetting refused by the fold | `FAILED_PRECONDITION`, with the fold's reason |

**One registry, shared.** The participant keeps one set of loaded components for its whole life,
shared by its apply loop, its submission service and this service. An upload builds the next set
from the current one plus the new component, compiling only the new one, and swaps it in. A
request takes the set in place when it starts, so a request in flight during an upload finishes
on its own set, and the next request sees the new package. Uploads run one at a time.

**The database is the one source.** At start the participant loads every package its `package`
table holds, then imports each `--component` file the table lacks, with the same checks. A file
already stored is skipped, and one stored under another module name stops the node. So a restart
keeps every uploaded package with no flag for it, and a store-backed participant may start with
no `--component` at all. A package is never removed.

**A file has no source.** A package imported from a `--component` file has no source bundle on
record, so it cannot be vetted through this service until an upload of the same bytes names its
source, which is then kept. Vetting such a package with `just topology ... add vet` still works.

**Vetting is the participant's own transaction.** An upload vets by default, on the named domain
or the participant's one domain. `UpdateVettedPackages` vets or unvets known packages. Each vetting
is a `VettedPackage` signed with the participant's member key and ordered through the same
dispatcher as a party's hosting, and the call answers once the participant's own apply loop has
folded it. A change the state already holds orders nothing.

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
- **A separate address**, as for parties, until issue #317's rights guard these services.
