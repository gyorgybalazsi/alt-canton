use crate::interp;
use crate::interp::InterpCtx;
use anyhow::anyhow;
use altcanton_model::{PackageId, PartyId};
use std::collections::HashMap;
use wasmtime::component::{bindgen, Component, HasSelf, Linker};
use wasmtime::{Cache, CacheConfig, Config, Engine, Store, StoreLimitsBuilder};

bindgen!({ path: "wit", world: "contract", imports: { default: async | trappable }, exports: { default: async } });
// Task 1 CONFIRMED the generated import module is `alt::contract::ledger` (from WIT package
// `alt:contract`), and the world struct is `Contract`. `bindgen!` already defines `Contract`
// directly in this module, so only the `ledger` import module needs re-exporting.
pub use self::alt::contract::ledger;

pub const FUEL_PER_CALL: u64 = 100_000_000;
pub const MAX_MEMORY_BYTES: usize = 16 * 1024 * 1024;
/// Per-store counts. wasmtime's defaults allow 10,000 of each; a component needs a
/// handful. Measured on the six fixtures: none needs more than these.
pub const MAX_INSTANCES: usize = 64;
pub const MAX_MEMORIES: usize = 8;
pub const MAX_TABLES: usize = 32;
pub const MAX_TABLE_ELEMENTS: usize = 100_000;
/// The guest log's longest message, in characters, before it is cut.
pub const MAX_LOG_CHARS: usize = 1024;

#[derive(Clone, Copy, PartialEq)]
pub enum Mode { Update, Pure }

pub struct HostState {
    pub ctx: InterpCtx,
    pub mode: Mode,
    /// The authorization context of the body this store runs: its target's signatories
    /// and its exercise's actors. Empty in `Mode::Pure`, which reaches no ledger import.
    pub authorizers: Vec<PartyId>,
    pub limits: crate::limits::TxLimiter,
    /// The fuel this store was given, so its spend can be charged to the transaction.
    pub fuel_given: u64,
    /// The interface handles this store's guest may use (#264, I3): the `this` it was called
    /// with, and each answer `fetch-interface` gave it, as entries of the transaction's table.
    /// The guest sees only its position here, so `this` is always 0 and the next fetch answers
    /// 1, whatever ran before in the transaction: a confirmer re-running a core numbers them as
    /// the submitter did. Any other number traps.
    pub handles: Vec<u32>,
}

// `HostState` is `Send` on its own: `InterpCtx` is built on `Arc`, because the async store lets
// the runtime move a guest call between workers at any await.

// wasmtime 45 made `wasmtime::Error` a distinct type from `anyhow::Error`, and `ExErr::Trap`
// carries an `anyhow::Error`. Host-import methods must return a `wasmtime::Error` to trap, so this
// helper carries the anyhow chain across the boundary via its formatted message (there is no
// `From<anyhow::Error> for wasmtime::Error` on this version). Matches the `wasmtime::Error::msg`
// pattern Task 5 established.
fn host_trap(e: anyhow::Error) -> wasmtime::Error { wasmtime::Error::msg(format!("{e:#}")) }

