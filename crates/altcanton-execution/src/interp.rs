use crate::builder::PartialTx;
use crate::host::{fresh_store, refund, ComponentRegistry, Contract, HostState, Mode, StoreStart};
use crate::limits::Budget;
use crate::reader::{ContractReader, InMemoryContracts, Layered, ReadError};
use crate::wire::{check_agreement, parse_ref, payload_to_wit, to_wit, Claim};
use altcanton_model::transaction::{Action, InterfaceRef, Transaction};
use altcanton_model::fieldmap::FieldMap;
use altcanton_model::{CodeRef, ContractId, NonEmpty, PackageId, PartyId, Value};
use altcanton_validation::view::InputContract;
use anyhow::anyhow;
use altcanton_model::schema::{Schema, Ty, Version};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

pub const MAX_DEPTH: u32 = 100;

/// `Store` is the contract store failing under the interpreter. It is no verdict on the
/// transaction, so it must not become a rejection: §19's eighth point says a store
/// failure stops the node (safety report, finding 10).
#[derive(Debug)]
///
/// `Upgrade` is a contract that cannot run under the build chosen for it (the smart contract
/// upgrading design, U4 and U5): its argument does not translate, or the build gives it other
/// stakeholders or a failing precondition. Like an authorization failure it aborts the whole
/// transaction, and a confirmer reports it as `upgrade_validation`.
pub enum ExErr { Reject(String), Trap(anyhow::Error), NotFound(String), MissingModule(String), Store(String), Upgrade(String) }

// wasmtime 45 made `wasmtime::Error` a distinct type from `anyhow::Error` (no longer a type
// alias), so bindgen-generated call results (`wasmtime::Result<T>`) need an explicit conversion
// before they fit into `ExErr::Trap(anyhow::Error)`. The "anyhow" feature (on by default) provides
// `From<wasmtime::Error> for anyhow::Error`.
fn trap(e: wasmtime::Error) -> ExErr { ExErr::Trap(e.into()) }

fn deadline_passed(ctx: &InterpCtx) -> ExErr {
    let m = format!("the transaction ran past its {:?} deadline",
        crate::limits::TRANSACTION_DEADLINE);
    *ctx.store_failure.lock().expect("store failure lock poisoned") = Some(m.clone());
    ExErr::Store(m)
}

/// A store for one call. Past the fuel budget that is a trap, a deterministic fault.
/// Past the deadline it is `ExErr::Store`, because wall time is no verdict.
fn store_for(ctx: &InterpCtx, mode: Mode, actors: Vec<PartyId>) -> Result<wasmtime::Store<HostState>, ExErr> {
    fresh_store(ctx, mode, actors).map_err(|e| match e {
        StoreStart::Deadline => deadline_passed(ctx),
        StoreStart::Fuel(m) => ExErr::Trap(anyhow!(m)),
    })
}

/// Refunds a finished call's unspent fuel, then hands back its result. An epoch
/// interrupt is the deadline firing inside guest code, so it is reported the same way.
fn metered<T>(store: &wasmtime::Store<HostState>, r: wasmtime::Result<T>) -> Result<T, ExErr> {
    refund(store);
    r.map_err(|e| match e.downcast_ref::<wasmtime::Trap>() {
        Some(wasmtime::Trap::Interrupt) => deadline_passed(&store.data().ctx),
        _ => trap(e),
    })
}

/// The component of `package`. A participant without that build cannot run the
/// contract, which conformance reports as missing code rather than a verdict on it.
fn component<'a>(ctx: &'a InterpCtx, package: &PackageId, code_ref: &CodeRef)
    -> Result<&'a wasmtime::component::Component, ExErr>
{
    let c = ctx.registry.component(package)
        .ok_or_else(|| ExErr::MissingModule(format!("{} (package {package})", code_ref.module)))?;
    check_version(ctx, package, &code_ref.module)?;
    Ok(c)
}

/// U1: a build runs only at the version its vetting names. A package no vetting names, or a
/// context without vettings, is not checked here.
fn check_version(ctx: &InterpCtx, package: &PackageId, module: &str) -> Result<(), ExErr> {
    let Some(vetted) = ctx.versions.as_ref().and_then(|v| v.get(package)) else { return Ok(()) };
    let served = identity_of(&ctx.registry, *package).map_err(ExErr::Trap)?;
    if *vetted != served.version {
        return Err(ExErr::MissingModule(format!(
            "{module} (package {package} is version {}, and its vetting says {vetted})", served.version)));
    }
    Ok(())
}

/// The package a new contract of `code_ref` is created under (design C4(b)).
///
/// **With vettings, the topology decides**: the package its submitting participant vetted
/// most recently for the module, as of the request's sequence, so the submitter and every
/// recipient resolve the same create to the same build. The package must be loaded here,
/// and its own `module()` must name the module, so a vetting under the wrong module fails
/// as missing code rather than as an unknown template. **Without vettings**, the module's
/// configured component: Layer 2's tests and every caller with no domain.
fn package_for_create(ctx: &InterpCtx, code_ref: &CodeRef) -> Result<PackageId, ExErr> {
    let module = &code_ref.module;
    let Some(vetted) = &ctx.packages else {
        return match ctx.registry.packages_of(module) {
            [one] => Ok(*one),
            [] => Err(ExErr::MissingModule(module.clone())),
            several => Err(ExErr::MissingModule(format!(
                "{module} ({} builds are loaded and no vetting says which one creates)", several.len()))),
        };
    };
    let package = *vetted.get(module)
        .ok_or_else(|| ExErr::MissingModule(format!("{module} (the submitting participant vets no build of it)")))?;
    if ctx.registry.component(&package).is_none() {
        return Err(ExErr::MissingModule(format!("{module} (package {package})")));
    }
    let served = identity_of(&ctx.registry, package).map_err(ExErr::Trap)?;
    if &served.module != module {
        return Err(ExErr::MissingModule(format!("{module} (package {package} serves module {})", served.module)));
    }
    check_version(ctx, &package, module)?;
    Ok(package)
}

/// What a component says it is: its `module()`, its `version()` and its decoded `schema()`
/// (the smart contract upgrading design, U1 and U2).
#[derive(Clone, Debug)]
pub struct Identity {
    pub module: String,
    pub version: Version,
    pub schema: Arc<Schema>,
}

/// A component's [`Identity`], through its `module()`, `version()` and `schema()` exports. Read
/// once per package per process: every registry built calls this for every component it holds,
/// an upload's included (issue #315, R10), and the answer is a property of the bytes. A version that is not one, a
/// schema that does not decode, and a schema whose module or version differs from the exports'
/// are all refused.
pub fn identity_of(registry: &Arc<ComponentRegistry>, package: PackageId) -> anyhow::Result<Identity> {
    static KNOWN: std::sync::OnceLock<Mutex<std::collections::HashMap<PackageId, Identity>>> =
        std::sync::OnceLock::new();
    let known = KNOWN.get_or_init(Default::default);
    if let Some(i) = known.lock().expect("identity cache lock poisoned").get(&package) {
        return Ok(i.clone());
    }
    let builder = Arc::new(Mutex::new(PartialTx::new(Vec::new(), altcanton_model::Seed::ZERO)));
    let ctx = InterpCtx::new(registry.clone(), Arc::new(NoContracts), builder);
    let comp = registry.component(&package).expect("the caller loaded this package");
    // No ledger import runs and nothing awaits I/O, so a plain executor serves, inside a
    // runtime or outside one. One store serves all three calls: none of them writes state.
    let (module, version, schema) = pollster::block_on(async {
        let mut store = store_for(&ctx, Mode::Pure, vec![]).map_err(|e| anyhow!("{e:?}"))?;
        let b = Contract::instantiate_async(&mut store, comp, registry.linker()).await
            .map_err(anyhow::Error::from)?;
        let r = b.call_module(&mut store).await;
        let module = metered(&store, r).map_err(|e| anyhow!("calling module(): {e:?}"))?;
        let r = b.call_version(&mut store).await;
        let version = metered(&store, r).map_err(|e| anyhow!("calling version(): {e:?}"))?;
        let r = b.call_schema(&mut store).await;
        let schema = metered(&store, r).map_err(|e| anyhow!("calling schema(): {e:?}"))?;
        anyhow::Ok((module, version, schema))
    })?;
    let version = Version::parse(&version).map_err(|e| anyhow!("its version(): {e}"))?;
    let schema = altcanton_model::schema::decode(&schema).map_err(|e| anyhow!("its schema(): {e}"))?;
    if schema.module != module || schema.version != version {
        return Err(anyhow!("its schema() describes {} {}, but module() and version() say {module} {version}",
            schema.module, schema.version));
    }
    let identity = Identity { module, version, schema: Arc::new(schema) };
    known.lock().expect("identity cache lock poisoned").insert(package, identity.clone());
    Ok(identity)
}

