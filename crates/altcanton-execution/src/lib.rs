//! Layer 2 WASM execution boundary: runs Rust→WASM contract components against
//! host-imported ledger operations and produces the Layer 1 `Transaction`.
//! See `docs/superpowers/specs/2026-07-04-altcanton-layer1-design.md` and
//! `docs/superpowers/specs/2026-07-11-altcanton-layer2-execution-boundary-design.md`.

pub mod admission;
pub mod builder;
pub mod conformance;
pub mod host;
pub mod interp;
pub mod limits;
pub mod store_reader;
pub mod reader;
#[cfg(feature = "testing")]
pub mod testing;
pub mod upgrade;
pub mod views;
pub mod wire;