// `Contract::add_to_linker` requires `HostState: ledger::Host` to resolve the `ledger` import at
// link time. Behavior is mode-aware: in `Mode::Pure` (the metadata calls signatories/observers/
// controllers/choice-observers/consuming/precond) the ledger is off-limits, so any create/fetch/
// exercise TRAPS. In `Mode::Update` the imports delegate to the interpreter core against
// `ctx`/`authorizers`. `ExErr` mapping: `Reject` on create traps (create has no WIT error
// channel, so a rejected create aborts the tx); `Reject` on fetch/exercise surfaces as the guest's
// `Result::Err`; `Trap` always traps.
impl ledger::Host for HostState {
    // No separate code ref: `create` is an import, so the payload is the only thing
    // naming the template. A second parameter would invent a disagreement rather than
    // detect one.
    async fn create(&mut self, args: ledger::Payload) -> wasmtime::Result<String> {
        if self.mode == Mode::Pure {
            return Err(wasmtime::Error::msg("create() forbidden in pure/metadata context"));
        }
        let (code_ref, _choice, args) = crate::wire::payload_from_wit(args)
            .map_err(wasmtime::Error::msg)?;
        match interp::do_create(&self.ctx, &self.authorizers, &code_ref, args).await {
            Ok(id) => Ok(id.0),
            Err(interp::ExErr::Reject(m)) => Err(wasmtime::Error::msg(m)),
            Err(interp::ExErr::Trap(e)) => Err(host_trap(e)),
            Err(interp::ExErr::NotFound(m)) => Err(wasmtime::Error::msg(m)),
            Err(interp::ExErr::MissingModule(m)) => Err(wasmtime::Error::msg(format!("unknown module: {m}"))),
            // A trap, so the guest cannot carry on past it. The flag on the context
            // is already set, so the top level reports the store failure.
            Err(interp::ExErr::Store(m)) => Err(wasmtime::Error::msg(format!("contract store failed: {m}"))),
            // Unreachable today: a create runs no existing contract. A trap all the same.
            Err(interp::ExErr::Upgrade(m)) => Err(wasmtime::Error::msg(m)),
        }
    }
    async fn fetch(&mut self, cid: String) -> wasmtime::Result<Result<ledger::Payload, String>> {
        if self.mode == Mode::Pure {
            return Err(wasmtime::Error::msg("fetch() forbidden in pure/metadata context"));
        }
        match interp::do_fetch(&self.ctx, &self.authorizers, &cid).await {
            // The payload names the contract's own template, so the guest decodes a
            // value that says what it is.
            Ok((code_ref, fm)) => Ok(Ok(crate::wire::payload_to_wit(&code_ref, None, &fm))),
            // An authorization failure traps, so the body cannot catch it and carry on:
            // Speedy's `FailedAuthorization` aborts the whole transaction (design A1).
            Err(interp::ExErr::Reject(m)) if self.ctx.is_unauthorized() => Err(wasmtime::Error::msg(m)),
            Err(interp::ExErr::Reject(m)) => Ok(Err(m)),
            Err(interp::ExErr::Trap(e)) => Err(host_trap(e)),
            Err(interp::ExErr::NotFound(m)) => Ok(Err(m)),
            Err(interp::ExErr::MissingModule(m)) => Err(wasmtime::Error::msg(format!("unknown module: {m}"))),
            // A trap, so the guest cannot carry on past it. The flag on the context
            // is already set, so the top level reports the store failure.
            Err(interp::ExErr::Store(m)) => Err(wasmtime::Error::msg(format!("contract store failed: {m}"))),
            // A trap, like an authorization failure: no body recovers from a contract that
            // cannot run under its build. The flag is set, so the top level reports it.
            Err(interp::ExErr::Upgrade(m)) => Err(wasmtime::Error::msg(m)),
        }
    }
    async fn exercise(&mut self, cid: String, choice: String, arg: ledger::Payload)
        -> wasmtime::Result<Result<ledger::Value, String>>
    {
        if self.mode == Mode::Pure {
            return Err(wasmtime::Error::msg("exercise() forbidden in pure/metadata context"));
        }
        // The payload names its template and its choice. The host resolves `cid`
        // independently, so this pair has two real sources and is worth checking.
        // `guest!`'s `choice_payload` is what fills both in.
        let (code_ref, payload_choice, arg) = crate::wire::payload_from_wit(arg)
            .map_err(wasmtime::Error::msg)?;
        let claim = crate::wire::Claim { code_ref: Some(code_ref), choice: payload_choice };
        match interp::run_exercise(&self.ctx, &self.authorizers, &cid, &claim, &choice, arg).await {
            Ok(v) => Ok(Ok(crate::wire::value_to_wit(&v))),
            // An authorization failure traps, so the body cannot catch it and carry on:
            // Speedy's `FailedAuthorization` aborts the whole transaction (design A1).
            Err(interp::ExErr::Reject(m)) if self.ctx.is_unauthorized() => Err(wasmtime::Error::msg(m)),
            Err(interp::ExErr::Reject(m)) => Ok(Err(m)),
            Err(interp::ExErr::Trap(e)) => Err(host_trap(e)),
            Err(interp::ExErr::NotFound(m)) => Ok(Err(m)),
            Err(interp::ExErr::MissingModule(m)) => Err(wasmtime::Error::msg(format!("unknown module: {m}"))),
            // A trap, so the guest cannot carry on past it. The flag on the context
            // is already set, so the top level reports the store failure.
            Err(interp::ExErr::Store(m)) => Err(wasmtime::Error::msg(format!("contract store failed: {m}"))),
            // A trap, like an authorization failure: no body recovers from a contract that
            // cannot run under its build. The flag is set, so the top level reports it.
            Err(interp::ExErr::Upgrade(m)) => Err(wasmtime::Error::msg(m)),
        }
    }
    /// A `tracing` event, so it joins the JSON stream and the caller's `node` span.
    /// Escaped, so a newline cannot forge a second line, cut to [`MAX_LOG_CHARS`], and
    /// at most `limits::MAX_LOG_LINES` per transaction, so a guest cannot flood the log.
    async fn log(&mut self, msg: String) -> wasmtime::Result<()> {
        // A count per transaction as well: a call costs the guest almost no fuel.
        if !self.ctx.budget.may_log() { return Ok(()); }
        let text = bounded(&msg);
        // `text`, not `message`: the trailing literal is the event's message, and the
        // guest's words must not take the key a node's own events use.
        tracing::info!(target: "altcanton_guest", text = %text, "guest log");
        Ok(())
    }
    /// A trap that carries the guest's reason. Allowed in every mode, since a party-set or
    /// precondition function can panic too. Bounded like `log`, so a guest cannot make the
    /// rejection message arbitrarily long or forge a line break in it.
    async fn abort(&mut self, msg: String) -> wasmtime::Result<()> {
        Err(wasmtime::Error::msg(format!("contract aborted: {}", bounded(&msg))))
    }
    /// The ledger time design, L6: the transaction's ledger time. A trap in a party-set or
    /// precondition function, as `create` is, because Daml's `getTime` is an `Update` and
    /// those functions are pure; and a trap when the caller gave no time.
    async fn ledger_time(&mut self) -> wasmtime::Result<i64> {
        self.time("ledger_time")
    }
    /// The ledger time design, L6: whether the ledger time is before `t`. Under a time
    /// fixed before the run this is `ledger_time < t`, and at `t = i64::MIN` it is
    /// `false` without computing `t − 1µs`.
    async fn ledger_time_before(&mut self, t: i64) -> wasmtime::Result<bool> {
        Ok(self.time("ledger_time_before")? < t)
    }
    /// #264, I7: a fetch through an interface. The handle it answers is this store's to use.
    async fn fetch_interface(&mut self, cid: String, iface: ledger::CodeRef) -> wasmtime::Result<Result<u32, String>> {
        if self.mode == Mode::Pure {
            return Err(wasmtime::Error::msg("fetch_interface() forbidden in pure/metadata context"));
        }
        let iface = crate::wire::from_wit(iface);
        let r = interp::do_fetch_interface(&self.ctx, &self.authorizers, &cid, &iface, None).await;
        let r = answer(&self.ctx, r)?;
        Ok(r.map(|h| {
            self.handles.push(h);
            (self.handles.len() - 1) as u32
        }))
    }
    /// #264, I5: an exercise through an interface. The argument is a bare value whose root is a
    /// record, the choice's fields; the interface is named once, so nothing the guest alone
    /// supplied is compared, and the host's check is the instance the contract's build declares.
    async fn exercise_interface(&mut self, cid: String, iface: ledger::CodeRef, choice: String, arg: ledger::Value)
        -> wasmtime::Result<Result<ledger::Value, String>>
    {
        if self.mode == Mode::Pure {
            return Err(wasmtime::Error::msg("exercise_interface() forbidden in pure/metadata context"));
        }
        let iface = crate::wire::from_wit(iface);
        let arg = match crate::wire::value_from_wit(arg).map_err(wasmtime::Error::msg)? {
            altcanton_model::Value::Record(m) => altcanton_model::fieldmap::FieldMap(m),
            v => return Err(wasmtime::Error::msg(format!(
                "an interface choice's argument is a record, not a {v:?}"))),
        };
        crate::wire::check_field_map(&arg).map_err(wasmtime::Error::msg)?;
        let r = interp::run_interface_exercise(&self.ctx, &self.authorizers, &cid, &iface, None, &choice, arg).await;
        Ok(answer(&self.ctx, r)?.map(|v| crate::wire::value_to_wit(&v)))
    }
    /// #264, I3: the view of a handle's contract, by its template build. Allowed in a party-set
    /// function: a view is pure.
    async fn interface_view(&mut self, handle: u32) -> wasmtime::Result<Result<ledger::Value, String>> {
        let e = self.entry(handle)?;
        let r = interp::instance_view(&self.ctx, &e).await;
        Ok(answer(&self.ctx, r)?.map(|v| crate::wire::value_to_wit(&v)))
    }
    /// #264, I3: a method of a handle's interface. Whether it is an update is read from the
    /// interface build's schema, and an update method is refused in a party-set function before it
    /// runs, whatever the guest believes.
    async fn call_method(&mut self, handle: u32, method: String, arg: ledger::Value)
        -> wasmtime::Result<Result<ledger::Value, String>>
    {
        let e = self.entry(handle)?;
        let update = match interp::method_is_update(&self.ctx, &e, &method).map_err(|e| wasmtime::Error::msg(format!("{e:?}")))? {
            Some(u) => u,
            None => return Ok(Err(format!("interface {} has no method {method}", e.iface))),
        };
        if update && self.mode == Mode::Pure {
            return Err(wasmtime::Error::msg(format!(
                "{method} is an update method of interface {}, forbidden in pure/metadata context", e.iface)));
        }
        let arg = crate::wire::value_from_wit(arg).map_err(wasmtime::Error::msg)?;
        let r = interp::instance_method(&self.ctx, update, self.authorizers.clone(), &e, &method, &arg).await;
        // An update method adds its actions to the caller's frame, with no frame of its own to
        // drop, so a failure after an action would leave the action in the tree if the caller
        // could catch it. It aborts the transaction instead, as a failing method does in Daml.
        if update && let Err(interp::ExErr::Reject(m)) = &r {
            return Err(wasmtime::Error::msg(format!(
                "update method {method} of interface {} failed, which aborts the transaction: {m}", e.iface)));
        }
        Ok(answer(&self.ctx, r)?.map(|v| crate::wire::value_to_wit(&v)))
    }
    /// #264, I10: a handle's contract as another interface, when its template build declares
    /// that instance. The new handle is this store's to use, numbered next as `fetch-interface`'s
    /// are. It reads no contract, so a party-set function may call it.
    async fn cast_interface(&mut self, handle: u32, to: ledger::CodeRef) -> wasmtime::Result<Result<Option<u32>, String>> {
        let e = self.entry(handle)?;
        let to = crate::wire::from_wit(to);
        let r = interp::cast_interface(&self.ctx, &e, &to);
        Ok(answer(&self.ctx, r)?.map(|h| h.map(|h| {
            self.handles.push(h);
            (self.handles.len() - 1) as u32
        })))
    }
}