/// One transaction's interpretation. It is `Send`, because a `fetch` awaits the store and the
/// runtime may move the task to another worker at that await. No lock is ever held across one:
/// every `builder()` guard ends with its statement.
#[derive(Clone)]
pub struct InterpCtx {
    pub registry: Arc<ComponentRegistry>,
    pub reader: Arc<dyn ContractReader>,
    pub builder: Arc<Mutex<PartialTx>>,
    /// The package each module's new contracts are created under, from the
    /// submitting participant's vettings. `None` uses the registry's configuration.
    pub packages: Option<Arc<BTreeMap<String, PackageId>>>,
    /// The version each vetted package is vetted at (the smart contract upgrading design, U1).
    /// Every package that runs, for a create, an exercise or a fetch, is refused when its own
    /// `version()` differs. `None` checks nothing.
    pub versions: Option<Arc<BTreeMap<PackageId, Version>>>,
    pub depth: Arc<AtomicU32>,
    /// What the whole transaction may still spend, shared by every store it starts.
    pub budget: Arc<Budget>,
    /// Set when the contract store fails under any call of this transaction. The
    /// failure reaches the guest as a trap and comes back up as one, so this is what
    /// lets the top level report it as `ExErr::Store` rather than a contract trap.
    pub store_failure: Arc<Mutex<Option<String>>>,
    /// The transaction's ledger time, in microseconds since the epoch (the ledger time
    /// design, L2). `None` when the caller gave none, and then a guest that asks traps.
    pub ledger_time: Option<i64>,
    /// Set by the first authorization failure under any call of this transaction. Speedy's
    /// `FailedAuthorization` is an interpreter error, not a Daml exception, so no body can
    /// recover from it. The host traps on it, and the top level reports this message as
    /// `ExErr::Reject` whatever the guest made of the trap.
    pub auth_failure: Arc<Mutex<Option<String>>>,
    /// The build each module's existing contracts run under, when it is not their creation
    /// build (the smart contract upgrading design, U4). `None`, or a module absent from it,
    /// runs every contract under the build it was created under.
    pub targets: Option<Arc<BTreeMap<String, PackageId>>>,
    /// Each contract's argument, translated to a target build and checked there (U4, U5), so a
    /// contract the transaction reaches twice is checked once. One per transaction at the
    /// submitter, and one per envelope at a confirmer, shared by its cores as `core_budget` is,
    /// so a confirmer never spends more fuel on the checks than the submitter did.
    pub upgraded: Arc<Mutex<BTreeMap<(ContractId, PackageId), FieldMap>>>,
    /// Set by the first upgrade failure under any call of this transaction. Like
    /// `auth_failure`, it is what the top level reports, as `ExErr::Upgrade`, whatever the
    /// guest made of the trap.
    pub upgrade_failure: Arc<Mutex<Option<String>>>,
    /// The transaction's interface handles (#264, I3): each names a contract reached through an
    /// interface, the template build that runs it, and the interface build. A guest holds only
    /// the number, and a store may use only the numbers handed to it.
    pub handles: Arc<Mutex<Vec<HandleEntry>>>,
}

/// One interface handle (#264, I3).
#[derive(Clone, Debug)]
pub struct HandleEntry {
    pub target: ContractId,
    /// The contract's template.
    pub code_ref: CodeRef,
    /// The template build its view and methods run in: the build the exercise or fetch that made
    /// the handle runs the contract under.
    pub package: PackageId,
    /// The contract's argument, in that build's shape.
    pub arguments: FieldMap,
    pub iface: CodeRef,
    /// The interface module's build, whose schema says which methods are updates.
    pub iface_package: PackageId,
}

impl InterpCtx {
    /// A context for one transaction, with a fresh budget.
    pub fn new(registry: Arc<ComponentRegistry>, reader: Arc<dyn ContractReader>,
        builder: Arc<Mutex<PartialTx>>) -> Self
    {
        Self::with_budget(registry, reader, builder, Arc::new(Budget::new()))
    }

    /// A context drawing on a budget shared with other contexts.
    pub fn with_budget(registry: Arc<ComponentRegistry>, reader: Arc<dyn ContractReader>,
        builder: Arc<Mutex<PartialTx>>, budget: Arc<Budget>) -> Self
    {
        Self { registry, reader, builder, packages: None, versions: None, depth: Arc::new(AtomicU32::new(0)),
            budget, store_failure: Arc::default(), ledger_time: None, auth_failure: Arc::default(),
            targets: None, upgraded: Arc::default(), upgrade_failure: Arc::default(), handles: Arc::default() }
    }

    /// Enters `e` in the handle table and answers its number.
    pub fn new_handle(&self, e: HandleEntry) -> u32 {
        let mut t = self.handles.lock().expect("handle table lock poisoned");
        t.push(e);
        (t.len() - 1) as u32
    }

    /// The entry handle `h` names.
    pub fn handle(&self, h: u32) -> Option<HandleEntry> {
        self.handles.lock().expect("handle table lock poisoned").get(h as usize).cloned()
    }

    /// `r`, or `ExErr::Store` when the store failed anywhere under it, or else `ExErr::Upgrade`
    /// when a contract could not run under its target build, or else `ExErr::Reject` when an
    /// authorization check failed anywhere under it.
    fn surface_store_failure<T>(&self, r: Result<T, ExErr>) -> Result<T, ExErr> {
        if let Some(m) = self.store_failure.lock().expect("store failure lock poisoned").take() {
            return Err(ExErr::Store(m));
        }
        if let Some(m) = self.upgrade_failure.lock().expect("upgrade failure lock poisoned").take() {
            return Err(ExErr::Upgrade(m));
        }
        match self.auth_failure.lock().expect("auth failure lock poisoned").take() {
            Some(m) => Err(ExErr::Reject(m)),
            None => r,
        }
    }

    /// Records an authorization failure, the first one only, and returns it as a rejection.
    fn unauthorized(&self, m: String) -> ExErr {
        self.auth_failure.lock().expect("auth failure lock poisoned").get_or_insert_with(|| m.clone());
        ExErr::Reject(m)
    }

    /// Records an upgrade failure, the first one only, and returns it.
    fn upgrade_failed(&self, m: String) -> ExErr {
        self.upgrade_failure.lock().expect("upgrade failure lock poisoned").get_or_insert_with(|| m.clone());
        ExErr::Upgrade(m)
    }

    /// Whether an authorization check has failed under this transaction.
    pub fn is_unauthorized(&self) -> bool {
        self.auth_failure.lock().expect("auth failure lock poisoned").is_some()
    }

    fn count_node(&self) -> Result<(), ExErr> {
        self.budget.count_node().map_err(|m| ExErr::Trap(anyhow!(m)))
    }

    /// The builder, locked. A poisoned lock means an earlier panic left the builder half-written,
    /// and nothing built from it can be trusted, so it panics too.
    pub fn builder(&self) -> MutexGuard<'_, PartialTx> { self.builder.lock().expect("builder lock poisoned") }
}

#[derive(Clone, Copy, Debug)]
pub enum PartyExport { Signatories, Observers, Controllers, ChoiceObservers }

/// A host payload for an export call. Every value has a WIT form, so this cannot fail.
fn out(code_ref: &CodeRef, choice: Option<&str>, fm: &FieldMap)
    -> Result<crate::host::ledger::Payload, ExErr>
{
    Ok(payload_to_wit(code_ref, choice, fm))
}

pub async fn party_list_export(ctx: &InterpCtx, package: &PackageId, code_ref: &CodeRef, which: PartyExport,
    contract_arg: &FieldMap, choice: &str, choice_arg: &FieldMap) -> Result<Vec<PartyId>, ExErr> {
    let comp = component(ctx, package, code_ref)?;
    let code = to_wit(code_ref);
    let ca = out(code_ref, None, contract_arg)?;
    let mut store = store_for(ctx, Mode::Pure, vec![])?;
    let b = Contract::instantiate_async(&mut store, comp, ctx.registry.linker()).await.map_err(trap)?;
    // The choice payload is built only for the two exports that take one. `do_create`
    // calls the other two with no choice at all, and building a payload claiming
    // `choice: Some("")` for them would put a value on the wire that means nothing.
    let raw = match which {
        PartyExport::Signatories => b.call_signatories(&mut store, &code, &ca).await,
        PartyExport::Observers => b.call_observers(&mut store, &code, &ca).await,
        PartyExport::Controllers => {
            let a = out(code_ref, Some(choice), choice_arg)?;
            b.call_controllers(&mut store, &code, &ca, choice, &a).await
        }
        PartyExport::ChoiceObservers => {
            let a = out(code_ref, Some(choice), choice_arg)?;
            b.call_choice_observers(&mut store, &code, &ca, choice, &a).await
        }
    };
    let raw = metered(&store, raw)?;
    // A guest that cannot answer names its own fault. That is a deterministic
    // contract logic error, like a failed precondition, so it rejects rather
    // than trapping.
    //
    // Only `Controllers` and `Signatories` reach this on a real guest, and
    // `Signatories` only through a hand-written table (`probes#Refuses`). The
    // other two are structurally unreachable, because each is preceded by an
    // export that shares its dispatch key and its bytes: `Observers` follows
    // `precond` and `Signatories` in `do_create`, and `ChoiceObservers` follows
    // `Controllers` on the identical triple in `run_exercise`. A derived table
    // answers all of them or none, so the earlier call fails first. Do not read
    // the absence of a test for those two wordings as an oversight.
    let raw = raw.map_err(|msg| ExErr::Reject(format!("{which:?} on {code_ref} failed: {msg}")))?;
    Ok(party_set(raw))
}

