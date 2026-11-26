use wasmtime::component::{bindgen, Component, HasSelf, Linker, ResourceTable};
use wasmtime::{Config, Engine, Store};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

bindgen!({ path: "wit", world: "contract", imports: { default: async | trappable }, exports: { default: async } });

use alt::contract::ledger;

// The `counter` component is built for `wasm32-wasip3` with plain `cargo build`.
// Even though our WIT world only imports `ledger`, the Rust std runtime's startup
// path imports WASI interfaces (`wasi:cli` among them, at 0.3), so the linker must
// also provide a WASI implementation or instantiation fails. WASI 0.3 is async,
// which makes the store, the imports and the calls async too.
struct S {
    wasi: WasiCtx,
    table: ResourceTable,
}
impl WasiView for S {
    fn ctx(&mut self) -> WasiCtxView<'_> {
        WasiCtxView { ctx: &mut self.wasi, table: &mut self.table }
    }
}
impl ledger::Host for S {
    async fn create(&mut self, _a: ledger::Payload) -> wasmtime::Result<String> { Err(wasmtime::Error::msg("no")) }
    async fn fetch(&mut self, _c: String) -> wasmtime::Result<Result<ledger::Payload, String>> { Err(wasmtime::Error::msg("no")) }
    async fn exercise(&mut self, _c: String, _ch: String, _a: ledger::Payload) -> wasmtime::Result<Result<Vec<ledger::Leaf>, String>> { Err(wasmtime::Error::msg("no")) }
    async fn log(&mut self, _m: String) -> wasmtime::Result<()> { Ok(()) }
}

#[test]
fn loads_component_and_calls_consuming() { pollster::block_on(run()) }

async fn run() {
    let mut config = Config::new();
    config.consume_fuel(true);
    let engine = Engine::new(&config).unwrap();
    let component = Component::from_file(&engine, "tests/fixtures/counter.wasm").unwrap();
    let mut linker = Linker::new(&engine);
    Contract::add_to_linker::<_, HasSelf<_>>(&mut linker, |s| s).unwrap();
    wasmtime_wasi::p2::add_to_linker_async(&mut linker).unwrap();
    wasmtime_wasi::p3::add_to_linker(&mut linker).unwrap();
    let mut store = Store::new(&engine, S { wasi: WasiCtx::builder().build(), table: ResourceTable::new() });
    store.set_fuel(100_000_000).unwrap();
    let bindings = Contract::instantiate_async(&mut store, &component, &linker).await.unwrap();
    // This file carries its own `bindgen!`, so its `CodeRef` is a distinct type
    // from the host crate's and `wire::to_wit` does not apply. Built inline.
    let counter = ledger::CodeRef { module: "counter".into(), name: "Counter".into() };
    assert_eq!(bindings.call_consuming(&mut store, &counter, "Increment").await.unwrap(), Ok(true));
    // The only assertion in the suite that reads the error channel on the real
    // compiled component, rather than on the in-crate macro tests.
    let err = bindings.call_consuming(&mut store, &counter, "Nope").await.unwrap().unwrap_err();
    assert!(err.contains("Nope"), "message should name the choice, got: {err}");
    // This file carries its own `bindgen!`, so its WIT types are distinct from the
    // host crate's and the payload is built by hand.
    let ca = ledger::Payload {
        code: counter.clone(),
        choice: None,
        leaves: vec![
            ledger::Leaf { path: "owner".into(), val: ledger::Scalar::Text("alice".into()) },
            ledger::Leaf { path: "count".into(), val: ledger::Scalar::Num(0) },
        ],
    };
    assert_eq!(bindings.call_signatories(&mut store, &counter, &ca).await.unwrap(), Ok(vec!["alice".to_string()]));
}