/// An `ExErr` from a call a guest made, as the import answers it: an authorization, upgrade or
/// store failure and a trap end the transaction; any other refusal is the guest's `Err` to handle,
/// as `fetch` and `exercise` answer.
fn answer<T>(ctx: &InterpCtx, r: Result<T, interp::ExErr>) -> wasmtime::Result<Result<T, String>> {
    match r {
        Ok(v) => Ok(Ok(v)),
        Err(interp::ExErr::Reject(m)) if ctx.is_unauthorized() => Err(wasmtime::Error::msg(m)),
        Err(interp::ExErr::Reject(m)) => Ok(Err(m)),
        Err(interp::ExErr::Trap(e)) => Err(host_trap(e)),
        Err(interp::ExErr::NotFound(m)) => Ok(Err(m)),
        Err(interp::ExErr::MissingModule(m)) => Err(wasmtime::Error::msg(format!("unknown module: {m}"))),
        Err(interp::ExErr::Store(m)) => Err(wasmtime::Error::msg(format!("contract store failed: {m}"))),
        Err(interp::ExErr::Upgrade(m)) => Err(wasmtime::Error::msg(m)),
    }
}

impl HostState {
    /// The entry of this store's handle `h`, when it was given one by that number.
    fn entry(&self, h: u32) -> wasmtime::Result<interp::HandleEntry> {
        let Some(global) = self.handles.get(h as usize) else {
            return Err(wasmtime::Error::msg(format!("interface handle {h} was not issued to this call")));
        };
        self.ctx.handle(*global).ok_or_else(|| wasmtime::Error::msg(format!("interface handle {h} has no entry")))
    }