/// A guest's party list as the set it stands for: sorted, each party once (#382). Daml reads
/// every one of these four lists into a set (Canton's `SBuiltinFun.extractParties`, which
/// builds a `TreeSet`, read 2026-12-09), so `[alice, alice]` is the one stakeholder `alice`.
/// Kept as a list, a repeat reached the contract id while the store, which writes one edge per
/// party, gave every later reader `[alice]`, and no copy read back recomputed the id.
///
/// One departure stays, deliberately outside #382: a party that is both a signatory and an
/// observer is kept in both lists, and the id hashes both. Canton's `UnicumGenerator` hashes
/// the observers as `stakeholders -- signatories` instead. It round-trips here, because the
/// store keeps the two edge tables apart, and changing it would move ids.
pub(crate) fn party_set(raw: Vec<String>) -> Vec<PartyId> {
    let mut parties: Vec<PartyId> = raw.into_iter().map(PartyId).collect();
    parties.sort();
    parties.dedup();
    parties
}

/// `party_list_export` for a set that must not be empty. Signatories and
/// controllers are required authorizers; observers and choice observers are
/// not, so they keep using `party_list_export` directly.
///
/// An empty answer is a contract logic error: deterministic, reproducible, and
/// the author's to fix. So it rejects, like a failed precondition, rather than
/// trapping the guest.
pub async fn required_parties(ctx: &InterpCtx, package: &PackageId, code_ref: &CodeRef, which: PartyExport,
    contract_arg: &FieldMap, choice: &str, choice_arg: &FieldMap) -> Result<NonEmpty<PartyId>, ExErr> {
    let parties = party_list_export(ctx, package, code_ref, which, contract_arg, choice, choice_arg).await?;
    NonEmpty::new(parties).map_err(|_| {
        ExErr::Reject(format!("{which:?} on {code_ref} returned no parties"))
    })
}

pub async fn consuming_of(ctx: &InterpCtx, package: &PackageId, code_ref: &CodeRef, choice: &str) -> Result<bool, ExErr> {
    let comp = component(ctx, package, code_ref)?;
    let mut store = store_for(ctx, Mode::Pure, vec![])?;
    let b = Contract::instantiate_async(&mut store, comp, ctx.registry.linker()).await.map_err(trap)?;
    let r = b.call_consuming(&mut store, &to_wit(code_ref), choice).await;
    metered(&store, r)?
        .map_err(|msg| ExErr::Reject(format!("Consuming on {code_ref} failed: {msg}")))
}

pub async fn precond(ctx: &InterpCtx, package: &PackageId, code_ref: &CodeRef, contract_arg: &FieldMap) -> Result<(), ExErr> {
    let comp = component(ctx, package, code_ref)?;
    let ca = out(code_ref, None, contract_arg)?;
    let mut store = store_for(ctx, Mode::Pure, vec![])?;
    let b = Contract::instantiate_async(&mut store, comp, ctx.registry.linker()).await.map_err(trap)?;
    let r = b.call_precond(&mut store, &to_wit(code_ref), &ca).await;
    match metered(&store, r)? {
        Ok(()) => Ok(()),
        Err(msg) => Err(ExErr::Reject(format!("Precondition on {code_ref} failed: {msg}"))),
    }
}

/// The template's agreement text for `contract_arg`, or `None` when it declares none.
///
/// Pure, like `precond`: the store is `Mode::Pure`, so a ledger effect traps. A body that fails
/// is the author's deterministic fault and rejects, worded like a failed precondition.
pub async fn agreement(ctx: &InterpCtx, package: &PackageId, code_ref: &CodeRef, contract_arg: &FieldMap)
    -> Result<Option<String>, ExErr>
{
    let comp = component(ctx, package, code_ref)?;
    let ca = out(code_ref, None, contract_arg)?;
    let mut store = store_for(ctx, Mode::Pure, vec![])?;
    let b = Contract::instantiate_async(&mut store, comp, ctx.registry.linker()).await.map_err(trap)?;
    let r = b.call_agreement(&mut store, &to_wit(code_ref), &ca).await;
    metered(&store, r)?
        .map_err(|msg| ExErr::Reject(format!("Agreement on {code_ref} failed: {msg}")))
}

struct Resolved { target: ContractId, package: PackageId, code_ref: CodeRef, arguments: FieldMap,
    signatories: Vec<PartyId>, observers: Vec<PartyId> }

async fn resolve(ctx: &InterpCtx, cid: &str) -> Result<Resolved, ExErr> {
    let target = parse_ref(cid);
    // First try the in-tx table (a contract created earlier in this transaction),
    // then fall back to the committed store via the reader.
    let in_tx = {
        let b = ctx.builder();
        b.local(&target).map(|lc| Resolved { target: target.clone(), package: lc.package, code_ref: lc.code_ref.clone(),
            arguments: lc.arguments.clone(), signatories: lc.signatories.clone(), observers: lc.observers.clone() })
    };
    if let Some(r) = in_tx {
        return Ok(r);
    }
    match ctx.reader.resolve(&target).await {
        Ok(rc) => Ok(Resolved { target, package: rc.package, code_ref: rc.code_ref, arguments: rc.arguments,
            signatories: rc.signatories, observers: rc.observers }),
        Err(ReadError::NotFound) => Err(ExErr::NotFound(format!("contract {cid} not found"))),
        // A trap here, because a guest that called `fetch` or `exercise` gets no
        // other way out. The flag is what the top level reports instead.
        Err(ReadError::Backend(e)) => {
            *ctx.store_failure.lock().expect("store failure lock poisoned") = Some(e.clone());
            Err(ExErr::Trap(anyhow!("reader backend: {e}")))
        }
    }
}

/// The parties of `required` that `authorizers` lacks, or `None` when it holds them all.
fn missing(required: &[PartyId], authorizers: &[PartyId]) -> Option<Vec<PartyId>> {
    let m: Vec<PartyId> = required.iter().filter(|p| !authorizers.contains(p)).cloned().collect();
    (!m.is_empty()).then_some(m)
}

fn names(parties: &[PartyId]) -> String {
    parties.iter().map(|p| p.0.as_str()).collect::<Vec<_>>().join(", ")
}

/// `authorizers` is the context the create runs in: the submitters at the root, a
/// body's target signatories and actors below it (design A1). The check follows the
/// precondition and the party exports, as Canton's `insertCreate` follows Speedy's
/// evaluation of them, and comes before the create is recorded.
///
/// `caller` is the build whose body made the create, `None` for a client command. Its argument is
/// in the caller's view of the template, and is translated to the creating build's first (#366).
pub async fn do_create(ctx: &InterpCtx, caller: Option<PackageId>, authorizers: &[PartyId], code_ref: &CodeRef,
    args: FieldMap) -> Result<ContractId, ExErr>
{
    ctx.count_node()?;
    let empty = FieldMap::default();
    let package = package_for_create(ctx, code_ref)?;
    let args = cross_args(ctx, caller, package, code_ref, args, Way::In)?;
    precond(ctx, &package, code_ref, &args).await?;
    // Evaluated and dropped. The text is a pure function of the argument, so nothing records
    // it, and a reader recomputes it with `Interpreter::agreement`. Running it here is what
    // makes a failing agreement reject the create, as Daml's create does, rather than surface
    // later on a contract already committed. It follows `precond` in Daml's order, so an
    // unknown template still reports itself as a failed precondition.
    agreement(ctx, &package, code_ref, &args).await?;
    let sigs = required_parties(ctx, &package, code_ref, PartyExport::Signatories, &args, "", &empty).await?;
    let obs = party_list_export(ctx, &package, code_ref, PartyExport::Observers, &args, "", &empty).await?;
    if let Some(m) = missing(&sigs, authorizers) {
        return Err(ctx.unauthorized(format!(
            "Create of {code_ref} is not authorized: its signatories need the authority of {}, which this context lacks",
            names(&m))));
    }
    Ok(ctx.builder().record_create(package, code_ref.clone(), args, sigs, obs))
}

/// The fetched contract's own code ref travels with its arguments, because the guest
/// now receives a payload that names the template it is decoding.
///
/// The actors are the context's authorizers that are stakeholders of the target, and
/// there must be one: Canton's `insertFetch` and `authorizeFetch` (design A2).
///
/// `caller` is the build whose body fetched, `None` for a client command. The payload reaches it
/// in its view of the template, translated from the build the contract runs under (#366).
pub async fn do_fetch(ctx: &InterpCtx, caller: Option<PackageId>, authorizers: &[PartyId], cid: &str)
    -> Result<(CodeRef, FieldMap), ExErr>
{
    ctx.count_node()?;
    let r = resolve(ctx, cid).await?;
    // Before the authorization check, as Canton imports the contract before `insertFetch`.
    let (package, arguments) = under_target(ctx, &r).await?;
    let actors = fetch_actors(authorizers, &r.signatories, &r.observers);
    let actors = NonEmpty::new(actors).map_err(|_| ctx.unauthorized(format!(
        "Fetch of {cid} is not authorized: none of {} is a stakeholder of it",
        names(authorizers))))?;
    // After the authorization check, so a party that may not see the contract learns nothing of
    // its shape; before the fetch is recorded, so a payload that cannot cross aborts here.
    let arguments = cross_args(ctx, caller, package, &r.code_ref, arguments, Way::Out)?;
    ctx.builder().record_fetch(r.target, actors);
    Ok((r.code_ref, arguments))
}

