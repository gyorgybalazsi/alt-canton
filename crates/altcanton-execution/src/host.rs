use crate::interp;
use crate::interp::InterpCtx;
use anyhow::anyhow;
use altcanton_model::PartyId;
use std::collections::HashMap;
use wasmtime::component::{bindgen, Component, HasSelf, Linker, ResourceTable};
use wasmtime::{Cache, CacheConfig, Config, Engine, Store, StoreLimitsBuilder};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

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
/// What every `wasi:random` call returns, cycled. Any fixed bytes do; what matters is
/// that every participant returns the same ones.
const FIXED_RANDOM: [u8; 8] = [0x9e, 0x37, 0x79, 0xb9, 0x7f, 0x4a, 0x7c, 0x15];

/// A clock that never moves. Contracts have no time (see `docs/contract-language.md`),
/// and a guest that reads the real clock makes a transaction that re-runs to something
/// else on every other participant (safety report, finding 1). Every read returns the
/// Unix epoch.
struct FrozenClock;
impl wasmtime_wasi::HostWallClock for FrozenClock {
    fn resolution(&self) -> std::time::Duration { std::time::Duration::from_secs(1) }
    fn now(&self) -> std::time::Duration { std::time::Duration::ZERO }
}
impl wasmtime_wasi::HostMonotonicClock for FrozenClock {
    fn resolution(&self) -> u64 { 1_000_000_000 }
    fn now(&self) -> u64 { 0 }
}

/// The guest's WASI context. The builder's defaults grant no environment, arguments,
/// stdio, filesystem or network, but they do grant the real wall clock, the real
/// monotonic clock and an OS-seeded RNG. Those three are replaced here. Rust's std
/// seeds every `HashMap` from `wasi:random`, so without the fixed RNG an author's
/// `HashMap` iterates in a different order on every run.
fn deterministic_wasi() -> WasiCtx {
    WasiCtx::builder()
        .wall_clock(FrozenClock)
        .monotonic_clock(FrozenClock)
        .secure_random(wasmtime_wasi::Deterministic::new(FIXED_RANDOM.to_vec()))
        .insecure_random(wasmtime_wasi::Deterministic::new(FIXED_RANDOM.to_vec()))
        .insecure_random_seed(u128::from_le_bytes([0x5a; 16]))
        .build()
}

#[derive(Clone, Copy, PartialEq)]
pub enum Mode { Update, Pure }

pub struct HostState {
    pub ctx: InterpCtx,
    pub mode: Mode,
    pub current_actors: Vec<PartyId>,
    pub limits: crate::limits::TxLimiter,
    /// The fuel this store was given, so its spend can be charged to the transaction.
    pub fuel_given: u64,
    pub wasi: WasiCtx,
    pub table: ResourceTable,
}

// `HostState` is `Send` on its own: `InterpCtx` is built on `Arc`, because WASI 0.3's async store
// lets the runtime move a guest call between workers at any await.