    fn time(&self, call: &str) -> wasmtime::Result<i64> {
        if self.mode == Mode::Pure {
            return Err(wasmtime::Error::msg(format!("{call}() forbidden in pure/metadata context")));
        }
        self.ctx.ledger_time.ok_or_else(|| wasmtime::Error::msg(format!(
            "{call}(): this transaction runs with no ledger time")))
    }
}

/// A guest's text, escaped and cut to [`MAX_LOG_CHARS`].
fn bounded(msg: &str) -> String {
    let mut text: String = msg.chars().take(MAX_LOG_CHARS).collect::<String>()
        .escape_debug().to_string();
    if msg.chars().nth(MAX_LOG_CHARS).is_some() { text.push_str("..."); }
    text
}

/// A cache from `config`, or none with a warning. A cache that cannot be
/// opened is not fatal: it is an optimization, and a participant that refuses
/// to start because its cache directory is unwritable is worse than one that
/// recompiles. The warning carries no `node` field because this crate has no
/// node identity; the caller's `participant` span supplies it when there is
/// one. Split out from `ComponentRegistry::shared_cache` so a test can hand it
/// a configuration that cannot open — the failure this arm exists for is
/// otherwise reachable only by breaking the process's environment, which
/// would bleed into every test beside it.
fn cache_or_warn(config: CacheConfig) -> Option<Cache> {
    match Cache::new(config) {
        Ok(c) => Some(c),
        Err(e) => {
            tracing::warn!(error = %format!("{e:#}"),
                "no wasm compilation cache; every run recompiles its components");
            None
        }
    }
}

