use crate::interp;
use crate::interp::InterpCtx;
use anyhow::anyhow;
use altcanton_model::PartyId;
use std::collections::HashMap;
use wasmtime::component::{bindgen, Component, HasSelf, Linker, ResourceTable};
use wasmtime::{Config, Engine, Store, StoreLimits, StoreLimitsBuilder};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

bindgen!({ path: "wit", world: "contract", imports: { default: trappable } });
// Task 1 CONFIRMED the generated import module is `alt::contract::ledger` (from WIT package
// `alt:contract`), and the world struct is `Contract`. `bindgen!` already defines `Contract`
// directly in this module, so only the `ledger` import module needs re-exporting.
pub use self::alt::contract::ledger;

pub const FUEL_PER_CALL: u64 = 100_000_000;
pub const MAX_MEMORY_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq)]
pub enum Mode { Update, Pure }

pub struct HostState {
    pub ctx: InterpCtx,
    pub mode: Mode,
    pub current_actors: Vec<PartyId>,
    pub limits: StoreLimits,
    pub wasi: WasiCtx,
    pub table: ResourceTable,
}

// SAFETY: `wasmtime_wasi::WasiView: Send` is a hard supertrait bound, but `InterpCtx` is
// deliberately `Rc`-based (single-threaded interpreter, see interp.rs) rather than `Arc`-based.
// `HostState` is created fresh per call by `fresh_store` and lives entirely on the thread that
// calls it (never moved to, shared with, or cloned across another OS thread, and wasmtime's sync
// APIs used here never spawn threads to drive the guest) so no `Rc` clone is ever touched from a
// second thread. This upholds `Rc`'s aliasing requirement despite the `Send` marker.
unsafe impl Send for HostState {}

// wasm32-wasip1 guests import WASI Preview 2; the host must satisfy it to instantiate them.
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
    fn create(&mut self, args: ledger::Payload) -> wasmtime::Result<String> {
        if self.mode == Mode::Pure {
            return Err(wasmtime::Error::msg("create() forbidden in pure/metadata context"));
        }
        let (code_ref, _choice, args) = crate::wire::payload_from_wit(args)
            .map_err(wasmtime::Error::msg)?;
        match interp::do_create(&self.ctx, &code_ref, args) {
            Ok(id) => Ok(id.0),
            Err(interp::ExErr::Reject(m)) => Err(wasmtime::Error::msg(m)),
            Err(interp::ExErr::Trap(e)) => Err(host_trap(e)),
            Err(interp::ExErr::NotFound(m)) => Err(wasmtime::Error::msg(m)),
            Err(interp::ExErr::MissingModule(m)) => Err(wasmtime::Error::msg(format!("unknown module: {m}"))),
        }
    }
    fn fetch(&mut self, cid: String) -> wasmtime::Result<Result<ledger::Payload, String>> {
        if self.mode == Mode::Pure {
            return Err(wasmtime::Error::msg("fetch() forbidden in pure/metadata context"));
        }
        let actors = self.current_actors.clone();
        match interp::do_fetch(&self.ctx, &cid, actors) {
            // The payload names the contract's own template, so the guest decodes a
            // value that says what it is.
            Ok((code_ref, fm)) => Ok(Ok(crate::wire::payload_to_wit(&code_ref, None, &fm)
                .map_err(wasmtime::Error::msg)?)),
            Err(interp::ExErr::Reject(m)) => Ok(Err(m)),
            Err(interp::ExErr::Trap(e)) => Err(host_trap(e)),
            Err(interp::ExErr::NotFound(m)) => Ok(Err(m)),
            Err(interp::ExErr::MissingModule(m)) => Err(wasmtime::Error::msg(format!("unknown module: {m}"))),
        }
    }
    fn exercise(&mut self, cid: String, choice: String, arg: ledger::Payload)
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
        match interp::run_exercise(&self.ctx, &cid, &claim, &choice, arg) {
            Ok(fm) => Ok(Ok(crate::wire::leaves_to_wit(&fm).map_err(wasmtime::Error::msg)?)),
            Err(interp::ExErr::Reject(m)) => Ok(Err(m)),
            Err(interp::ExErr::Trap(e)) => Err(host_trap(e)),
            Err(interp::ExErr::NotFound(m)) => Ok(Err(m)),
            Err(interp::ExErr::MissingModule(m)) => Err(wasmtime::Error::msg(format!("unknown module: {m}"))),
        }
    }
    fn log(&mut self, msg: String) -> wasmtime::Result<()> { eprintln!("[guest] {msg}"); Ok(()) }
}

pub struct ComponentRegistry {
    engine: Engine,
    linker: Linker<HostState>,
    components: HashMap<String, Component>,
}

impl ComponentRegistry {
    pub fn new(components: Vec<(String, std::path::PathBuf)>) -> anyhow::Result<Self> {
        let mut config = Config::new();
        config.consume_fuel(true);
        let engine = Engine::new(&config)?;
        let mut linker = Linker::new(&engine);
        // Sync host -> sync WASI linker, matching the Task 1 toolchain test.
        wasmtime_wasi::p2::add_to_linker_sync(&mut linker)?;
        Contract::add_to_linker::<_, HasSelf<_>>(&mut linker, |s| s)?;
        let mut map = HashMap::new();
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
            map.insert(id, Component::from_file(&engine, &path)?);
        }
        Ok(Self { engine, linker, components: map })
    }
    pub fn engine(&self) -> &Engine { &self.engine }
    pub fn linker(&self) -> &Linker<HostState> { &self.linker }
    pub fn get(&self, module: &str) -> anyhow::Result<&Component> {
        self.components.get(module).ok_or_else(|| anyhow!("unknown module: {module}"))
    }
}

pub fn fresh_store(ctx: &InterpCtx, mode: Mode, current_actors: Vec<PartyId>) -> Store<HostState> {
    // Deny-all WASI: the default builder grants no env/args/stdio/filesystem/network. Fresh ctx +
    // table per call preserves determinism (§6). If Task 10's determinism test ever shows
    // wasi:clocks/wasi:random leakage, inject fixed-clock + seeded-RNG overrides here.
    let mut store = Store::new(ctx.registry.engine(), HostState {
        ctx: ctx.clone(), mode, current_actors,
        limits: StoreLimitsBuilder::new().memory_size(MAX_MEMORY_BYTES).build(),
        wasi: WasiCtx::builder().build(),
        table: ResourceTable::new(),
    });
    store.limiter(|s| &mut s.limits);
    store.set_fuel(FUEL_PER_CALL).expect("fuel enabled on engine");
    store
}
