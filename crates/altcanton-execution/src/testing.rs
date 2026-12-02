//! Test support: the package each committed fixture is. A contract a test seeds by hand
//! has to name the build that created it, because the interpreter runs an existing
//! contract under its recorded package and refuses one the registry does not hold.

use altcanton_model::PackageId;

/// The path of the committed fixture for `module`, under this crate.
pub fn fixture_path(module: &str) -> String {
    format!("{}/tests/fixtures/{module}.wasm", env!("CARGO_MANIFEST_DIR"))
}

/// The package of the committed fixture for `module`: the hash of its bytes, as the
/// registry computes it at load. Panics naming the path when the fixture is missing.
pub fn fixture_package(module: &str) -> PackageId {
    let path = fixture_path(module);
    PackageId::of_bytes(&std::fs::read(&path).unwrap_or_else(|e| panic!("reading {path}: {e}")))
}
