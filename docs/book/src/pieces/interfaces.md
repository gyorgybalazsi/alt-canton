# Interfaces

A contract can be used by a caller that does not know its template. An interface declares a view, methods and choices; a template implements it; and a guest or a client exercises or fetches a contract through the interface alone. This is Daml's interfaces, issue #264, [`docs/design/264-interfaces.md`](https://github.com/gyorgybalazsi/alt-canton/blob/main/docs/design/264-interfaces.md).

## The problem

Without interfaces, every call names a template. `l.exercise::<C>` names the choice's template, `l.fetch::<T>` refuses a contract of any other template, and a client's exercise command names the template too. A wallet, an exchange or a settlement that moves "any asset" would have to know every asset template in advance, and a new asset template would mean a new build of each of them.

## How it works

**An interface lives in a module of its own, with no template.** [`example-contracts/asset-lib`](https://github.com/gyorgybalazsi/alt-canton/blob/main/example-contracts/asset-lib/src/lib.rs) declares `Asset`: a view type (`AssetView`, Daml's `viewtype`), a pure method `describe`, an update method `give_to`, and the choices `Give` and `Describe`. The `asset` component lists the interface and its choices. A schema with both templates and interfaces is refused at load, and a later build of an interface module may not change an interface (Daml's documentation says interfaces are not upgradable).

**A template implements it with `#[implements(Asset)]`**, supplying the view and the methods in its own terms: `token-lib`'s `Token` and `iou`'s `Iou` both do. The component lists `instances: [Token: Asset]`. The registry refuses at load an instance whose view or method types differ from the interface's, and one that lacks an instance an interface `requires`. A later build of a template may change an instance's code but not drop it (Canton's `MissingImplementation`).

**An interface choice is written once, in the interface.** Its controllers, its observers and its body are the interface's code, as in Daml: a template cannot change what `Give` does. The body sees the contract as an `Iface<dyn Asset>`, a handle the host issues, and calls the view and the methods through it. A method runs in the template's build: a pure one with no ledger, an update one with the calling body's authority, its actions landing in the caller's frame. Whether a method is an update is read from the interface build's schema, never from the guest.

**An exercise or fetch through an interface checks the instance first.** Before any interface code runs, the host checks that the contract's build declares an instance of the interface, and refuses otherwise (Daml's `ContractDoesNotImplementInterface`). It then resolves the interface's build as it resolves a create's, through the submitting participant's vettings, and records both on the action: `Exercise` and `Fetch` carry the interface and the interface build that ran, the view hash binds them, and a confirmer re-runs that recorded build. Every informee's host must have vetted it, or the view is rejected as `unvetted_package`.

## From a client

**An exercise or a fetch command may name an interface instead of a template.** `participant.proto`'s `ExerciseCommand` and `FetchCommand` carry an optional `interface`. The client names only the interface; the participant resolves its build. Canton puts the interface's id in `template_id`; here the two fields stay apart, so a command cannot be read two ways, and a command that sets both is refused `INVALID_ARGUMENT`. `ledger_client::interface_exercise_command` builds one from an interface choice's own type, and `interface_fetch_command` a fetch.

**A read filter may name an interface.** `InterfaceFilter { interface_id, include_interface_view, include_created_event_blob }` matches a contract whose creation build declares an instance of the interface, among the builds this participant loaded, as Canton's matches the templates its package metadata says implement the interface. A filter naming an interface no loaded build declares is refused `NOT_FOUND`, `TEMPLATES_OR_INTERFACES_NOT_FOUND`, after the caller's rights are checked, so a caller without them learns nothing of what is loaded. The flags of every filter that matches an event are ORed, as Canton's are. `ledger_client::interface_for` builds one.

**A created event carries the views it was asked for.** Each `InterfaceView` names the interface, the view's status, the view and `implementation_package`, the template build that computed it. The participant computes a view when it serves the event, by calling the template build's view in a pure call, as Canton computes it at read time. The build is the newest one of the template's module that this participant loaded and vets on the contract's synchronizer, at its latest topology, that still implements the interface, and whose version is above the creation build's, with the stored argument translated to its shape as an upgrade translates it; with none, the creation build. A view that fails carries its status, no value and no build, as Canton's, and the read goes on. Successful views are cached per contract, interface and build; a failed one is computed again on every read that asks for it. `ledger_client::interface_view` decodes one into the interface's view type.

**An exercise names its interface.** `ExercisedEvent.interface_id` is the interface a choice was exercised through, and an archive, or a consuming exercise, matched by an interface filter that asked for a view carries Canton's `implemented_interfaces`.

## Limits

- A served view never runs under a build older than the creation build. Canton's `implementation_package_id` allows a downgraded build; we found no rule in Canton's code for choosing one (the design's Q8), so none is chosen here.
- The build a view runs under follows this participant's vettings as they stand when the event is served, not as they stood at the event's offset, so the same event read twice can name a newer build the second time.
- A served view does not rerun the newer build's precondition or compare its signatories, as an upgraded exercise does: a view runs no ledger and authorizes nothing.
- An interface filter matches only builds this participant loaded. A contract created under a build it never loaded matches no interface filter, as in Canton, whose filter reads its own package store.
- Daml's `toInterface` on a value a guest built, and the unchecked `fromInterfaceContractId`, are left out (the design's Q10).