// wasm32-wasip3 guests import WASI 0.3 (and some 0.2) interfaces; the host must satisfy them to
// instantiate them.
impl WasiView for HostState {
    fn ctx(&mut self) -> WasiCtxView<'_> { WasiCtxView { ctx: &mut self.wasi, table: &mut self.table } }
}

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
// `ctx`/`current_actors`. `ExErr` mapping: `Reject` on create traps (create has no WIT error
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
        match interp::do_create(&self.ctx, &code_ref, args).await {
            Ok(id) => Ok(id.0),
            Err(interp::ExErr::Reject(m)) => Err(wasmtime::Error::msg(m)),
            Err(interp::ExErr::Trap(e)) => Err(host_trap(e)),
            Err(interp::ExErr::NotFound(m)) => Err(wasmtime::Error::msg(m)),
            Err(interp::ExErr::MissingModule(m)) => Err(wasmtime::Error::msg(format!("unknown module: {m}"))),
            // A trap, so the guest cannot carry on past it. The flag on the context
            // is already set, so the top level reports the store failure.
            Err(interp::ExErr::Store(m)) => Err(wasmtime::Error::msg(format!("contract store failed: {m}"))),
        }
    }
    async fn fetch(&mut self, cid: String) -> wasmtime::Result<Result<ledger::Payload, String>> {
        if self.mode == Mode::Pure {
            return Err(wasmtime::Error::msg("fetch() forbidden in pure/metadata context"));
        }
        let actors = self.current_actors.clone();
        match interp::do_fetch(&self.ctx, &cid, actors).await {
            // The payload names the contract's own template, so the guest decodes a
            // value that says what it is.
            Ok((code_ref, fm)) => Ok(Ok(crate::wire::payload_to_wit(&code_ref, None, &fm)
                .map_err(wasmtime::Error::msg)?)),
            Err(interp::ExErr::Reject(m)) => Ok(Err(m)),
            Err(interp::ExErr::Trap(e)) => Err(host_trap(e)),
            Err(interp::ExErr::NotFound(m)) => Ok(Err(m)),
            Err(interp::ExErr::MissingModule(m)) => Err(wasmtime::Error::msg(format!("unknown module: {m}"))),
            // A trap, so the guest cannot carry on past it. The flag on the context
            // is already set, so the top level reports the store failure.
            Err(interp::ExErr::Store(m)) => Err(wasmtime::Error::msg(format!("contract store failed: {m}"))),
        }
    }
    async fn exercise(&mut self, cid: String, choice: String, arg: ledger::Payload)
        -> wasmtime::Result<Result<Vec<ledger::Leaf>, String>>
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
        match interp::run_exercise(&self.ctx, &cid, &claim, &choice, arg).await {
            Ok(fm) => Ok(Ok(crate::wire::leaves_to_wit(&fm).map_err(wasmtime::Error::msg)?)),
            Err(interp::ExErr::Reject(m)) => Ok(Err(m)),
            Err(interp::ExErr::Trap(e)) => Err(host_trap(e)),
            Err(interp::ExErr::NotFound(m)) => Ok(Err(m)),
            Err(interp::ExErr::MissingModule(m)) => Err(wasmtime::Error::msg(format!("unknown module: {m}"))),
            // A trap, so the guest cannot carry on past it. The flag on the context
            // is already set, so the top level reports the store failure.
            Err(interp::ExErr::Store(m)) => Err(wasmtime::Error::msg(format!("contract store failed: {m}"))),
        }
    }
    /// A `tracing` event, so it joins the JSON stream and the caller's `node` span.
    /// Escaped, so a newline cannot forge a second line, cut to [`MAX_LOG_CHARS`], and
    /// at most `limits::MAX_LOG_LINES` per transaction, so a guest cannot flood the log.
    async fn log(&mut self, msg: String) -> wasmtime::Result<()> {
        // A count per transaction as well: a call costs the guest almost no fuel.
        if !self.ctx.budget.may_log() { return Ok(()); }
        let mut text: String = msg.chars().take(MAX_LOG_CHARS).collect::<String>()
            .escape_debug().to_string();
        if msg.chars().nth(MAX_LOG_CHARS).is_some() { text.push_str("..."); }
        // `text`, not `message`: the trailing literal is the event's message, and the
        // guest's words must not take the key a node's own events use.
        tracing::info!(target: "altcanton_guest", text = %text, "guest log");
        Ok(())
    }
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
    components: HashMap<String, Component>,
    /// Each module's package id: the SHA-256 of the component file it was loaded from.
    packages: HashMap<String, altcanton_model::PackageId>,
}

impl ComponentRegistry {
    /// One cache per process, and one worker thread with it. `Cache::new`
    /// spawns that thread, and `Interpreter::new` runs once per submitted
    /// request and once per delivered request, so a cache per registry would
    /// spawn a thread per request. Cloning a `Cache` shares the thread.
    fn shared_cache() -> Option<Cache> {
        static CACHE: std::sync::OnceLock<Option<Cache>> = std::sync::OnceLock::new();
        CACHE.get_or_init(|| cache_or_warn(CacheConfig::new())).clone()
    }