pub struct ComponentRegistry {
    engine: Engine,
    linker: Linker<HostState>,
    /// Every loaded component, by its package id: the SHA-256 of its bytes (design C1, C3).
    components: HashMap<PackageId, Component>,
    /// The builds configured for each module, in configuration order. A participant
    /// loads several when it vets several (design C4(b)): existing contracts keep running
    /// the build that created them while new ones get the newer.
    modules: HashMap<String, Vec<PackageId>>,
}

/// One component to load: the module it is configured as, if any, what to call it in an error,
/// and its bytes.
struct Item {
    module: Option<String>,
    label: String,
    bytes: Vec<u8>,
}

impl ComponentRegistry {
    /// One cache per process, and one worker thread with it. `Cache::new`
    /// spawns that thread, and a test or a tool may build a registry per
    /// request (`Interpreter::new`), so a cache per registry would spawn a
    /// thread per request. Cloning a `Cache` shares the thread. A participant
    /// builds one registry and extends it (issue #315, R10).
    fn shared_cache() -> Option<Cache> {
        static CACHE: std::sync::OnceLock<Option<Cache>> = std::sync::OnceLock::new();
        CACHE.get_or_init(|| cache_or_warn(CacheConfig::new())).clone()
    }

    pub fn new(components: Vec<(String, std::path::PathBuf)>) -> anyhow::Result<Self> {
        Self::new_with_cache(components, Self::shared_cache())
    }

    /// `new`, with the cache chosen by the caller. Tests use it to point at a
    /// directory of their own; nothing else should.
    pub fn new_with_cache(components_in: Vec<(String, std::path::PathBuf)>, cache: Option<Cache>)
        -> anyhow::Result<Self>
    {
        let mut items = Vec::with_capacity(components_in.len());
        for (id, path) in components_in {
            // The bytes are read once: admission checks them, their hash names the
            // package, and the same bytes are compiled, so neither the check nor the id
            // can describe a file that changed in between.
            let bytes = std::fs::read(&path)
                .map_err(|e| anyhow!("module {id}: cannot read {}: {e}", path.display()))?;
            items.push(Item { module: Some(id), label: path.display().to_string(), bytes });
        }
        let (engine, linker) = Self::new_engine(cache)?;
        Self::assemble(engine, linker, HashMap::new(), HashMap::new(), items)
    }

    /// A registry of components given as bytes, each under the module it is configured as, in
    /// this order (issue #315, R10: a participant loads its packages from its database, not from
    /// files). Every check [`ComponentRegistry::new`] runs runs here too.
    pub fn from_bytes(components: Vec<(String, Vec<u8>)>) -> anyhow::Result<Self> {
        let items = components.into_iter().map(|(module, bytes)| {
            let label = format!("package {}", PackageId::of_bytes(&bytes));
            Item { module: Some(module), label, bytes }
        }).collect();
        let (engine, linker) = Self::new_engine(Self::shared_cache())?;
        Self::assemble(engine, linker, HashMap::new(), HashMap::new(), items)
    }

    /// The registry this one would be with `bytes` loaded beside every component it holds, and
    /// the new component's package id and identity (issue #315, R9 and R10). **The component
    /// names its own module**, through its `module()` export: an upload carries no module name
    /// to compare it with. When `module` is given, the export must name it, as a `--component`
    /// flag's module must. Every check a whole registry passes runs again over the result:
    /// admission, the identity exports, the module's lineage (U3) and each instance against its
    /// interface (I9). `self` is unchanged, so a refusal leaves the running registry as it was.
    ///
    /// The engine and every compiled component are shared with `self`, so only the new
    /// component is compiled. A package already loaded is refused; the caller asks
    /// [`ComponentRegistry::component`] first.
    pub fn with_component(&self, module: Option<&str>, bytes: Vec<u8>)
        -> anyhow::Result<(Self, PackageId, crate::interp::Identity)>
    {
        let package = PackageId::of_bytes(&bytes);
        let label = format!("package {package}");
        let mut linker = Linker::new(&self.engine);
        Contract::add_to_linker::<_, HasSelf<_>>(&mut linker, |s| s)?;
        let next = Self::assemble(self.engine.clone(), linker, self.components.clone(), self.modules.clone(),
            vec![Item { module: module.map(str::to_string), label, bytes }])?;
        let registry = std::sync::Arc::new(next);
        let identity = crate::interp::identity_of(&registry, package)?;
        let next = std::sync::Arc::try_unwrap(registry).unwrap_or_else(|_| unreachable!("no clone outlives the read"));
        Ok((next, package, identity))
    }

