use wasmtime::component::{bindgen, Component, HasSelf, Linker};
use wasmtime::{Config, Engine, Store};

bindgen!({ path: "wit", world: "contract", imports: { default: async | trappable }, exports: { default: async } });

use alt::contract::ledger;

// The `counter` component is built `no_std` for `wasm32-unknown-unknown`, so it imports only
// `ledger`, and nothing else is linked: a component that needed WASI would fail to instantiate
// here. The store is async because the host's `ledger` imports are, so a guest's `fetch` can
// await the store.
struct S;
impl ledger::Host for S {
    async fn create(&mut self, _a: ledger::Payload) -> wasmtime::Result<String> { Err(wasmtime::Error::msg("no")) }
    async fn fetch(&mut self, _c: String) -> wasmtime::Result<Result<ledger::Payload, String>> { Err(wasmtime::Error::msg("no")) }
    async fn exercise(&mut self, _c: String, _ch: String, _a: ledger::Payload) -> wasmtime::Result<Result<ledger::Value, String>> { Err(wasmtime::Error::msg("no")) }
    async fn log(&mut self, _m: String) -> wasmtime::Result<()> { Ok(()) }
    async fn abort(&mut self, m: String) -> wasmtime::Result<()> { Err(wasmtime::Error::msg(m)) }
    async fn ledger_time(&mut self) -> wasmtime::Result<i64> { Err(wasmtime::Error::msg("no")) }
    async fn ledger_time_before(&mut self, _t: i64) -> wasmtime::Result<bool> { Err(wasmtime::Error::msg("no")) }
    async fn fetch_interface(&mut self, _c: String, _i: ledger::CodeRef) -> wasmtime::Result<Result<u32, String>> { Err(wasmtime::Error::msg("no")) }
    async fn exercise_interface(&mut self, _c: String, _i: ledger::CodeRef, _ch: String, _a: ledger::Value)
        -> wasmtime::Result<Result<ledger::Value, String>> { Err(wasmtime::Error::msg("no")) }
    async fn interface_view(&mut self, _h: u32) -> wasmtime::Result<Result<ledger::Value, String>> { Err(wasmtime::Error::msg("no")) }
    async fn call_method(&mut self, _h: u32, _m: String, _a: ledger::Value) -> wasmtime::Result<Result<ledger::Value, String>> {
        Err(wasmtime::Error::msg("no"))
    }
    async fn cast_interface(&mut self, _h: u32, _to: ledger::CodeRef) -> wasmtime::Result<Result<Option<u32>, String>> {
        Err(wasmtime::Error::msg("no"))
    }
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
    let mut store = Store::new(&engine, S);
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
        args: ledger::Value { nodes: vec![
            ledger::Node::Record(vec![("count".into(), 1), ("owner".into(), 2)]),
            ledger::Node::Int64(0),
            ledger::Node::Party("alice".into()),
        ] },
    };
    assert_eq!(bindings.call_signatories(&mut store, &counter, &ca).await.unwrap(), Ok(vec!["alice".to_string()]));
}