/// The build `r` runs under, and its argument in that build's shape (the smart contract
/// upgrading design, U4 and U5). Without a target for its module, or when the target is its
/// creation build, that is the creation build and the stored argument, as before U4.
///
/// Otherwise the argument is translated from the creation build's schema to the target's (U4),
/// and the target recomputes the contract's precondition, signatories and observers (U5):
/// Canton's `checkContractUpgradable`, without keys. Any failure is `ExErr::Upgrade`, which
/// aborts the transaction. The contract id was authenticated against the creation build and
/// the stored argument before this runs (T3), so the translation never touches what the id
/// commits to: a deliberate departure from Canton, whose typed-normal-form hash authenticates
/// after the translation. Both builds must be loaded; a missing one is `MissingModule`.
async fn under_target(ctx: &InterpCtx, r: &Resolved) -> Result<(PackageId, FieldMap), ExErr> {
    let Some(target) = ctx.targets.as_ref().and_then(|t| t.get(&r.code_ref.module)).copied() else {
        return Ok((r.package, r.arguments.clone()));
    };
    if target == r.package {
        return Ok((r.package, r.arguments.clone()));
    }
    let key = (r.target.clone(), target);
    if let Some(a) = ctx.upgraded.lock().expect("upgrade cache lock poisoned").get(&key) {
        return Ok((target, a.clone()));
    }
    let module = &r.code_ref.module;
    for p in [r.package, target] {
        if ctx.registry.component(&p).is_none() {
            return Err(ExErr::MissingModule(format!("{module} (package {p})")));
        }
    }
    let from = identity_of(&ctx.registry, r.package).map_err(ExErr::Trap)?;
    let to = identity_of(&ctx.registry, target).map_err(ExErr::Trap)?;
    if &to.module != module {
        return Err(ExErr::MissingModule(format!("{module} (package {target} serves module {})", to.module)));
    }
    let fail = |m: String| ctx.upgrade_failed(format!(
        "Contract {} of {} cannot run under {module} {} (package {target}): {m}", r.target.0, r.code_ref, to.version));
    let args = crate::upgrade::translate(&r.arguments, &r.code_ref.name, &from.schema, &to.schema).map_err(fail)?;
    // Appended `None`s can take a value past a payload's size limits, and the guest gets it next.
    altcanton_model::value::validate(&args.0).map_err(|e| fail(format!("the translated argument: {e}")))?;
    // A guest's refusal is the verdict here; a trap or a store failure stays what it is. Canton
    // reports any failure while it evaluates the target's metadata as a failed upgrade; a trap
    // here stays a trap, a named departure, because fuel exhaustion is a trap too and must not
    // read as a verdict on the contract.
    let verdict = |e: ExErr| match e { ExErr::Reject(m) => fail(m), e => e };
    precond(ctx, &target, &r.code_ref, &args).await.map_err(verdict)?;
    let empty = FieldMap::default();
    let sigs = party_list_export(ctx, &target, &r.code_ref, PartyExport::Signatories, &args, "", &empty).await
        .map_err(verdict)?;
    let obs = party_list_export(ctx, &target, &r.code_ref, PartyExport::Observers, &args, "", &empty).await
        .map_err(verdict)?;
    crate::upgrade::same_stakeholders(&r.signatories, &r.observers, &sigs, &obs).map_err(fail)?;
    ctx.upgraded.lock().expect("upgrade cache lock poisoned").insert(key, args.clone());
    Ok((target, args))
}

/// Which way a payload crosses between a calling body's build and the build that runs the call
/// (#366): in, from the caller's view to the running build, for a create's argument and a nested
/// exercise's choice argument; out, back, for a fetched payload and a choice's result.
#[derive(Clone, Copy, PartialEq)]
enum Way { In, Out }

/// The two sides of a payload that crosses from `caller`, the build whose body made the call, to
/// `running`, the build that runs it (the smart contract upgrading design, U4: "from the caller's
/// view of `token`'s types, which U2's schema records, to the running build's, and back"), or
/// `None` when the payload crosses as it is.
///
/// It crosses as it is when no body made the call, when one build is both sides, and when the
/// caller was compiled against the running build's version of its module: a caller of the same
/// module at the same version, or one whose schema records the module at that version. Two builds
/// of one module at one version have equal schemas (U3's lineage rule), so their types agree. The
/// caller's view is its schema's types alone, never another loaded build's, so every confirmer
/// translates the same way whatever else it has loaded. A caller whose schema records nothing of
/// the module (a dependency used only from a body, #350) has no view, and each named type the
/// translation reaches is then refused, naming it. That holds with one build loaded too: such a
/// caller cannot say which version it was compiled against, where a Daml package links its
/// dependencies statically.
///
/// **A client command is not translated**, a departure from Canton, whose command preprocessing
/// accepts a record without trailing optional fields under upgrading: its arguments must be in
/// the running build's shape, which U6 will let a client name. **Interface calls are not
/// translated either** (`exercise-interface`, `interface-view`, `call-method`): their types are
/// the interface module's, which no later build may change (#264, `TriedToUpgradeIface`), so
/// every view of them agrees.
fn crossing(ctx: &InterpCtx, caller: Option<PackageId>, running: PackageId)
    -> Result<Option<(Identity, Identity)>, ExErr>
{
    let Some(caller) = caller.filter(|c| *c != running) else { return Ok(None) };
    let c = identity_of(&ctx.registry, caller).map_err(ExErr::Trap)?;
    let r = identity_of(&ctx.registry, running).map_err(ExErr::Trap)?;
    let view = if c.module == r.module { Some(c.version.clone()) } else { c.schema.dependencies().remove(&r.module) };
    Ok((view.as_ref() != Some(&r.version)).then_some((c, r)))
}

/// How a message names the caller's side of a crossing.
fn view_label(c: &Identity, r: &Identity) -> String {
    if c.module == r.module { format!("{} {}", c.module, c.version) }
    else { format!("{} {}'s view of {}", c.module, c.version, r.module) }
}

/// `v`, of type `ty` as the running build `r` declares it, translated between `c`'s view and `r`
/// in direction `way` (#366). A value that cannot cross aborts the transaction as
/// `ExErr::Upgrade`, which a confirmer reports as `upgrade_validation`, as a contract's own
/// argument that cannot run under its target does.
fn cross_value(ctx: &InterpCtx, c: &Identity, r: &Identity, ty: &Ty, v: &Value, way: Way, what: &str)
    -> Result<Value, ExErr>
{
    let caller = crate::upgrade::Side { schema: &c.schema, label: view_label(c, r) };
    let running = crate::upgrade::Side { schema: &r.schema, label: format!("{} {}", r.module, r.version) };
    let (from_label, to_label) = match way {
        Way::In => (caller.label.clone(), running.label.clone()),
        Way::Out => (running.label.clone(), caller.label.clone()),
    };
    let fail = |m: String| ctx.upgrade_failed(format!("{what} cannot cross from {from_label} to {to_label}: {m}"));
    let out = match way {
        Way::In => crate::upgrade::translate_value(v, ty, caller, running),
        Way::Out => crate::upgrade::translate_value(v, ty, running, caller),
    }.map_err(fail)?;
    // Appended `None`s can take a value past a payload's size limits, and a guest gets it next.
    altcanton_model::value::validate_value(&out).map_err(|e| fail(format!("the translated value: {e}")))?;
    Ok(out)
}

/// A contract argument of `code_ref`, crossed between `caller` and `running` (#366).
fn cross_args(ctx: &InterpCtx, caller: Option<PackageId>, running: PackageId, code_ref: &CodeRef, args: FieldMap,
    way: Way) -> Result<FieldMap, ExErr>
{
    let Some((c, r)) = crossing(ctx, caller, running)? else { return Ok(args) };
    let Some(ty) = r.schema.templates.get(&code_ref.name).cloned() else {
        // The running build has no such template, and its own exports refuse the code ref as
        // they did before #366: there is nothing to translate to.
        return Ok(args);
    };
    if way == Way::Out && c.module != r.module && !c.schema.dependencies().contains_key(&r.module) {
        // A fetch by a caller whose schema records nothing of the contract's module: it cannot
        // decode the payload but through a dependency its schema does not record (#350), and it
        // may never try, as `fetch_from_interface` fetches first and compares the template after
        // (`market`'s `Appraise` on an IOU). So the payload goes in the running build's shape,
        // which a strict decoder of another shape refuses as a guest error, not as
        // `upgrade_validation`. A departure from Canton, whose `fetchFromInterface` knows the
        // expected template before it imports the contract, and from #366's rule that a call
        // with no view is refused. A caller that records the module at another version, and not
        // this template, is refused as an exercise or a create is.
        return Ok(args);
    }
    let what = match way { Way::In => format!("The argument of a create of {code_ref}"),
        Way::Out => format!("The argument of fetched {code_ref}") };
    match cross_value(ctx, &c, &r, &ty, &Value::Record(args.0), way, &what)? {
        Value::Record(fields) => Ok(FieldMap(fields)),
        _ => Err(ctx.upgrade_failed(format!("{what}: the translated value is not a record"))),
    }
}

/// The authorizers that are stakeholders of a contract with these signatories and
/// observers, sorted and without repeats, so every participant records one order.
pub fn fetch_actors(authorizers: &[PartyId], signatories: &[PartyId], observers: &[PartyId]) -> Vec<PartyId> {
    let mut a: Vec<PartyId> = authorizers.iter()
        .filter(|p| signatories.contains(p) || observers.contains(p)).cloned().collect();
    a.sort();
    a.dedup();
    a
}