    /// The registry this one would be without `package` (issue #443), or `None` when `package`
    /// is not loaded here. Every check a whole registry passes runs again over what is left
    /// (the module's lineage, each instance against its interface), as a start runs them. The
    /// upgrade rules compose, so removing a build is not expected to fail them: the rerun is a
    /// backstop, and no test reaches its refusal. `self` is unchanged; the engine and every other
    /// compiled component are shared.
    pub fn without_package(&self, package: &PackageId) -> anyhow::Result<Option<Self>> {
        if !self.components.contains_key(package) {
            return Ok(None);
        }
        let mut components = self.components.clone();
        components.remove(package);
        let mut modules = self.modules.clone();
        for builds in modules.values_mut() { builds.retain(|p| p != package); }
        modules.retain(|_, builds| !builds.is_empty());
        let mut linker = Linker::new(&self.engine);
        Contract::add_to_linker::<_, HasSelf<_>>(&mut linker, |s| s)?;
        Self::assemble(self.engine.clone(), linker, components, modules, Vec::new()).map(Some)
    }

    /// The engine every component of one registry is compiled for, and its linker.
    fn new_engine(cache: Option<Cache>) -> anyhow::Result<(Engine, Linker<HostState>)> {
        let mut config = Config::new();
        config.consume_fuel(true);
        // A wall-clock backstop per transaction (`limits::TRANSACTION_DEADLINE`).
        config.epoch_interruption(true);
        // `admission` refuses any component holding a float or SIMD instruction, which settles
        // the safety report's finding 7. These two settings stay as a backstop: they cost
        // nothing, and would keep results equal across platforms if a hole opened in admission.
        config.relaxed_simd_deterministic(true);
        config.cranelift_nan_canonicalization(true);
        // §12 measured this over the six committed fixtures at `703c1ee`, in the
        // dev profile: 1346 ms to compile them cold, 55 ms warm in a new
        // process. The first run after `just build-contracts` pays the cold cost
        // again, because the components' bytes changed.
        config.cache(cache);
        let engine = Engine::new(&config)?;
        crate::limits::tick_epochs_of(&engine);
        let mut linker = Linker::new(&engine);
        // The ledger is the only thing linked. No WASI: `admission` refuses a component that
        // imports any, so a guest has no clock, randomness or I/O to reach (#215, D1).
        Contract::add_to_linker::<_, HasSelf<_>>(&mut linker, |s| s)?;
        Ok((engine, linker))
    }

