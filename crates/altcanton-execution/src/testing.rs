//! Test support: the package each committed fixture is. A contract a test seeds by hand
//! has to name the build that created it, because the interpreter runs an existing
//! contract under its recorded package and refuses one the registry does not hold.

use altcanton_model::{PackageId, SourceId};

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

/// A stand-in source id for the committed fixture of `module`, distinct per module and never
/// all zeros. It names no real bundle: a test vets a fixture without rebuilding it, which is the
/// bypass the overflow guarantee design accepts, and the fold asks only that a source be named.
/// `altcanton-bundle verify` and CI's `fixtures` job are what tie the fixtures to their source.
pub fn fixture_source(module: &str) -> SourceId {
    SourceId::of_files(&[("stand-in fixture source".to_string(), module.as_bytes().to_vec())])
}

/// The version every committed fixture in [`FIXTURE_MODULES`] declares (the smart contract
/// upgrading design, U1): each guest's `guest!` or `module!` says `1.0.0`. `token_1_1`, `token`'s
/// 1.1.0 for the upgrade tests (U4, U5), is not among them.
pub fn fixture_version(_module: &str) -> altcanton_model::schema::Version {
    altcanton_model::schema::Version::parse("1.0.0").expect("a version")
}

/// The modules of the nine committed component fixtures. `asset` and `iface_probe` are
/// interface modules (#264).
pub const FIXTURE_MODULES: [&str; 9] =
    ["asset", "counter", "disclosure", "iface_probe", "iou", "market", "probes", "ticket", "token"];

/// `topology` with every member it holds at its head vetting every committed fixture from
/// genesis (code identity C5). A participant creates only under a build its topology says it
/// vetted, and a recipient rejects a package its informees' hosts never vetted, so a test that
/// submits through a participant starts from this.
pub fn vet_fixtures(topology: altcanton_model::Topology) -> altcanton_model::Topology {
    let members: Vec<String> = topology.members(u64::MAX).into_keys().collect();
    let mut t = topology;
    for member in &members {
        for module in FIXTURE_MODULES {
            t = t.with_vetting(member, module, fixture_package(module), fixture_version(module),
                fixture_source(module));
        }
    }
    t
}