/// `claim` is what the caller said the target is. A client command carries the
/// choice's template, from `exercise_args`; a guest's nested exercise carries a
/// payload naming both the template and the choice. The host resolves the target
/// independently, so the comparison has two real sources. That is what closes #40.
///
/// `caller` is the build whose body exercised, `None` for a client command. The choice argument
/// is in the caller's view of the choice's types and the body gets it in the running build's; the
/// result goes back the other way (#366). The exercise records both in the running build's shape,
/// the one its body saw and made.
#[allow(clippy::too_many_arguments)]
pub async fn run_exercise(ctx: &InterpCtx, caller: Option<PackageId>, authorizers: &[PartyId], cid: &str, claim: &Claim,
    choice: &str, arg: FieldMap) -> Result<Value, ExErr>
{
    let d = ctx.depth.load(Ordering::Relaxed);
    if d >= MAX_DEPTH { return Err(ExErr::Trap(anyhow!("max exercise depth {MAX_DEPTH} exceeded"))); }
    ctx.count_node()?;
    ctx.depth.store(d + 1, Ordering::Relaxed);
    // Boxed: a nested exercise reaches this function again through the guest's `exercise` import,
    // so its future would otherwise contain itself.
    let out: Result<Value, ExErr> = Box::pin(async {
        let r = resolve(ctx, cid).await?;
        let code_ref = r.code_ref.clone();
        // Before any wasm call, so a wrong-target command never reaches contract code.
        check_agreement(&code_ref, claim.code_ref.as_ref(), choice, claim.choice.as_deref())
            .map_err(ExErr::Reject)?;
        // An existing contract runs the build it was created under, never whatever the
        // module's newest component is (design C4: no contract changes code under its holders),
        // unless a target build is set for its module, which it is translated to and checked
        // against first (U4, U5).
        let (package, contract_args) = under_target(ctx, &r).await?;
        // The choice's signature in the running build. A choice it lacks is refused by its own
        // `consuming` export below, as before #366, so there is nothing to translate.
        let crossing = match crossing(ctx, caller, package)? {
            Some((c, r)) => r.schema.choices.get(&(code_ref.name.clone(), choice.to_string()))
                .cloned().map(|sig| (c, r, sig)),
            None => None,
        };
        let arg = match &crossing {
            Some((c, r, sig)) => {
                let what = format!("The argument of choice {choice} on {code_ref}");
                match cross_value(ctx, c, r, &sig.arg, &Value::Record(arg.0), Way::In, &what)? {
                    Value::Record(fields) => FieldMap(fields),
                    _ => return Err(ctx.upgrade_failed(format!("{what}: the translated value is not a record"))),
                }
            }
            None => arg,
        };
        let consuming = consuming_of(ctx, &package, &code_ref, choice).await?;
        let actors = required_parties(ctx, &package, &code_ref, PartyExport::Controllers, &contract_args, choice, &arg).await?;
        let cobs = party_list_export(ctx, &package, &code_ref, PartyExport::ChoiceObservers, &contract_args, choice, &arg).await?;
        // Before the body, as Canton's `beginExercises` checks before Speedy runs it, so
        // a party without the authority never sees what the body would say (design A1).
        if let Some(m) = missing(&actors, authorizers) {
            return Err(ctx.unauthorized(format!(
                "Exercise of {choice} on {code_ref} is not authorized: its controllers need the authority of {}, which this context lacks",
                names(&m))));
        }
        // The body's own context: the target's signatories and this exercise's actors,
        // and nothing inherited from above (one-level authorization, #214). The same
        // function names an exercise's confirmers, which check 6's gap rule relies on.
        let body_auth = altcanton_validation::projection::exercise_authority(&r.signatories, &actors);
        // Re-entrancy discipline: push a per-body frame, run the guest with NO builder borrow held
        // (the guest may re-enter create/fetch/exercise, each of which borrows the builder), then
        // pop the frame and record this exercise once the body has fully returned.
        ctx.builder().push_frame();
        let body = run_choice_body(ctx, &package, &code_ref, &r.target, &contract_args, choice, &arg, body_auth).await;
        let (consequences, derived_at) = ctx.builder().pop_frame();
        let result = body?;
        {
            let mut b = ctx.builder();
            b.record_exercise(r.target, choice.to_string(), actors, cobs, arg, consuming, consequences, derived_at);
            b.record_result(result.clone());
        }
        match &crossing {
            Some((c, r, sig)) => cross_value(ctx, c, r, &sig.result, &result, Way::Out,
                &format!("The result of choice {choice} on {code_ref}")),
            None => Ok(result),
        }
    }).await;
    ctx.depth.store(d, Ordering::Relaxed);
    out
}

/// The build of interface module `iface.module` an action through `iface` runs (#264, I1 and I6):
/// `recorded`, the build a recorded action names, when a confirmer re-runs it, else the build its
/// submitting participant vetted most recently, resolved as a create's build is. Either must
/// declare the interface.
fn interface_package(ctx: &InterpCtx, iface: &CodeRef, recorded: Option<PackageId>) -> Result<PackageId, ExErr> {
    let package = match recorded {
        Some(p) => {
            if ctx.registry.component(&p).is_none() {
                return Err(ExErr::MissingModule(format!("{} (package {p})", iface.module)));
            }
            let served = identity_of(&ctx.registry, p).map_err(ExErr::Trap)?;
            // The design's I6: a recorded interface build of another module is refused.
            if served.module != iface.module {
                return Err(ExErr::Reject(format!(
                    "the action through interface {iface} records package {p}, which serves module {}",
                    served.module)));
            }
            check_version(ctx, &p, &iface.module)?;
            // #432: with vettings, the recorded build is the one the sender's vettings resolve
            // to, as a create's is. Without this a submitter could make a confirmer run any build
            // of the interface module it has loaded, vetted or not.
            if ctx.packages.is_some() {
                let resolved = package_for_create(ctx, iface)?;
                if resolved != p {
                    return Err(ExErr::Reject(format!(
                        "the action through interface {iface} records package {p}, and the submitting \
                         participant's vettings resolve the module to {resolved}")));
                }
            }
            p
        }
        None => package_for_create(ctx, iface)?,
    };
    let identity = identity_of(&ctx.registry, package).map_err(ExErr::Trap)?;
    if !identity.schema.interfaces.contains_key(&iface.name) {
        return Err(ExErr::Reject(format!(
            "module {} (package {package}) declares no interface {}", iface.module, iface.name)));
    }
    Ok(package)
}

/// The contract `cid`, the build it runs under, and its argument in that build's shape, refused
/// unless that build declares an instance of `iface`: Daml's `ContractDoesNotImplementInterface`
/// (#264, I5 step 2). It runs before any interface code.
async fn reach_by_interface(ctx: &InterpCtx, cid: &str, iface: &CodeRef)
    -> Result<(Resolved, PackageId, FieldMap), ExErr>
{
    let r = resolve(ctx, cid).await?;
    implementing(ctx, r, cid, iface).await
}

/// `reach_by_interface` for a contract already resolved.
async fn implementing(ctx: &InterpCtx, r: Resolved, cid: &str, iface: &CodeRef)
    -> Result<(Resolved, PackageId, FieldMap), ExErr>
{
    let (package, arguments) = under_target(ctx, &r).await?;
    if ctx.registry.component(&package).is_none() {
        return Err(ExErr::MissingModule(format!("{} (package {package})", r.code_ref.module)));
    }
    let identity = identity_of(&ctx.registry, package).map_err(ExErr::Trap)?;
    if identity.schema.instance(&r.code_ref.name, &iface.module, &iface.name).is_none() {
        return Err(ExErr::Reject(format!(
            "contract {cid} is a {}, which does not implement interface {}:{}",
            r.code_ref, iface.module, iface.name)));
    }
    Ok((r, package, arguments))
}

/// A store for an interface export, allowed to use handle `h`, which its guest knows as 0.
fn store_with_handle(ctx: &InterpCtx, mode: Mode, authorizers: Vec<PartyId>, h: u32)
    -> Result<wasmtime::Store<HostState>, ExErr>
{
    let mut store = store_for(ctx, mode, authorizers)?;
    store.data_mut().handles.push(h);
    Ok(store)
}

fn record_value(arg: &FieldMap) -> Value { Value::Record(arg.0.clone()) }

async fn interface_consuming(ctx: &InterpCtx, package: &PackageId, iface: &CodeRef, choice: &str) -> Result<bool, ExErr> {
    let comp = component(ctx, package, iface)?;
    let mut store = store_for(ctx, Mode::Pure, vec![])?;
    let b = Contract::instantiate_async(&mut store, comp, ctx.registry.linker()).await.map_err(trap)?;
    let r = b.call_interface_consuming(&mut store, &to_wit(iface), choice).await;
    metered(&store, r)?
        .map_err(|msg| ExErr::Reject(format!("Consuming on interface {iface} failed: {msg}")))
}

