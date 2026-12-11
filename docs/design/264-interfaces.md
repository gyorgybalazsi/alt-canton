# #264 — Interfaces in the contract language, as Daml has them

**Issue:** [#264](https://github.com/gyorgybalazsi/alt-canton/issues/264), Daml-style interfaces
for the Rust/Wasm contract language.

**Status:** design, for György's review. Nothing is built until he merges it. §9 lists the open
questions, each with a recommendation. An independent review's findings are folded in. György
decided on 2026-12-08: Q3 (a), enforce both interface-module rules; Q1, Q2 and Q9 as
recommended; Q8 left to us, settled in I11 after reading Canton. The remaining questions stand as
recommended, at his word.

**Sources.** The repository was read at `7843ba3` (main), with PR #349 (#332 U3, the upgrade
check) open on top. Canton is read from `digital-asset/canton` at `3694e3f` (2026-11-23), on
2026-12-08:

- `community/daml-lf/transaction/.../transaction/Node.scala`: `Node.Exercise` and `Node.Fetch`,
  each with `interfaceId: Option[TypeConId]`, and `packageIds`, which counts the interface's
  package beside the template's.
- `community/daml-lf/interpreter/.../speedy/compiler/Compiler.scala`:
  `translateInterfaceChoiceBody`, `compileFetchInterface` and `compileInterfaceInstance`, which
  show where an interface choice's controllers, observers and body come from.
- `community/daml-lf/interpreter/.../speedy/SBuiltinFun.scala`: `getInterfaceInstance`,
  `SBFetchInterface` and `fetchInterface`, `SBCallInterface`, `SBViewInterface`,
  `SBResolveSBUBeginExercise` and `SBResolveSBUInsertFetchNode`.
- `community/daml-lf/validation/.../validation/Typing.scala`: `checkIfaceMethod`, and the
  instance checks `EMissingMethodInInterfaceInstance` and `EUnknownMethodInInterfaceInstance`.
- `community/daml-lf/validation/.../validation/Upgrading.scala`: `checkContinuedIfaces`,
  `TriedToUpgradeIface` and `MissingImplementation`.

The documentation at docs.canton.network, read 2026-12-08: the Daml Language Reference's
"Reference: Interfaces" (`appdev/reference/daml-language-reference`) and "Smart Contract Upgrade"
(`appdev/deep-dives/smart-contract-upgrade`). Where they and the source differ, §2 says so.

---

## 1. The problem, in one paragraph

**A contract can only be called by a caller that knows its template.** `l.exercise::<C>` names the
choice's template through `C::Tpl`, `l.fetch::<T>` refuses a contract of any other template, and a
client's `exercise_args` names the template too (`altcanton-contract/src/lib.rs`). So a wallet, an
exchange or a settlement contract that wants to move "any asset" has to know every asset template
in advance, and a new asset template means a new build of each of them. Daml solves this with
interfaces: an interface declares a view, methods and choices; a template implements it; and a
caller exercises or fetches through the interface without knowing the template behind it.
alt-canton has none of this, and #332's upgrade check skips Canton's interface rules for that
reason.

## 2. What Daml and Canton do

**An interface is a type with a view, methods and choices.** The reference: an interface is
declared with `interface I where`, defines an abstract type `I` whose values cannot be built or
taken apart directly, and must have a `viewtype`, which must be a record. Each method becomes a
function from `I` to its result type. A method's type is any type of kind `*`
(`Typing.checkIfaceMethod` checks only `checkType(method.returnType, KStar)`), so **a method may
be an `Update`**: it can create, fetch and exercise.

