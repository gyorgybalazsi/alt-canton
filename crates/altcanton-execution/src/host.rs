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

// `Contract::add_to_linker` requires `HostState: ledger::Host` to resolve the `ledger` import at
// link time, but Task 5 only drives Pure-mode calls (`signatories`/`observers`/`controllers`/
// `choice-observers`/`consuming`/`precond`), which must not call back into the ledger at all.
// This stub traps if a guest ever does so; Task 6 replaces these bodies with real Update-mode
// dispatch (create/fetch/exercise against `ctx`/`current_actors`).
impl ledger::Host for HostState {
    fn create(&mut self, _code_ref: String, _args: Vec<u8>) -> wasmtime::Result<String> {
        Err(wasmtime::Error::msg("ledger.create is not available in pure mode"))
    }
    fn fetch(&mut self, _cid: String) -> wasmtime::Result<Result<Vec<u8>, String>> {
        Err(wasmtime::Error::msg("ledger.fetch is not available in pure mode"))
    }
    fn exercise(&mut self, _cid: String, _choice: String, _arg: Vec<u8>) -> wasmtime::Result<Result<Vec<u8>, String>> {
        Err(wasmtime::Error::msg("ledger.exercise is not available in pure mode"))
    }
    fn log(&mut self, _msg: String) -> wasmtime::Result<()> { Ok(()) }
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