async fn interface_parties(ctx: &InterpCtx, package: &PackageId, iface: &CodeRef, h: u32, which: PartyExport,
    choice: &str, arg: &FieldMap) -> Result<Vec<PartyId>, ExErr>
{
    let comp = component(ctx, package, iface)?;
    let mut store = store_with_handle(ctx, Mode::Pure, vec![], h)?;
    let b = Contract::instantiate_async(&mut store, comp, ctx.registry.linker()).await.map_err(trap)?;
    let a = crate::wire::value_to_wit(&record_value(arg));
    let raw = match which {
        PartyExport::ChoiceObservers => b.call_interface_choice_observers(&mut store, &to_wit(iface), 0, choice, &a).await,
        _ => b.call_interface_controllers(&mut store, &to_wit(iface), 0, choice, &a).await,
    };
    let raw = metered(&store, raw)?
        .map_err(|msg| ExErr::Reject(format!("{which:?} on interface {iface} failed: {msg}")))?;
    Ok(raw.into_iter().map(PartyId).collect())
}

/// Exercises interface choice `choice` of `iface` on `cid` (#264, I5). `recorded` is the
/// interface build a recorded action names, when a confirmer re-runs one; `None` resolves it as a
/// create's build is resolved.
#[allow(clippy::too_many_arguments)]
pub async fn run_interface_exercise(ctx: &InterpCtx, authorizers: &[PartyId], cid: &str, iface: &CodeRef,
    recorded: Option<PackageId>, choice: &str, arg: FieldMap) -> Result<Value, ExErr>
{
    let d = ctx.depth.load(Ordering::Relaxed);
    if d >= MAX_DEPTH { return Err(ExErr::Trap(anyhow!("max exercise depth {MAX_DEPTH} exceeded"))); }
    ctx.count_node()?;
    ctx.depth.store(d + 1, Ordering::Relaxed);
    let out: Result<Value, ExErr> = Box::pin(async {
        // Steps 1 and 2: the contract, its build, and the instance check, before any interface
        // code runs.
        let (r, package, contract_args) = reach_by_interface(ctx, cid, iface).await?;
        // Step 3: the interface's build.
        let ipkg = interface_package(ctx, iface, recorded)?;
        let h = ctx.new_handle(HandleEntry { target: r.target.clone(), code_ref: r.code_ref.clone(), package,
            arguments: contract_args, iface: iface.clone(), iface_package: ipkg });
        // Step 4: the interface's consuming flag, controllers and observers, then the check.
        let consuming = interface_consuming(ctx, &ipkg, iface, choice).await?;
        let actors = interface_parties(ctx, &ipkg, iface, h, PartyExport::Controllers, choice, &arg).await?;
        let actors = NonEmpty::new(actors).map_err(|_| ExErr::Reject(format!(
            "Controllers on interface {iface} returned no parties")))?;
        let cobs = interface_parties(ctx, &ipkg, iface, h, PartyExport::ChoiceObservers, choice, &arg).await?;
        if let Some(m) = missing(&actors, authorizers) {
            return Err(ctx.unauthorized(format!(
                "Exercise of {choice} through interface {iface} on {} is not authorized: its controllers need the authority of {}, which this context lacks",
                r.code_ref, names(&m))));
        }
        // Step 5: the body, in the interface's build, with one-level authority.
        let body_auth = altcanton_validation::projection::exercise_authority(&r.signatories, &actors);
        ctx.builder().push_frame();
        let body = run_interface_body(ctx, &ipkg, iface, &r.target, h, choice, &arg, body_auth).await;
        let (consequences, derived_at) = ctx.builder().pop_frame();
        let result = body?;
        // Step 6: the exercise, with its interface and the interface build.
        {
            let mut b = ctx.builder();
            b.record_exercise(r.target, choice.to_string(), actors, cobs, arg, consuming, consequences, derived_at);
            b.mark_interface(InterfaceRef { code_ref: iface.clone(), package: ipkg });
            b.record_result(result.clone());
        }
        Ok(result)
    }).await;
    ctx.depth.store(d, Ordering::Relaxed);
    out
}

#[allow(clippy::too_many_arguments)]
async fn run_interface_body(ctx: &InterpCtx, package: &PackageId, iface: &CodeRef, target: &ContractId, h: u32,
    choice: &str, arg: &FieldMap, authorizers: Vec<PartyId>) -> Result<Value, ExErr>
{
    let comp = component(ctx, package, iface)?;
    let mut store = store_with_handle(ctx, Mode::Update, authorizers, h)?;
    store.data_mut().caller = Some(*package);
    let b = Contract::instantiate_async(&mut store, comp, ctx.registry.linker()).await.map_err(trap)?;
    let a = crate::wire::value_to_wit(&record_value(arg));
    let r = b.call_interface_exercise(&mut store, &to_wit(iface), &target.0, 0, choice, &a).await;
    match metered(&store, r)? {
        Ok(v) => crate::wire::value_from_wit(v)
            .map_err(|e| ExErr::Reject(format!("Exercise through interface {iface} returned a bad result: {e}"))),
        Err(msg) => Err(ExErr::Reject(format!("Exercise through interface {iface} failed: {msg}"))),
    }
}

/// Fetches `cid` through `iface` (#264, I7): records a `Fetch` with the interface and its build,
/// and answers a handle. The actors are `do_fetch`'s.
pub async fn do_fetch_interface(ctx: &InterpCtx, authorizers: &[PartyId], cid: &str, iface: &CodeRef,
    recorded: Option<PackageId>) -> Result<u32, ExErr>
{
    ctx.count_node()?;
    // The stakeholder rule first, as `do_fetch` checks it before the template: a body that may
    // not see the contract learns nothing about its template, and its fetch aborts rather than
    // failing as a refusal it could catch.
    let r = resolve(ctx, cid).await?;
    let actors = fetch_actors(authorizers, &r.signatories, &r.observers);
    let actors = NonEmpty::new(actors).map_err(|_| ctx.unauthorized(format!(
        "Fetch of {cid} is not authorized: none of {} is a stakeholder of it",
        names(authorizers))))?;
    let (r, package, arguments) = implementing(ctx, r, cid, iface).await?;
    let ipkg = interface_package(ctx, iface, recorded)?;
    {
        let mut b = ctx.builder();
        b.record_fetch(r.target.clone(), actors);
        b.mark_interface(InterfaceRef { code_ref: iface.clone(), package: ipkg });
    }
    Ok(ctx.new_handle(HandleEntry { target: r.target, code_ref: r.code_ref, package, arguments,
        iface: iface.clone(), iface_package: ipkg }))
}

/// Handle `e`'s contract as interface `to` (#264, I10): a new entry, for the same contract and
/// template build, when that build declares an instance of `to`; `None` when it does not.
///
/// The new entry's interface build supplies only the method update flags, read from its schema;
/// none of its code runs, and no node records it. So it is not resolved through the vettings, as
/// an exercise's is, but taken as the first build of `to`'s module this registry loaded: every
/// build of an interface module declares the same interfaces (I1, `TriedToUpgradeIface`, which
/// the registry checks at load across the builds it loads), so any one answers alike, at the
/// submitter and at every confirmer. A node that loaded no build of the module fails as missing
/// code, which the vetting check does not foresee, since the cast records nothing (#264 I-3's
/// named limit).
pub fn cast_interface(ctx: &InterpCtx, e: &HandleEntry, to: &CodeRef) -> Result<Option<u32>, ExErr> {
    let identity = identity_of(&ctx.registry, e.package).map_err(ExErr::Trap)?;
    if identity.schema.instance(&e.code_ref.name, &to.module, &to.name).is_none() {
        return Ok(None);
    }
    let iface_package = *ctx.registry.packages_of(&to.module).first()
        .ok_or_else(|| ExErr::MissingModule(format!("{} (no build of it is loaded)", to.module)))?;
    let served = identity_of(&ctx.registry, iface_package).map_err(ExErr::Trap)?;
    if !served.schema.interfaces.contains_key(&to.name) {
        return Err(ExErr::Reject(format!(
            "module {} (package {iface_package}) declares no interface {}", to.module, to.name)));
    }
    Ok(Some(ctx.new_handle(HandleEntry { iface: to.clone(), iface_package, ..e.clone() })))
}

/// The view of the contract `e` names, by its template build's `instance-view`, with no ledger.
pub async fn instance_view(ctx: &InterpCtx, e: &HandleEntry) -> Result<Value, ExErr> {
    let comp = component(ctx, &e.package, &e.code_ref)?;
    let ca = out(&e.code_ref, None, &e.arguments)?;
    let mut store = store_for(ctx, Mode::Pure, vec![])?;
    let b = Contract::instantiate_async(&mut store, comp, ctx.registry.linker()).await.map_err(trap)?;
    let r = b.call_instance_view(&mut store, &to_wit(&e.code_ref), &to_wit(&e.iface), &ca).await;
    match metered(&store, r)? {
        Ok(v) => crate::wire::value_from_wit(v)
            .map_err(|m| ExErr::Reject(format!("the view of {} as {} is refused: {m}", e.code_ref, e.iface))),
        Err(m) => Err(ExErr::Reject(format!("the view of {} as {} failed: {m}", e.code_ref, e.iface))),
    }
}

/// Whether `method` of the handle's interface is an update method, from the interface build's
/// schema, never from the guest (#264, I3). `None` for a method the interface lacks.
pub fn method_is_update(ctx: &InterpCtx, e: &HandleEntry, method: &str) -> Result<Option<bool>, ExErr> {
    let identity = identity_of(&ctx.registry, e.iface_package).map_err(ExErr::Trap)?;
    Ok(identity.schema.interfaces.get(&e.iface.name)
        .and_then(|i| i.methods.get(method)).map(|m| m.update))
}

