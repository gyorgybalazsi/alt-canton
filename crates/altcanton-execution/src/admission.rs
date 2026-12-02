//! The check a component passes before a participant will run it: the load-time half of Daml's
//! guarantees, as Daml-LF validation is for a Daml package (#215, D1).
//!
//! `rustc` and `altcanton-contract` make an honest author's mistakes compile errors, because a
//! guest is `no_std`. That binds only the author who uses them. This check binds every component,
//! whoever built it, so it is the guarantee and the compile errors are the convenience.
//!
//! A component is refused when it
//!
//! 1. imports anything but `alt:contract/ledger` and the aliases of its types a world's `use`
//!    makes. No WASI interface of any kind is linked, so a guest has no clock, no randomness, no
//!    stdio, no filesystem and no network to reach;
//! 2. uses a float, in a type or an instruction. Daml has no floating-point type at all;
//! 3. uses SIMD, which also rules out relaxed SIMD's per-platform results (safety report,
//!    finding 7); or
//! 4. uses threads, shared memory, atomics or the component model's async builtins, any of which
//!    lets a guest wait outside the fuel meter; or
//! 5. uses GC, whose collections run in the host, outside the fuel meter.
//!
//! Rules 2 to 4 are wasm features, so wasmparser's validator enforces them with those features
//! off. Rule 1 reads the outermost component's import section.

use std::fmt;
use wasmparser::{ComponentTypeRef, Parser, Payload, TypeBounds, Validator, WasmFeatures};

/// The one interface a guest may import, as the WIT package names it.
pub const LEDGER_IMPORT: &str = "alt:contract/ledger@0.1.0";

/// Why a component was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Rule 1: the import it named.
    Import(String),
    /// Rules 2 to 4, or a malformed component: wasmparser's message, which names the feature.
    Feature(String),
    /// The bytes are a core module, not a component.
    NotAComponent,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::Import(name) => write!(f,
                "imports {name}; a contract may import only {LEDGER_IMPORT}"),
            Refusal::Feature(msg) => write!(f,
                "uses a wasm feature a contract may not (floats, SIMD, threads or async): {msg}"),
            Refusal::NotAComponent => write!(f, "is a core module, not a component"),
        }
    }
}

impl std::error::Error for Refusal {}

/// The features a contract may use: wasmtime's defaults, less floats, SIMD, threads, GC and the
/// component model's async builtins.
pub fn features() -> WasmFeatures {
    let mut f = WasmFeatures::default();
    f.remove(WasmFeatures::FLOATS);
    f.remove(WasmFeatures::SATURATING_FLOAT_TO_INT);
    f.remove(WasmFeatures::SIMD);
    f.remove(WasmFeatures::RELAXED_SIMD);
    f.remove(WasmFeatures::THREADS);
    f.remove(WasmFeatures::SHARED_EVERYTHING_THREADS);
    f.remove(WasmFeatures::CM_ASYNC);
    f.remove(WasmFeatures::CM_ASYNC_STACKFUL);
    f.remove(WasmFeatures::CM_MORE_ASYNC_BUILTINS);
    f.remove(WasmFeatures::CM_THREADING);
    // GC's collections run in the host, outside the fuel meter, and no guest needs a GC heap.
    // `GC_TYPES` stays: it also carries `funcref`, which every indirect call's table holds.
    f.remove(WasmFeatures::GC);
    f
}

/// Admits `bytes` or says why not. Runs before wasmtime compiles anything.
pub fn admit(bytes: &[u8]) -> Result<(), Refusal> {
    if !wasmparser::Parser::is_component(bytes) {
        return Err(Refusal::NotAComponent);
    }
    // Every module or component, nested ones included, opens with a `Version` payload and
    // closes with `End`, so depth 1 is the outermost component. Imports below it are wiring
    // between the component's own parts, which the outer imports are the only source for.
    let mut depth = 0usize;
    for payload in Parser::new(0).parse_all(bytes) {
        match payload.map_err(|e| Refusal::Feature(e.to_string()))? {
            Payload::Version { .. } => depth += 1,
            Payload::End(_) => depth -= 1,
            Payload::ComponentImportSection(imports) if depth == 1 => {
                for import in imports {
                    let import = import.map_err(|e| Refusal::Feature(e.to_string()))?;
                    let name = import.name.full_name();
                    // A world's `use ledger.{code-ref, ...}` imports each type under its own name,
                    // bound equal to the ledger's. Any equality-bound type passes, whatever its
                    // name: it only restates a type, and the host supplies nothing for it. A
                    // resource type (`sub resource`) does not: it is a handle to something.
                    let alias = matches!(import.ty,
                        ComponentTypeRef::Type(TypeBounds::Eq(_)));
                    let ledger = name == LEDGER_IMPORT && import.name.implements.is_none();
                    if !(ledger || alias) {
                        return Err(Refusal::Import(name.into_owned()));
                    }
                }
            }
            _ => {}
        }
    }
    // The imports first, so a std component is refused for what it reaches rather than for the
    // async builtins std happens to use.
    Validator::new_with_features(features())
        .validate_all(bytes)
        .map_err(|e| Refusal::Feature(e.to_string()))?;
    Ok(())
}
