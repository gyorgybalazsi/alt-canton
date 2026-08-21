use wasmtime::component::{bindgen, Component, HasSelf, Linker, ResourceTable};
use wasmtime::{Config, Engine, Store};
use wasmtime_wasi::{WasiCtx, WasiCtxView, WasiView};

bindgen!({ path: "wit", world: "contract", imports: { default: trappable } });

use alt::contract::ledger;

// The `counter` component is built from a `wasm32-wasip1` core module via
// `cargo component`. Even though our WIT world only imports `ledger`, the
// component's adapted core module still references WASI Preview1 syscalls
// (translated to Preview2 `wasi:cli`/`wasi:filesystem`/`wasi:io`/`wasi:clocks`
// imports) from the Rust wasm32-wasip1 std runtime's startup path, so the
// linker must also provide a WASI implementation or instantiation fails.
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
    fn create(&mut self, _c: ledger::CodeRef, _a: Vec<u8>) -> wasmtime::Result<String> { Err(wasmtime::Error::msg("no")) }
    fn fetch(&mut self, _c: String) -> wasmtime::Result<Result<Vec<u8>, String>> { Err(wasmtime::Error::msg("no")) }
    fn exercise(&mut self, _c: String, _ch: String, _a: Vec<u8>) -> wasmtime::Result<Result<Vec<u8>, String>> { Err(wasmtime::Error::msg("no")) }
    fn log(&mut self, _m: String) -> wasmtime::Result<()> { Ok(()) }
}

#[test]
fn loads_component_and_calls_consuming() {
    let mut config = Config::new();
    config.consume_fuel(true);
    let engine = Engine::new(&config).unwrap();
    let component = Component::from_file(&engine, "tests/fixtures/counter.wasm").unwrap();
    let mut linker = Linker::new(&engine);
    Contract::add_to_linker::<_, HasSelf<_>>(&mut linker, |s| s).unwrap();
    wasmtime_wasi::p2::add_to_linker_sync(&mut linker).unwrap();
    let mut store = Store::new(&engine, S { wasi: WasiCtx::builder().build(), table: ResourceTable::new() });
    store.set_fuel(100_000_000).unwrap();
    let bindings = Contract::instantiate(&mut store, &component, &linker).unwrap();
    // This file carries its own `bindgen!`, so its `CodeRef` is a distinct type
    // from the host crate's and `wire::to_wit` does not apply. Built inline.
    let counter = ledger::CodeRef { module: "counter".into(), name: "Counter".into() };
    assert_eq!(bindings.call_consuming(&mut store, &counter, "Increment").unwrap(), Ok(true));
    // The only assertion in the suite that reads the error channel on the real
    // compiled component, rather than on the in-crate macro tests.
    let err = bindings.call_consuming(&mut store, &counter, "Nope").unwrap().unwrap_err();
    assert!(err.contains("Nope"), "message should name the choice, got: {err}");
    let ca = serde_json::to_vec(&serde_json::json!({"owner":"alice","count":0})).unwrap();
    assert_eq!(bindings.call_signatories(&mut store, &counter, &ca).unwrap(), Ok(vec!["alice".to_string()]));
}