/// Runs `method` of `e`'s instance in its template build (#264, I3). An update method runs in
/// `Mode::Update` with `authorizers`, the calling body's: what it does lands in the caller's open
/// frame, and it adds no exercise of its own. A pure one runs in `Mode::Pure`.
pub async fn instance_method(ctx: &InterpCtx, update: bool, authorizers: Vec<PartyId>, e: &HandleEntry,
    method: &str, arg: &Value) -> Result<Value, ExErr>
{
    let comp = component(ctx, &e.package, &e.code_ref)?;
    let ca = out(&e.code_ref, None, &e.arguments)?;
    let (mode, auth) = if update { (Mode::Update, authorizers) } else { (Mode::Pure, vec![]) };
    let mut store = store_for(ctx, mode, auth)?;
    store.data_mut().caller = Some(e.package);
    let b = Contract::instantiate_async(&mut store, comp, ctx.registry.linker()).await.map_err(trap)?;
    let a = crate::wire::value_to_wit(arg);
    let r = b.call_instance_method(&mut store, &to_wit(&e.code_ref), &to_wit(&e.iface), method, &ca, &a).await;
    match metered(&store, r)? {
        Ok(v) => crate::wire::value_from_wit(v)
            .map_err(|m| ExErr::Reject(format!("method {method} of {} returned a bad result: {m}", e.code_ref))),
        Err(m) => Err(ExErr::Reject(format!("method {method} of {} as {} failed: {m}", e.code_ref, e.iface))),
    }
}

/// `target` is the contract the choice is exercised on, as `resolve` found it. The body gets it
/// as Daml's `self` (the #284 design, S5): for a contract created earlier in this transaction it
/// is the id `create` returned, so every confirmer re-running the core passes the same id.
#[allow(clippy::too_many_arguments)]
async fn run_choice_body(ctx: &InterpCtx, package: &PackageId, code_ref: &CodeRef, target: &ContractId,
    contract_arg: &FieldMap, choice: &str, choice_arg: &FieldMap, authorizers: Vec<PartyId>) -> Result<Value, ExErr> {
    let comp = component(ctx, package, code_ref)?;
    let ca = out(code_ref, None, contract_arg)?;
    let a = out(code_ref, Some(choice), choice_arg)?;
    let mut store = store_for(ctx, Mode::Update, authorizers)?;
    store.data_mut().caller = Some(*package);
    let b = Contract::instantiate_async(&mut store, comp, ctx.registry.linker()).await.map_err(trap)?;
    let r = b.call_exercise_choice(&mut store, &to_wit(code_ref), &target.0, &ca, choice, &a).await;
    match metered(&store, r)? {
        // A result comes from the same untrusted guest a payload does, so it gets the
        // same checks: the arena's shape, and `value::validate`'s rules for one value.
        Ok(v) => crate::wire::value_from_wit(v)
            .map_err(|e| ExErr::Reject(format!("Exercise on {code_ref} returned a bad result: {e}"))),
        Err(msg) => Err(ExErr::Reject(format!("Exercise on {code_ref} failed: {msg}"))),
    }
}

/// One command against an open root frame. `run_commands` loops it; `run_core`
/// calls it once. Sharing it is what gives a view core the same leaf-name rules
/// a submitted command gets — and on the wire a core's arguments come from a
/// submitter this participant does not trust.
///
/// `authorizers` is the root context: the submitters for a transaction, and a view
/// core's recorded required authorizers for a core (design A1).
async fn run_one(ctx: &InterpCtx, authorizers: &[PartyId], cmd: &Command) -> Result<(), ExErr> {
    // A command's arguments never cross as a guest's arena, so they miss that path's
    // rules entirely. Without this a client submitting a field named `offset`
    // or `_lock` builds a transaction that only fails at commit, which is the
    // store error those rules exist to prevent.
    match cmd {
        Command::Create { args, .. } | Command::Exercise { arg: args, .. } => {
            crate::wire::check_field_map(args).map_err(ExErr::Reject)?;
        }
        Command::Fetch { .. } => {}
    }
    match cmd {
        Command::Create { code_ref, args } => { do_create(ctx, None, authorizers, code_ref, args.clone()).await?; }
        // #264, I5: through an interface, the recorded interface build runs. A template claim
        // beside it would name the template, which an interface command does not know.
        Command::Exercise { target, code_ref: _, choice, arg, interface: Some(i) } => {
            run_interface_exercise(ctx, authorizers, target, &i.interface, i.package, choice, arg.clone()).await?;
        }
        Command::Exercise { target, code_ref, choice, arg, interface: None } => {
            let claim = Claim { code_ref: code_ref.clone(), choice: None };
            run_exercise(ctx, None, authorizers, target, &claim, choice, arg.clone()).await?;
        }
        Command::Fetch { target, interface: Some(i) } => {
            do_fetch_interface(ctx, authorizers, target, &i.interface, i.package).await?;
        }
        Command::Fetch { target, interface: None } => { do_fetch(ctx, None, authorizers, target).await?; }
    }
    Ok(())
}

/// A reader that holds no contract, for a call that reads none.
pub struct NoContracts;
#[async_trait::async_trait]
impl ContractReader for NoContracts {
    async fn resolve(&self, _: &ContractId) -> Result<crate::reader::ResolvedContract, ReadError> { Err(ReadError::NotFound) }
}

#[derive(Debug, Clone)]
pub enum Command {
    Create { code_ref: CodeRef, args: FieldMap },
    /// `code_ref` names the choice's **template**, which `exercise_args` supplies. It
    /// is optional because `reinterpret` rebuilds commands from a recorded tree, and
    /// an `Exercise` action does not record one. `None` asserts nothing.
    ///
    /// `interface` names the interface the choice is exercised through (#264, I6, I11). A
    /// client's command names only the interface, and the submitter resolves its build as a
    /// create's is resolved. `reinterpret` and a confirmer's core run copy the recorded action's
    /// build too, so the re-run dispatches as the submitter's did, and runs the recorded
    /// interface build. `code_ref` is ignored beside it.
    Exercise { target: String, code_ref: Option<CodeRef>, choice: String, arg: FieldMap,
        interface: Option<Through> },
    /// Names no actors: they are the root context's stakeholders of the target. `interface`
    /// is as `Exercise`'s.
    Fetch { target: String, interface: Option<Through> },
}

/// The interface a command's exercise or fetch goes through (#264, I11).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Through {
    pub interface: CodeRef,
    /// The build of the interface's module that runs it: the one a recorded action names, when
    /// a confirmer or `reinterpret` re-runs it. `None`, as a client's command always is, resolves
    /// it through the submitting participant's vettings, as a create's build is resolved.
    pub package: Option<PackageId>,
}

impl Through {
    /// A client's command through `interface`, which names no build.
    pub fn interface(interface: CodeRef) -> Through { Through { interface, package: None } }
}

impl From<InterfaceRef> for Through {
    fn from(i: InterfaceRef) -> Through { Through { interface: i.code_ref, package: Some(i.package) } }
}

/// One per envelope on a validating participant: every `run_core` on it shares
/// `core_budget`, so the tops of one envelope share one budget (`limits` module docs).
pub struct Interpreter {
    registry: Arc<ComponentRegistry>,
    reader: Arc<dyn ContractReader>,
    packages: Option<Arc<BTreeMap<String, PackageId>>>,
    versions: Option<Arc<BTreeMap<PackageId, Version>>>,
    targets: Option<Arc<BTreeMap<String, PackageId>>>,
    core_budget: Arc<Budget>,
    /// The upgrade cache every `run_core` on this interpreter shares, as it shares `core_budget`.
    core_upgraded: Arc<Mutex<BTreeMap<(ContractId, PackageId), FieldMap>>>,
    ledger_time: Option<i64>,
}

impl Interpreter {
    pub fn new(components: Vec<(String, std::path::PathBuf)>) -> anyhow::Result<Self> {
        Ok(Self::with_registry(Arc::new(ComponentRegistry::new(components)?)))
    }
    /// An interpreter over a registry already loaded, such as a participant's shared one
    /// (`host::Packages::current`, issue #315 R10), so no component is read or compiled again.
    pub fn with_registry(registry: Arc<ComponentRegistry>) -> Self {
        Self { registry, reader: Arc::new(NoContracts), packages: None, versions: None, targets: None,
            core_budget: Arc::new(Budget::new()), core_upgraded: Arc::default(), ledger_time: None }
    }
    pub fn with_reader(mut self, reader: Arc<dyn ContractReader>) -> Self { self.reader = reader; self }

    /// New creates resolve their module through `packages`, the submitting participant's
    /// vetted modules (`Topology::vetted_modules`), rather than through the registry's
    /// configuration. A module absent from it cannot be created (design C4(b)).
    pub fn with_packages(mut self, packages: BTreeMap<String, PackageId>) -> Self {
        self.packages = Some(Arc::new(packages));
        self
    }