    /// `items` compiled and added to `components` and `modules`, which were already checked
    /// together, and the whole checked again.
    fn assemble(engine: Engine, linker: Linker<HostState>, mut components: HashMap<PackageId, Component>,
        mut modules: HashMap<String, Vec<PackageId>>, items: Vec<Item>) -> anyhow::Result<Self>
    {
        let mut added = Vec::new();
        for Item { module, label, bytes } in items {
            let id = module.as_deref().unwrap_or("(named by its module() export)");
            crate::admission::admit(&bytes)
                .map_err(|r| anyhow!("module {id} ({label}) is refused: it {r}"))?;
            let package = PackageId::of_bytes(&bytes);
            if let Some(other) = modules.iter().find(|(_, ps)| ps.contains(&package)).map(|(m, _)| m.clone()) {
                return Err(anyhow!("module {id} ({label}) is the same component as module {other}"));
            }
            if added.iter().any(|(_, _, p)| *p == package) {
                return Err(anyhow!("module {id} ({label}) is given twice"));
            }
            components.insert(package, Component::new(&engine, &bytes)?);
            if let Some(m) = &module {
                modules.entry(m.clone()).or_default().push(package);
            }
            added.push((module, label, package));
        }
        let registry = std::sync::Arc::new(Self { engine, linker, components, modules });
        // Issue #37: a component's own `module()` export says which module it serves, so a
        // swapped path or a copied `module!` declaration fails here, not as "unknown
        // template" on every later call. The participant builds one registry at startup for
        // exactly this, and shares it (issue #315, R10).
        let mut unnamed = Vec::new();
        for (id, label, package) in &added {
            // A component built against an earlier `contract.wit` lacks an export this host
            // calls, or exports one with an older signature, and fails to instantiate here. The
            // latest changes are the interface exports (#264, I-2: `instance-view`,
            // `instance-method` and the four `interface-*` ones), the `version` and `schema`
            // exports (the smart contract upgrading design, U1 and U2), `exercise-choice`'s `cid`
            // parameter (#284) and the `agreement` export. The error says so, rather than leaving
            // wasmtime's message to explain it. A version or schema that does not read is refused
            // here too.
            let identity = crate::interp::identity_of(&registry, *package).map_err(|e| anyhow!(
                "{label} could not be loaded as a contract component: {e:#}; a component built \
                 against an earlier contract.wit, such as one without the interface exports \
                 (`instance-view`, `instance-method`, `interface-*`), one without the `version` and \
                 `schema` exports, one whose `exercise-choice` export lacks the `cid` parameter or one \
                 without the `agreement` export, must be rebuilt"))?;
            let served = identity.module;
            match id {
                Some(id) if &served != id => return Err(anyhow!(
                    "{label} is configured as module {id}, but the component serves module {served}")),
                Some(_) => {}
                None => unnamed.push((served, *package)),
            }
        }
        let mut registry = std::sync::Arc::try_unwrap(registry).unwrap_or_else(|_| unreachable!("no clone outlives the check"));
        for (module, package) in unnamed {
            registry.modules.entry(module).or_default().push(package);
        }
        let registry = std::sync::Arc::new(registry);
        let mut lineages: HashMap<String, Vec<(PackageId, std::sync::Arc<altcanton_model::schema::Schema>)>> = HashMap::new();
        for (module, packages) in &registry.modules {
            for package in packages {
                // Read once per package per process, so the components already checked cost
                // a map lookup each.
                let identity = crate::interp::identity_of(&registry, *package)?;
                lineages.entry(module.clone()).or_default().push((*package, identity.schema));
            }
        }
        // The smart contract upgrading design, U3: the participant has the final say, as in
        // Canton, so the builds it loads for one module must form a lineage, each an upgrade of
        // the one below it, whoever ordered their vettings. A vetting can only name a build
        // loaded here, and the rules compose, so this covers every subset the topology vets. It
        // is stricter than Canton, which checks only the vetted lineage: a loaded build that is
        // no longer vetted must still fit. A verdict is a property of the packages, so it is
        // reached once per set of builds per process, as `identity_of` is.
        static CHECKED: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<Vec<PackageId>>>> =
            std::sync::OnceLock::new();
        let checked = CHECKED.get_or_init(Default::default);
        for (module, builds) in &lineages {
            let mut set: Vec<PackageId> = builds.iter().map(|(p, _)| *p).collect();
            set.sort();
            if builds.len() < 2 || checked.lock().expect("lineage cache lock poisoned").contains(&set) {
                continue;
            }
            altcanton_model::schema::check_lineage(builds.iter().map(|(_, s)| s.as_ref()))
                .map_err(|e| anyhow!("the builds configured for module {module} are no lineage: {e}"))?;
            checked.lock().expect("lineage cache lock poisoned").insert(set);
        }
        // #264, I9: an instance must be compiled against the interface its module declares. Every
        // component is loaded first, so the order of `--component` flags does not matter. An
        // instance whose interface module is not loaded passes here; an action that reaches it
        // then fails as a missing module.
        for builds in lineages.values() {
            for (package, schema) in builds {
                for (tpl, m, n) in schema.instances.keys() {
                    for (ipkg, ischema) in lineages.get(m).into_iter().flatten() {
                        altcanton_model::schema::check_instance(schema, tpl, m, n, ischema).map_err(|e| anyhow!(
                            "package {package} ({}) cannot load beside interface build {ipkg}: {e}", schema.module))?;
                    }
                }
            }
        }
        Ok(std::sync::Arc::try_unwrap(registry).unwrap_or_else(|_| unreachable!("no clone outlives the check")))
    }
    pub fn engine(&self) -> &Engine { &self.engine }
    pub fn linker(&self) -> &Linker<HostState> { &self.linker }
    /// The component a package names, if this registry loaded it.
    pub fn component(&self, package: &PackageId) -> Option<&Component> { self.components.get(package) }

    /// The package a module's new contracts are created under when no vetting decides:
    /// its one configured build. `None` for a module with none, or with several, because
    /// then only the topology's vettings say which one is new (design C4(b)).
    pub fn package_of(&self, module: &str) -> Option<PackageId> {
        match self.modules.get(module).map(Vec::as_slice) {
            Some([one]) => Some(*one),
            _ => None,
        }
    }