**An interface choice is written once, in the interface.** Its controllers, its observers and its
body are all expressions of the interface's own package, with `this : I` bound to the contract
cast to the interface (`Compiler.translateInterfaceChoiceBody`: `SBFetchInterface` binds `this`,
then the interface choice's `controllers`, `choiceObservers` and `update` are translated). A
template does not override an interface choice. What a template supplies is the view and the
methods, which the interface's code reaches through `SBViewInterface` and `SBCallInterface`.
**This corrects the issue's text**, which said the controllers are the ones the implementing
template gives: they are the interface's, though they usually read the view or call a method.
The reference adds that interface choices may be `nonconsuming` but not `preconsuming` or
`postconsuming`.

**A template implements an interface with an instance.** `interface instance I for T where` gives
the `view` and every method, with `this : T` and the template's fields in scope; a missing or
unknown method is a type error (`EMissingMethodInInterfaceInstance`,
`EUnknownMethodInInterfaceInstance`). The reference says the instance "must appear in the
matching template's declaration". Daml-LF itself looks an instance up under the template **or**
the interface (`getInterfaceInstance` tries `mkRef(templateId)` then `mkRef(interfaceId)`), which
is the older "retroactive instance" form the surface language no longer writes.

**`requires`.** `interface I requires J, K` makes every instance of `I` also an instance of `J`
and `K`, and the list must be transitively closed.

**Conversions.** `toInterface` (template value to interface value), `fromInterface` (back,
`Optional`), `toInterfaceContractId`, `fromInterfaceContractId` (unchecked: the reference warns it
does not verify the contract's type), `coerceInterfaceContractId`, and `fetchFromInterface`
(fetch, then cast to a template, `Optional`).

**Exercise and fetch by interface.** `exercise` on a `ContractId I` fetches the contract, casts it
to `I`, and fails with `ContractDoesNotImplementInterface` when its template has no instance of
`I` (`SBuiltinFun.fetchInterface`). `fetch` on a `ContractId I` returns the interface value `I`,
not its view; a caller that wants the view applies `view`.

**The transaction records the interface.** `Node.Exercise` carries the contract's `templateId`
and the `interfaceId` it was exercised through, and `Node.Fetch` carries `interfaceId` too
(`SBResolveSBUBeginExercise` and `SBResolveSBUInsertFetchNode` set `interfaceId = Some(..)`).
The choice is named by `QualifiedChoiceId(interfaceId, choiceId)`, so a template choice and an
interface choice of one name do not collide. `packageIds` returns both packages, so a confirmer's
vetting check covers the interface's package as well as the template's.

**Authorization and informees do not change.** An interface exercise is an exercise node like any
other: its actors are the controllers the interface choice computed, and its informees follow
from the node's `consuming` flag, signatories, stakeholders and choice observers.

**Upgrading.** The upgrade documentation: "Interface and exception definitions are not
upgradable", "If an interface definition is present in v1 of a package, it must be removed from
all subsequent versions of that package", and "It is very strongly recommended that you do not
compile interfaces or exceptions in a package alongside templates". The compiler warns when a
package defines both. An instance's implementation may change in an upgrade, but "Packages with
new versions cannot remove an instance that is already there" (`MissingImplementation`, enforced
by `Upgrading.scala`). **The source enforces less than the documentation says:** at `3694e3f`,
`checkContinuedIfaces` builds `TriedToUpgradeIface` and discards it, behind a TODO waiting for a
compiler flag to go away, so a participant does not refuse an upgraded interface. Neither text
asks a later build to keep an interface unchanged: the documentation asks for it to be removed,
and the code lets it change. Both are safe in Canton because an interface's id carries its
package, so a changed interface in a new package is a different interface, and a caller compiled
against the old one keeps the old one.

**An exercise by interface runs the preferred template build.** `fetchInterface` resolves the
contract's package name through the package preference, loads that template build, checks it
implements the interface, translates the argument and re-checks the metadata, as any upgrade
does. The upgrade documentation: "the package preference is used for selecting the target
implementation package".

**The Ledger API serves interfaces.** An exercise command may name an interface in place of a
template, a read filter may name an interface (`InterfaceFilter`, with
`include_interface_view`), and a `CreatedEvent` carries `interface_views`. #260's read API left
those out and points here (`docs/design/260-read-api.md`).

## 3. What alt-canton has today

- **A package is one component**, serving one module (`module!`, the `module()` export). A code
  ref is `{ module, name }`. A component may define nothing and list another crate's templates
  (`example-contracts/token`).
- **Every call into a template goes through the host.** A guest body calls `create`, `fetch` and
  `exercise` imports; the host resolves the target, picks the build that runs (the recorded
  package for an existing contract), and calls that component's exports: `signatories`,
  `observers`, `precond`, `agreement`, `consuming`, `controllers`, `choice-observers`,
  `exercise-choice` (`altcanton-execution/wit/contract.wit`, `interp.rs`).
- **`Exercise` names a target and a choice, not a template.** `Exercise { target, choice, actors,
  choice_observers, argument, consuming, consequences }` and `Fetch { target, actors }`
  (`altcanton-model/src/transaction.rs`). A confirmer re-runs a view core from a `Command` rebuilt
  from the tree, whose `code_ref` is `None` (`interp.rs`, `Command::Exercise`).
- **A host mode separates pure calls from updates.** `Mode::Pure` (party sets, precondition,
  agreement) traps any ledger import; `Mode::Update` runs a body (`altcanton-execution/src/host.rs`).
- **The schema export** (#332 U2) describes templates, choices and the named types they reach,
  with each type's module and version. U3 (#349) checks a lineage with Canton's rules "minus keys
  and interfaces".
- **No generic payload access.** A guest decodes a payload only into a Rust type it compiled. A
  guest cannot read another package's template, which is exactly the gap an interface fills.

## 4. The design

### I1. An interface lives in a module of its own

An interface is declared in a crate whose component serves an **interface module**: a module that
declares interfaces and their choices, and no template. A later build of an interface module
declares the same interfaces as the earlier one: the same view type, methods, `requires` and
choice signatures, compared in the schema without the version. **This departs from Canton's
code and from its documentation, and keeps Canton's outcome** (corrected 2026-12-11; this text
first called it the documentation's rule, which two reviewers of PR 441 found it is not). The
documentation says interfaces are "not upgradable" and asks for them to be removed from later
versions of their package; the code, at `3694e3f`, lets them change (§2). Canton can allow either
because its interface id carries the package. Here an interface is named by `module:Name`, with no
package, so the only way to keep "a changed interface is a different interface" is to refuse the
change: an author who wants another interface gives it another module, as Canton's would get
another package. A module that declares templates and interfaces both is refused where Daml's
compiler only warns. §9 Q3 decided to be that strict, and György confirmed it on 2026-12-11 after
the correction.

**The reason is type stability.** A template build implements an interface it was compiled
against: its instance returns that view type and those methods' types. If a later interface build
changed them, every template build compiled against the earlier one would stop matching, and
contracts already on the ledger would stop being reachable through the interface.

**Determinism comes from the record, not from the freeze.** Two builds with equal schemas can
still run different choice bodies, so I6 records which interface build ran, by package, and every
confirmer runs that build.

**Which interface build runs.** Before #332 U6: the build of the interface module that the
submitting participant vetted most recently, resolved by a recipient through the sender's
vettings at the request's sequence, exactly as a create's build is today
(`Interpreter::with_vetted`). After U6: the request's preference map, which then holds the
interface module like any other module the command reaches.

### I2. The authoring surface

```rust
// crate asset-iface: module!("asset", "1.0.0")
#[derive(Payload)]
pub struct AssetView { pub issuer: Party, pub owner: Party, pub amount: Int }

#[interface(view = AssetView)]
pub trait Asset {
    /// A pure method: it runs in the implementing template's build, with no ledger.
    fn describe(&self) -> String;
    /// An update method (Daml's `method : Update ..`): it runs in the implementing template's
    /// build, with the calling body's authority.
    fn give_to(&self, l: &dyn Ledger, to: Party) -> Update<ContractId<dyn Asset>>;
}

/// An interface choice: written once, here, for every template that implements `Asset`.
#[choice(interface = Asset, consuming, controller(this.view()?.owner))]
pub struct Give { pub to: Party }
impl Give {
    fn body(self, l: &dyn Ledger, this: Iface<dyn Asset>, _self_id: ContractId<dyn Asset>)
        -> Update<ContractId<dyn Asset>> {
        this.give_to(l, self.to)
    }
}

altcanton_contract::guest! {
    module: "asset", version: "1.0.0",
    interfaces: [Asset],
    choices:    [Give],
}
```

```rust
// crate token-lib: the template implements the interface
#[template(signatory(issuer), observer(owner))]
#[implements(Asset)]
pub struct Token { pub issuer: Party, pub owner: Party, pub amount: Int }

impl AssetInstance for Token {           // generated name; checked by #[implements]
    fn view(&self) -> AssetView { AssetView { issuer: self.issuer.clone(), owner: self.owner.clone(), amount: self.amount } }
    fn describe(&self) -> String { format!("{} tokens", self.amount) }
    fn give_to(&self, l: &dyn Ledger, to: Party) -> Update<ContractId<dyn Asset>> {
        Ok(l.create(&Token { owner: to, ..self.clone() })?.to_interface())
    }
}

// crate token: the component
altcanton_contract::guest! {
    module: "token", version: "1.1.0",
    templates: [Token],
    choices:   [Transfer],
    instances: [Token: Asset],
}
```

The spellings are illustrative and the build settles them; the shape is the decision:

- `#[interface]` on a trait declares the interface: its code ref is the trait's name in the
  crate's `module!`, its view type a `PayloadRecord` (Daml's "must be a record"), and each trait
  method a method. A method with a `&dyn Ledger` parameter is an update method; one without is
  pure. Method arguments and results are payload types, as choice arguments and results are.
- `#[choice(interface = I, ...)]` declares an interface choice: consuming or `nonconsuming`
  (never pre- or postconsuming, as in Daml), controllers and observers computed from `this` and
  the argument, and a body that receives `this: Iface<dyn I>` and the contract's id.
- `#[implements(I)]` on a template, plus an `impl` of the generated instance trait, is the
  instance. rustc enforces "every method implemented, none extra", which is Daml's
  `EMissingMethodInInterfaceInstance` and `EUnknownMethodInInterfaceInstance`.
- `guest!` gains `interfaces:` (only in an interface module, which lists no template) and
  `instances:` (only in a template's component, for templates it lists). It refuses an instance
  for a template it does not list, and, for `requires` (I10), an instance whose required
  instances are missing.
- Conversions: `ContractId<T>::to_interface::<I>()` (Daml's `toInterfaceContractId`, checked at
  compile time against the instance), `ContractId<dyn I>::coerce::<J>()`
  (`coerceInterfaceContractId`), and `l.fetch_from_interface::<T>(&cid) -> Update<Option<T>>`
  (`fetchFromInterface`).
- **Two departures from Daml, both deliberate.** There is no unchecked `from_interface_cid`
  (Daml's `fromInterfaceContractId`, which the reference warns does not verify the type): a caller
  that wants the template's type uses `fetch_from_interface`. And there is no `toInterface` on a
  template value the guest built itself: a guest that holds a `T` has compiled `T`'s instance, so
  it calls `tpl.describe()` natively, in its own build, as Daml's statically linked code does.
  An interface value comes only from the host (I3).

### I3. The interface value in a guest

The interface's own crate cannot decode a template it has never seen, so **`Iface<dyn I>` is a
host handle**: a number naming an entry in a table the host keeps for the transaction. The entry
holds the contract's id, its template's code ref, the template build that runs it, and its
argument. The host makes an entry only for `this` in an interface choice body and for the answer
to `fetch_interface`; both come with a node (the `Exercise` or the `Fetch`) that names the
contract, and the template build in the entry is the one that node runs (the recorded package
today; U6's chosen build later). A guest never holds the payload, so it cannot alter it, and a
view or method call can reach only a template build that an action of the transaction already
runs. A handle from another transaction, or a number the host never issued, traps.

`this.view()` and every method call go to the host, which runs the entry's template build:

- `view()` and pure methods run in `Mode::Pure`, so they may be called from controllers and
  choice observers, as Daml's `view this` is.
- Update methods run in `Mode::Update` with **the calling body's authorizers**: a Daml method is a
  function call inside the body, not a new exercise, so it gets no authority of its own and adds
  no node to the tree. What it creates, fetches or exercises lands in the calling body's frame.
  This needs a new host path: run an export in `Mode::Update` with the caller's authorizers,
  appending to the caller's open frame, without pushing a frame or recording an exercise.
  `run_exercise` has no such path today.
- **The host refuses an update method in `Mode::Pure`** before it dispatches, reading the method's
  update flag from the interface's schema (I9). A guest's claim about the flag counts for nothing.
  Without that refusal, a controller function could create contracts.

A method runs another package's code with the caller's authority. That is no new power: a body
can already `create` or `exercise` into any template it names, under the same authority, and the
template's own signatory checks still apply to everything the method does.

### I4. The boundary

`iface` below is a host handle (I3), a `u32`. New **imports**, available in `Mode::Update` (a body)
and, where marked, in `Mode::Pure`:

| Import | Does |
|---|---|
| `fetch-interface(cid, iface-ref: code-ref) -> result<iface, string>` | Fetch by interface: records a `Fetch` with its interface (I6) and answers a handle |
| `exercise-interface(cid, iface-ref: code-ref, choice, arg: value) -> result<value, string>` | Exercise by interface |
| `interface-view(this: iface) -> result<value, string>` | `view`, also in `Mode::Pure` |
| `call-method(this: iface, method, arg: value) -> result<value, string>` | A method; a pure one also in `Mode::Pure`, an update one refused there (I3) |

`exercise-interface` names the interface once. Its argument is a bare `value`, not a `payload`
with a code ref of its own, so the guest cannot state the interface twice and the host has
nothing to compare that the guest alone supplied (the reason `create` takes no separate code ref,
in the WIT's own comment). **The host's real check is that the contract's template build
implements the named interface** (I5 step 2), which compares the guest's claim with the build the
host resolved: two independent sources. The handle carries its interface, so `interface-view` and
`call-method` name none.

New **exports**. A template's component answers for its instances; an interface module's
component answers for its interfaces' choices:

| Export | Component | Answers |
|---|---|---|
| `view(code, iface-ref, contract-arg) -> result<value, string>` | template's | the instance's view |
| `method(code, iface-ref, method, contract-arg, arg: value) -> result<value, string>` | template's | a method's result |
| `interface-consuming(iface-ref, choice) -> result<bool, string>` | interface's | the choice's flag |
| `interface-controllers(iface-ref, this: iface, choice-arg: value) -> result<list<string>, string>` | interface's | its controllers |
| `interface-choice-observers(iface-ref, this: iface, choice-arg: value) -> ...` | interface's | its choice observers |
| `interface-exercise(iface-ref, cid, this: iface, choice, choice-arg: value) -> result<value, string>` | interface's | runs the body |

**How `this` reaches the interface's component**: the host makes a handle entry for the target
before it calls `interface-controllers`, and passes the number. The interface's code reads the
contract only through that handle, so the template's payload never crosses into a component that
cannot decode it. An interface module's component refuses every template export, since it lists
no template; a template's component refuses the interface exports likewise. Admission
(`altcanton-execution::admission`) is unchanged: the new imports are part of
`alt:contract/ledger`.

### I5. How the host runs an exercise by interface

For `exercise-interface(cid, I, choice, arg)` and for a client command that names an interface:

1. Resolve `cid` as today, and pick the template build that runs it: today the recorded package;
   after #332 U6, the preferred build of the template's module, upgraded as U4 says and checked as
   U5 says (`fetchInterface`'s behaviour). **Every rule 270 sets for running a contract under a
   build other than its creation build applies unchanged** to an interface exercise, a
   `fetch_interface`, and the views and methods called through their handles: U4's translation,
   U5's metadata check, §5's option D (`upgrades = "none"` keeps the contract on its creation
   build) and option C (an external signatory's `UpgradeConsent`). The interface is a way to
   reach a contract, not a way around its upgrade policy.
2. Read that build's schema and **refuse unless it declares an instance of `I`**, as
   `ContractDoesNotImplementInterface` does. At the submitter this is a command error. At a
   confirmer it is a re-interpretation that fails, so the view is rejected as `conformance`, with
   no new reason code: a confirmer only meets it when a submitter recorded an interface exercise
   its own run could not repeat.
3. Pick the interface module's build (I1).
4. In the interface's build: `interface-consuming`, then `interface-controllers` and
   `interface-choice-observers` in `Mode::Pure`, then the authorization check against the
   context, exactly as `run_exercise` checks a template choice today, before any body runs.
5. Push a frame and run `interface-exercise` in `Mode::Update`, with the body authority
   `exercise_authority(target signatories, actors)`: one-level authorization (#214) does not
   change. View and method calls through a handle run the handle's template build (I3).
6. Record the `Exercise` with its interface and the interface build (I6), and the controllers as
   actors.

A nested `exercise-interface` from a body follows the same path. The depth limit counts an
interface exercise as one exercise. Fuel, nodes, memory and the deadline are the transaction's
shared budget (`altcanton-execution::limits`), and every call into a component, a view or a
method included, is charged as a store, like any export.

### I6. The ledger model records the interface and its build

- `Exercise` and `Fetch` gain `interface: Option<InterfaceRef>`, where `InterfaceRef { code_ref,
  package }` names the interface and **the build of the interface module that ran**. Canton's
  `interfaceId` is a `TypeConId`, which carries a package id, so its node records the same pair.
  `None` is a template action, as today. A `Fetch` by interface runs no interface code, but it
  records the package all the same, as Canton's does, so the vetting check (I8) covers it.
- **The choice name is qualified by the interface**, as `QualifiedChoiceId` qualifies it: an
  `Exercise` of `Give` through `asset:Asset` and a template choice `Give` on the same contract are
  different choices. Reinterpretation rebuilds `Command::Exercise` with the recorded interface and
  runs the recorded interface build, so a confirmer dispatches and runs the same way the
  submitter did. A confirmer refuses a recorded interface build that is not a build of the
  interface's module.
- **The core hash covers the field**, so the view hash binds both the interface and its build; a
  missing or altered one fails conformance. The core's encoding changes, so `CORE_DS` moves to
  `altcanton-view-core-v2`. #332 U6 adds `package` to the same two actions, and whichever lands
  first takes `v2`; the other takes `v3`. A new separator passes
  `no_domain_separator_is_a_prefix_of_another`.
- **The wire** carries it as an optional message of a code ref and a 32-byte package, in
  `transaction.proto`'s `Exercise` and `Fetch` and `confirmation.proto`'s `CoreExercise` and its
  fetch. The codec's round-trip fixtures set it, since a `None` fixture hides a dropped field (the
  measurement discipline).
- **The store** writes `interface_module`, `interface_name` and `interface_package` on `exercised`
  and `fetched`, in the projection only, beside alt-canton's `template_name` shape.
  canton-event-graph-syncer writes `interface` as a template value; the explorer reads
  alt-canton's flat shapes already, so the explorer change is one query branch (§6).
- **Authorization, informees, projection and the view tree do not change.** An interface exercise
  has actors, choice observers, a consuming flag and a target, and every rule reads those.

### I7. Fetch by interface

`l.fetch_interface::<I>(&cid) -> Update<Iface<dyn I>>` records a `Fetch` with its interface and the
interface build (I6), and returns a handle to the interface value, as Daml's `fetch` on a `ContractId I` returns `I`. The fetch's
actors and authorization follow `do_fetch` unchanged (Canton's `authorizeFetch`). A convenience,
`l.fetch_view::<I>(&cid) -> Update<I::View>`, fetches and applies `view`. The issue asked whether
fetch should return the view or the whole payload; Daml returns neither on its own, but the
interface value, and §9 Q4 recommends the same.

### I8. Vetting covers the interface's build

Today `check_view_vetting` (`altcanton-validation/src/checks.rs`) collects the packages a
subtree runs from two sources: every `Create`'s package and every input contract's recorded
package. It reads no `Exercise` or `Fetch`, because until now each one ran its target's creation
package, which is an input's or a create's.

**It gains a third source: the interface build recorded on each `Exercise` and `Fetch`** (I6), as
Canton's `packageIds` returns `interfaceId.packageId` beside `templateId.packageId`. Every host of
every informee of an interface action must vet the interface module's build, or the view is
rejected as `unvetted_package`. The submitter checks the same before ordering.

**The template builds that views and methods run need no new source.** A handle names only the
template build of the `Exercise` or `Fetch` that made it (I3): today that is the target's
creation package, an input's; after #332 U7, the node's own `package`, which U7 adds to the same
check. No view or method call can reach a build that no node records, which is why I2 drops
`toInterface` on a guest-built value: that is the path by which code reached through an interface
would have appeared in no node at all.

### I9. The schema and the upgrade check

- **The schema records interfaces and instances.** An interface module's schema lists each
  interface: its view type, its methods' argument and result types and whether each is an update,
  `requires`, and its choices (argument type, result type, consuming flag), all under the
  interface module's name and version. A template build's schema lists each instance as the
  template's name, the interface's code ref, and the interface module's version it was compiled
  against, which makes the interface module a declared dependency (U2), so U6's dependency filter
  covers it.
- **The registry checks an instance at load against the interface it names**: the view type and
  every method's types equal the interface module's schema. A template compiled against another
  interface definition is refused, as a component with a wrong `module()` is. The registry loads
  every component first and checks instances after, so the order of `--component` flags does not
  matter. A template build whose interface module is not loaded at all loads, and any action that
  reaches the instance then fails as a missing module would (`MissingModule`); whether a
  participant may vet such a build is the vetting check's question, not the registry's.
- **`check_upgrade` gains `MissingImplementation`**: a later build keeps every instance of the
  earlier one. The implementation may change, as Canton allows.
- **An interface module's lineage keeps one definition** (I1): `check_lineage` refuses a later
  build whose interfaces differ from the earlier one's (`TriedToUpgradeIface`), and refuses a
  module that declares both a template and an interface. Neither Canton's source nor its
  documentation asks for the first (§2, I1); it keeps Canton's outcome under our package-less
  interface names; §9 Q3 decided it.
- Sabotage rows for each new rule, as #349 has for U3's.

### I10. `requires`

`#[interface(view = V, requires(J, K))]` declares that every instance of `I` is also an instance of
`J` and `K`. The macro requires the list to be transitively closed, as Daml does, by checking that
each listed interface's own `requires` is a subset. `guest!` refuses an `instances:` entry
`T: I` unless `T: J` and `T: K` are listed too, and the registry checks the same from the schema at
load. `Iface<dyn I>::to_required::<J>()` asks the host for a handle to the same entry viewed as
`J`, which always succeeds, and `Iface<dyn J>::from_requiring::<I>()` answers `None` unless the
entry's template build implements `I` (Daml's `SBFromRequiredInterface`).

### I11. Clients and the read API

- `Command::Exercise` and `Command::Fetch` gain `interface: Option<CodeRef>`;
  `interface_exercise_args::<C>` builds an exercise from an interface choice, as `exercise_args`
  builds a template one. On the wire, `participant.proto`'s `ExerciseCommand` (which already has
  an optional `code_ref`, the template claim) and `FetchCommand` each gain an optional
  `interface`. Canton's exercise command names an interface by putting its id in `template_id`;
  ours keeps the two fields apart, so a command cannot be read two ways.
- `ledger.proto`'s `CumulativeFilter` gains `InterfaceFilter { interface_id,
  include_interface_view }`, and `CreatedEvent` gains `interface_views`, as in Canton. A filter
  matches a contract whose creation build declares an instance of the interface. The participant
  computes a view when it serves the event, by calling the creation build's `view` export in
  `Mode::Pure`, as `agreement` is recomputed today rather than stored.
- **Which build computes a served view (Q8)**, after Canton's `LfValueTranslation`
  (`asyncInterfaceViews`, `toInterfaceView`) and `IndexServiceImpl.InterfaceViewPackageUpgrade`,
  read 2026-12-08 at `3694e3f`. Canton does not use the creation package as such: for each
  interface it asks `InterfaceViewPackageUpgrade.upgrade` for "an optimal package-id" of the
  template's instance, computes the view with the engine under that build from the stored
  argument, and returns the build it used in `InterfaceView.implementation_package_id`. A failure
  is not an error of the whole read: that one view carries a `view_status` and no value. We did
  not find the implementation of `upgrade`, so "optimal" is not defined here from its code.
  **We match that outcome**: the participant computes the view under the newest build of the
  template's module that it has loaded and vetted and that still declares the instance, translating
  the stored argument as #332 U4 does, and falls back to the creation build when none is newer.
  Until U4 is built, that is always the creation build. Each served view carries
  `implementation_package` and a `view_status`, so a client can see which build answered and a
  failing view does not fail the read. The participant caches a view per contract, interface and
  build, since it is a pure function of the three.

### I12. Testing support

`MockLedger` (behind `altcanton-contract`'s `testing` feature) dispatches interface exercises,
fetches, views and method calls natively, and `altcanton-execution/tests/mock_parity.rs` gains
interface scenarios run both ways, since a rule changed in the interpreter must change there too.

## 5. What does not change

The ledger model's rules: authorization, informees, projection, privacy, the view tree, locks,
the mediator. A contract still runs one template build. A contract id still commits to its
creation package (T3). Daml's interface choice guards (deprecated LF 1 features) are not adopted.

## 6. Stages

Each stage is one PR, `Part of #264` except the last.

1. **I-1, the model.** `interface` on `Exercise` and `Fetch`, the core hash and `CORE_DS`, the
   wire, the store projection, reinterpretation. No guest uses it yet; tests build the field by
   hand. Explorer: show `interface_name` on an exercise (surrealdb-explorer, one query branch, its
   own PR there).
2. **I-2, the language and the host.** `#[interface]`, interface choices, `#[implements]`,
   `guest!`'s two lists, `Iface`, the WIT imports and exports, I5's dispatch, the schema's
   interfaces and instances, the registry's instance check, `MockLedger`. An example: an `asset`
   interface module implemented by `token` and `iou`, and a `market` choice that settles any
   asset. Guest fixtures change, so this stage rebuilds them.
3. **I-3, upgrades and vetting.** `MissingImplementation`, the interface-module lineage rules, I8's
   vetting.
4. **I-4, clients and reads.** `Command::Exercise`'s interface, `InterfaceFilter` and
   `interface_views`, and the docs book's chapter on interfaces. `Closes #264`.

I-1 can start once this design is merged. I-2 touches `schema.rs`, `guest.rs` and the WIT, which
#332's later stages touch too. So I-2 starts only after #332's U4 and U5 have landed, and never
runs in the same shift as a #332 stage.

## 7. Tests the build must have

- An exercise by interface on two templates of two modules, run by a submitter and re-run by a
  confirmer, with the same tree.
- A contract whose template does not implement the interface is refused, before any interface
  code runs.
- Controllers that read `this.view()` are the exercise's actors; a body that calls an update
  method records the method's create as the exercise's consequence, authorized by the body's
  authority and nothing else.
- A template choice and an interface choice of one name on one contract stay distinct through
  submission, reinterpretation and the store.
- A dropped or altered `interface` field, or interface build, fails conformance (a sabotage row
  for each), and a recorded interface build of another module is refused.
- A view or pure method called from controllers cannot reach the ledger (`Mode::Pure` traps), and
  an update method called from `interface-controllers` is refused before it runs, even when the
  guest's own code claims it is pure.
- A handle number the host never issued, or one from an earlier transaction, traps.
- `fetch_interface` records a `Fetch` with the interface; `fetch_from_interface::<T>` answers
  `None` for another template.
- The upgrade rules of I9, each with a sabotage row, as #349's.
- A view whose informee's host has not vetted the interface build is rejected as
  `unvetted_package`, including for a `Fetch` by interface.
- Once #332's consent stages exist: an interface exercise on a contract with an external
  signatory and no `UpgradeConsent`, and on a template with `upgrades = "none"`, stays on the
  creation build exactly as a template exercise does.

## 8. Alternatives considered

- **Interfaces as plain Rust traits, compiled into each caller.** A trait shared by crates works
  only when the caller links the template's code, which is exactly what a caller of an unknown
  template cannot do. Rejected.
- **Interface choices implemented by each template.** Simpler to build: an interface would be a
  list of choice signatures, and the host would dispatch to the template's own body. It departs
  from Daml, where the body is written once and a template cannot change what the choice does,
  which is what makes an interface a guarantee to its callers. Not recommended; §9 Q1.
- **Instances in the interface's module** (Daml-LF's retroactive form). It lets an interface
  author adopt templates they do not own, but the surface language removed it, and it would make
  an interface module depend on template modules. Not recommended; §9 Q5.

## 9. Open questions

- **Q1. Where an interface choice's body lives.** (a) In the interface, written once, as Daml
  does; (b) in each template. **Decided 2026-12-08 by György: (a).**
- **Q2. Update methods.** (a) Methods may take the ledger and run with the calling body's
  authority, as Daml's `Update` methods do; (b) methods are pure only. **Decided 2026-12-08 by
  György: (a)**; it
  costs one mode check, and without it an interface choice cannot create the template it does not
  know (the `give_to` example).
- **Q3. How strict the interface-module rules are.** **Decided 2026-12-08 by György: (a), enforce.** (a) Enforce both documented rules: an
  interface module declares no template, and its builds never change an interface; (b) follow
  Canton's code at `3694e3f`: warn on both, refuse neither. **Recommended: (a)**, for type
  stability (I1): a changed view or method type would strand every template build compiled
  against the earlier one. Determinism does not depend on it, since I6 records the build that ran.
  This is a deliberate departure from Canton's code and from its documentation (which asks for
  an interface to be removed from later versions, not kept), keeping Canton's outcome; I1 gives
  the reason. Reconfirmed by György 2026-12-11 after that correction.
- **Q4. What fetch by interface returns.** (a) The interface value, with `fetch_view` as sugar,
  as Daml; (b) the view only; (c) the whole payload. **Recommended: (a).** (c) cannot work: the
  caller has no type for it.
- **Q5. Where instances may be written.** (a) Only in the template's component, as Daml's surface
  language; (b) also in the interface's. **Recommended: (a).**
- **Q6. `requires` in the first build.** (a) Yes, in I-2; (b) a later issue. **Recommended: (a)**;
  it is a compile-time check plus one load check.
- **Q7. The read API's interface filters and views.** (a) Stage I-4 of this issue; (b) a separate
  issue after it. **Recommended: (a)**, since #260's design already defers them here.
- **Q8. Which build computes a served interface view.** György left it to us on 2026-12-08.
  **Settled in I11, after Canton**: the newest loaded and vetted build that still implements the
  interface, upgraded from the stored argument, falling back to the creation build; the served
  view names the build and carries its own status.
- **Q9. What an interface value is in a guest.** (a) A host handle, as I3; (b) the template's code
  ref and payload, carried by the guest. **Decided 2026-12-08 by György: (a).** With (b), a guest could alter the
  payload, and, if it could build one itself, call into template builds that no node records,
  which the vetting check would then miss (I8). (a) costs a per-transaction table in the host.
- **Q10. Daml's two conversions we leave out.** `toInterface` on a guest-built template value and
  the unchecked `fromInterfaceContractId` (I2). **Recommended: leave both out.** The first follows
  from Q9 and has a native replacement; the second is the unchecked cast the reference warns
  about.

## 10. Acceptance criteria for #264

- A template in one module implements an interface declared in another, and a guest and a client
  exercise and fetch a contract through the interface without naming its template.
- The interface choice's controllers, observers and body are the interface's; the template
  supplies the view and the methods.
- `Exercise` and `Fetch` record the interface and the interface build that ran, the view hash
  binds them, and a confirmer re-runs an
  interface exercise to the same tree.
- A contract whose template lacks the instance is refused; an informee's host that has not vetted
  the interface build rejects the view.
- The upgrade check refuses a build that drops an instance, and, per Q3, an interface module that
  changes or declares templates.
- The read API filters by interface and serves interface views.
- The docs book describes interfaces as built.