    /// `with_packages`, with the version each package is vetted at
    /// (`Topology::vetted_builds`), so a create also refuses a package whose own `version()`
    /// differs from its vetting's (the smart contract upgrading design, U1).
    pub fn with_vetted(mut self, vetted: BTreeMap<String, (PackageId, Version)>) -> Self {
        self = self.with_package_versions(vetted.values().map(|(p, v)| (*p, v.clone())).collect());
        self.packages = Some(Arc::new(vetted.into_iter().map(|(m, (p, _))| (m, p)).collect()));
        self
    }

    /// Adds the version every vetted package is vetted at (`Topology::package_versions`), so a
    /// package an exercise or a fetch runs is checked too, not only the one a create picks (U1).
    pub fn with_package_versions(mut self, versions: BTreeMap<PackageId, Version>) -> Self {
        let mut all = self.versions.as_deref().cloned().unwrap_or_default();
        all.extend(versions);
        self.versions = Some(Arc::new(all));
        self
    }

    /// Existing contracts of each module in `targets` run under that build rather than their
    /// creation build, translated and checked first (the smart contract upgrading design, U4 and
    /// U5). Until U6 carries the build each module runs in the request, only tests set this, and
    /// every node runs each contract under its creation build.
    pub fn with_targets(mut self, targets: BTreeMap<String, PackageId>) -> Self {
        self.targets = Some(Arc::new(targets));
        self
    }

    /// How many (contract, target) pairs the cores run on this interpreter have translated and
    /// checked: one per pair, however many cores reach it.
    #[cfg(feature = "testing")]
    pub fn core_upgrades_checked(&self) -> usize {
        self.core_upgraded.lock().expect("upgrade cache lock poisoned").len()
    }

    /// Every transaction this interpreter runs sees `micros` as its ledger time (the
    /// ledger time design, L2 and L6): the submitter's choice when it submits, and the
    /// envelope's when a confirmer re-runs a view. Without it, a guest that asks for the
    /// time traps.
    pub fn with_ledger_time(mut self, micros: i64) -> Self {
        self.ledger_time = Some(micros);
        self
    }

    fn start(&self, submitters: Vec<PartyId>, seed: altcanton_model::Seed) -> (InterpCtx, Arc<Mutex<PartialTx>>) {
        let builder = Arc::new(Mutex::new(PartialTx::new(submitters, seed)
            .at(self.ledger_time.unwrap_or(0))));
        let mut ctx = InterpCtx::new(self.registry.clone(), self.reader.clone(), builder.clone());
        ctx.packages = self.packages.clone();
        ctx.versions = self.versions.clone();
        ctx.targets = self.targets.clone();
        ctx.ledger_time = self.ledger_time;
        ctx.builder().push_frame(); // root frame
        (ctx, builder)
    }
    fn unwrap_builder(ctx: InterpCtx, builder: Arc<Mutex<PartialTx>>) -> Result<PartialTx, ExErr> {
        drop(ctx);
        Arc::try_unwrap(builder).map_err(|_| ExErr::Trap(anyhow!("builder still shared")))
            .map(|c| c.into_inner().expect("builder lock poisoned"))
    }
    fn finish(ctx: InterpCtx, builder: Arc<Mutex<PartialTx>>) -> Result<Transaction, ExErr> {
        Self::unwrap_builder(ctx, builder).map(|b| b.finish())
    }

    /// A contract's agreement text, recomputed from its package, template and argument. `None`
    /// means the template declares no agreement. No ledger is reachable from it, so it needs no
    /// reader and builds no transaction.
    pub async fn agreement(&self, package: &PackageId, code_ref: &CodeRef, args: &FieldMap)
        -> Result<Option<String>, ExErr>
    {
        let (ctx, _builder) = self.start(vec![], altcanton_model::Seed::ZERO);
        agreement(&ctx, package, code_ref, args).await
    }

    pub async fn run_commands(&self, submitters: Vec<PartyId>, seed: altcanton_model::Seed, commands: &[Command]) -> Result<Transaction, ExErr> {
        let (ctx, builder) = self.start(submitters.clone(), seed);
        for cmd in commands {
            let r = run_one(&ctx, &submitters, cmd).await;
            ctx.surface_store_failure(r)?;
        }
        Self::finish(ctx, builder)
    }

    pub async fn run_create_command(&self, submitters: Vec<PartyId>, seed: altcanton_model::Seed, code_ref: &CodeRef, args: FieldMap) -> Result<Transaction, ExErr> {
        self.run_commands(submitters, seed, &[Command::Create { code_ref: code_ref.clone(), args }]).await
    }
    /// Names no template, so the target's own code ref stands. A caller that knows
    /// the choice's template builds a `Command::Exercise` and gets the check.
    pub async fn run_exercise_command(&self, submitters: Vec<PartyId>, seed: altcanton_model::Seed, target: &str, choice: &str, arg: FieldMap) -> Result<Transaction, ExErr> {
        self.run_commands(submitters, seed, &[Command::Exercise { target: target.to_string(), code_ref: None, choice: choice.to_string(), arg, interface: None }]).await
    }

    /// Re-runs `tx`'s root actions from their **command inputs only** — `code_ref`/`args` for
    /// `Create`, `target`/`choice`/`argument` for `Exercise`, `target`/`actors` for `Fetch` —
    /// through `run_commands`. The recorded consequences, party sets (signatories/observers/
    /// controllers/choice-observers), ids, and consuming flag are **re-derived** by re-running the
    /// contract code; none of them are reused from `tx`.
    ///
    /// `tx.submitters` and `tx.seed` are **trusted inputs copied through, not re-validated**:
    /// submitter authorization is Layer 1's concern, not this function's; a self-consistent change
    /// to `seed` just produces a legitimately different (re-derived) transaction, and `seed` is
    /// otherwise bound into the result via the content-addressed ids it feeds.
    pub async fn reinterpret(&self, tx: &Transaction) -> Result<Transaction, ExErr> {
        let cmds: Vec<Command> = tx.roots.iter().map(|a| match a {
            Action::Create(c) => Command::Create { code_ref: c.code_ref.clone(), args: c.arguments.clone() },
            // No code ref: an `Exercise` action does not record the target's template,
            // so replay has no independent source to claim one from. The original
            // command already passed that check when it ran.
            Action::Exercise(ex) => Command::Exercise { target: ex.target.0.clone(), code_ref: None, choice: ex.choice.clone(), arg: ex.argument.clone(),
                interface: ex.interface.clone().map(Through::from) },
            Action::Fetch(f) => Command::Fetch { target: f.target.0.clone(), interface: f.interface.clone().map(Through::from) },
        }).collect();
        self.run_commands(tx.submitters.clone(), tx.seed, &cmds).await
    }

    /// Runs one view core: its topmost action as a command, under the node seed
    /// the view carries for that action, against the contracts the view carries.
    ///
    /// `reinterpret` cannot serve this. It runs a transaction's roots, and it
    /// derives every node seed from the transaction seed. A view carries no
    /// transaction seed (§6.3), and its topmost action sits at a position under
    /// a parent the recipient may not hold, so that action's seed arrives as a
    /// given. Everything below it derives from that seed exactly as it did when
    /// the submitter built the transaction.
    ///
    /// `inputs` stand in front of the interpreter's own reader, and they are the
    /// whole subtree's inputs rather than one core's: running a core runs every
    /// subview below it.
    ///
    /// `authorizers` is the topmost action's recorded required authorizers: a create's
    /// signatories, an exercise's or a fetch's actors. A recipient does not hold the
    /// parent's context, so this stands in for it, as Canton's `RootAction.authorizers`
    /// does, and §9's check 6 judges the top itself.
    pub async fn run_core(&self, node_seed: altcanton_model::Seed, command: &Command,
        authorizers: &[PartyId], inputs: &[InputContract]) -> Result<Action, ExErr>
    {
        self.run_core_with_results(node_seed, command, authorizers, inputs).await.map(|(a, _)| a)
    }

    /// [`Interpreter::run_core`], and each node's result in the subtree's preorder (#260,
    /// R3): what a recipient indexes, as Canton indexes its own re-interpretation.
    pub async fn run_core_with_results(&self, node_seed: altcanton_model::Seed, command: &Command,
        authorizers: &[PartyId], inputs: &[InputContract]) -> Result<(Action, Vec<Option<Value>>), ExErr>
    {
        let builder = Arc::new(Mutex::new(PartialTx::for_core(node_seed)
            .at(self.ledger_time.unwrap_or(0))));
        let reader: Arc<dyn ContractReader> = Arc::new(Layered {
            front: Arc::new(InMemoryContracts::from_inputs(inputs)),
            back: self.reader.clone(),
        });
        let mut ctx = InterpCtx::with_budget(self.registry.clone(), reader, builder.clone(),
            self.core_budget.clone());
        ctx.upgraded = self.core_upgraded.clone();
        ctx.packages = self.packages.clone();
        ctx.versions = self.versions.clone();
        ctx.targets = self.targets.clone();
        ctx.ledger_time = self.ledger_time;
        ctx.builder().push_frame();
        let r = run_one(&ctx, authorizers, command).await;
        ctx.surface_store_failure(r)?;
        let (mut actions, results) = Self::unwrap_builder(ctx, builder)?.finish_actions_with_results();
        match actions.len() {
            1 => Ok((actions.pop().expect("length checked"), results)),
            n => Err(ExErr::Trap(anyhow!("a core run produced {n} root actions"))),
        }
    }
}