    /// Every build configured for `module`, in configuration order.
    pub fn packages_of(&self, module: &str) -> &[PackageId] {
        self.modules.get(module).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Every configured module and its builds.
    pub fn modules(&self) -> impl Iterator<Item = (&str, &[PackageId])> {
        self.modules.iter().map(|(m, ps)| (m.as_str(), ps.as_slice()))
    }

    /// The module a loaded package serves.
    pub fn module_of(&self, package: &PackageId) -> Option<&str> {
        self.modules.iter().find(|(_, ps)| ps.contains(package)).map(|(m, _)| m.as_str())
    }
}

/// A participant's one long-lived registry (issue #315, R10), shared by its apply loop, its
/// submission service and its package admin, and replaced whole when a package is uploaded.
///
/// **A request runs on the registry it started with.** [`Packages::current`] hands out the
/// registry in place at that moment, and [`Packages::replace`] swaps in the next one without
/// touching it, so a request in flight during an upload finishes on its own list and the next
/// request sees the new package. A registry is never changed in place.
#[derive(Clone)]
pub struct Packages {
    current: std::sync::Arc<std::sync::RwLock<std::sync::Arc<ComponentRegistry>>>,
}

impl Packages {
    pub fn new(registry: ComponentRegistry) -> Packages {
        Packages { current: std::sync::Arc::new(std::sync::RwLock::new(std::sync::Arc::new(registry))) }
    }

    /// The registry of `components`, read from files, as [`ComponentRegistry::new`] loads them.
    pub fn load(components: Vec<(String, std::path::PathBuf)>) -> anyhow::Result<Packages> {
        Ok(Packages::new(ComponentRegistry::new(components)?))
    }

    /// The registry in place now.
    pub fn current(&self) -> std::sync::Arc<ComponentRegistry> {
        self.current.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// Put `next` in place of the current registry. The caller built `next` from the current one
    /// ([`ComponentRegistry::with_component`]) and serializes its replacements, so none is lost.
    pub fn replace(&self, next: ComponentRegistry) {
        *self.current.write().unwrap_or_else(|e| e.into_inner()) = std::sync::Arc::new(next);
    }
}

/// [`Packages::load`] for a test or an example, which **panics** when a component is refused. A
/// binary loads its packages with [`Packages::load`] or from its store, and reports the refusal.
impl From<Vec<(String, std::path::PathBuf)>> for Packages {
    fn from(components: Vec<(String, std::path::PathBuf)>) -> Packages {
        Packages::load(components).unwrap_or_else(|e| panic!("loading the components: {e:#}"))
    }
}

/// Why no store could start.
pub enum StoreStart {
    /// Past `TRANSACTION_DEADLINE`. Wall time, so no verdict.
    Deadline,
    /// The fuel budget is all reserved. Deterministic, so a contract fault.
    Fuel(String),
}

/// A store for one export call. Errs when the transaction is past its deadline or
/// its fuel budget, before any guest code runs.
///
/// A fresh store per call, so no state carries from one call to the next (§6).
pub fn fresh_store(ctx: &InterpCtx, mode: Mode, authorizers: Vec<PartyId>)
    -> Result<Store<HostState>, StoreStart>
{
    let ticks = ctx.budget.ticks_left().ok_or(StoreStart::Deadline)?;
    let fuel = ctx.budget.reserve_fuel().map_err(StoreStart::Fuel)?;
    let limits = StoreLimitsBuilder::new()
        .memory_size(MAX_MEMORY_BYTES)
        .instances(MAX_INSTANCES)
        .memories(MAX_MEMORIES)
        .tables(MAX_TABLES)
        .table_elements(MAX_TABLE_ELEMENTS)
        .build();
    let mut store = Store::new(ctx.registry.engine(), HostState {
        ctx: ctx.clone(), mode, authorizers,
        limits: crate::limits::TxLimiter::new(limits, ctx.budget.clone()),
        fuel_given: fuel,
        handles: Vec::new(),
    });
    store.limiter(|s| &mut s.limits);
    store.set_fuel(fuel).expect("fuel enabled on engine");
    store.set_epoch_deadline(ticks);
    Ok(store)
}

/// Hands the fuel `store` did not spend back to its transaction. Called after every
/// export call, whatever the call returned: a nested exercise that rejects still
/// spent its fuel, and its caller may carry on.
pub fn refund(store: &Store<HostState>) {
    let left = store.get_fuel().expect("fuel enabled on engine");
    store.data().ctx.budget.refund_fuel(left.min(store.data().fuel_given));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cache that cannot open must leave the process running, slowly, rather
    /// than stop it. The directory here is relative, which wasmtime rejects
    /// before it touches the filesystem, so this reaches the arm without
    /// disturbing the environment the other tests share.
    #[test]
    fn a_cache_that_cannot_open_yields_none_rather_than_failing() {
        let mut config = CacheConfig::new();
        config.with_directory("this-path-is-relative");
        assert!(cache_or_warn(config).is_none());
    }
}