    pub fn new(components: Vec<(String, std::path::PathBuf)>) -> anyhow::Result<Self> {
        Self::new_with_cache(components, Self::shared_cache())
    }

    /// `new`, with the cache chosen by the caller. Tests use it to point at a
    /// directory of their own; nothing else should.
    pub fn new_with_cache(components: Vec<(String, std::path::PathBuf)>, cache: Option<Cache>)
        -> anyhow::Result<Self>
    {
        let mut config = Config::new();
        config.consume_fuel(true);
        // A wall-clock backstop per transaction (`limits::TRANSACTION_DEADLINE`).
        config.epoch_interruption(true);
        // Payloads forbid floats, but a guest can still compute with floats or SIMD
        // and store the result as an integer. Relaxed SIMD lowers to each platform's
        // native instructions by default, and NaN bit patterns are left as the
        // hardware makes them, so an x86-64 and an arm64 participant could compute
        // different results (safety report, finding 7). Both are pinned here.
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
        // WASI 0.3 makes the store async, so the WASI 0.2 linker is the async one too.
        wasmtime_wasi::p2::add_to_linker_async(&mut linker)?;
        // wasm32-wasip3 guests import WASI 0.3's interfaces as well.
        wasmtime_wasi::p3::add_to_linker(&mut linker)?;
        Contract::add_to_linker::<_, HasSelf<_>>(&mut linker, |s| s)?;
        let mut map = HashMap::new();
        let mut packages = HashMap::new();
        for (id, path) in components {
            // A duplicate module id used to overwrite silently, last one wins. Registering two
            // components under one name is a deployment fault, and the symptom is a contract-logic
            // rejection: every call to the shadowed package comes back "unknown template", as
            // though the guest had no such row. Cross-package work makes multi-component registries
            // the normal case, so this fails at startup where it can still be read.
            //
            // Its twin is still silent: nothing ties a registered id to the package the component
            // behind it actually serves, so a swapped path produces the same misleading symptom.
            // No WIT export names a component's package, so there is no cheap check here. Issue #37.
            if map.contains_key(&id) {
                return Err(anyhow!("module {id} is registered twice; each module needs one component"));
            }
            // The bytes are read once: their hash names the package, and the same bytes
            // are compiled, so the id cannot name a file that changed in between.
            let bytes = std::fs::read(&path)
                .map_err(|e| anyhow!("reading the component for module {id} at {}: {e}", path.display()))?;
            packages.insert(id.clone(), altcanton_model::PackageId::of_bytes(&bytes));
            map.insert(id, Component::from_binary(&engine, &bytes)?);
        }
        Ok(Self { engine, linker, components: map, packages })
    }
    pub fn engine(&self) -> &Engine { &self.engine }
    pub fn linker(&self) -> &Linker<HostState> { &self.linker }
    pub fn get(&self, module: &str) -> anyhow::Result<&Component> {
        self.components.get(module).ok_or_else(|| anyhow!("unknown module: {module}"))
    }

    /// The package a module's component was loaded from (design C1).
    pub fn package_of(&self, module: &str) -> Option<altcanton_model::PackageId> {
        self.packages.get(module).copied()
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
/// Fresh WASI context and table per call, so no state carries from one call to the
/// next (§6), and the WASI context is `deterministic_wasi`'s.
pub fn fresh_store(ctx: &InterpCtx, mode: Mode, current_actors: Vec<PartyId>)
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
        ctx: ctx.clone(), mode, current_actors,
        limits: crate::limits::TxLimiter::new(limits, ctx.budget.clone()),
        fuel_given: fuel,
        wasi: deterministic_wasi(),
        table: ResourceTable::new(),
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
