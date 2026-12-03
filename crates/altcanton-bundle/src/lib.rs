//! A package's source bundle and the pinned recipe that rebuilds it (the overflow guarantee
//! design, O2).
//!
//! A bundle is a directory that builds one guest with no network and no file outside it: the
//! guest crate and every path crate it builds against, at the paths they have in this repository,
//! the contract WIT, a workspace manifest naming only those crates, the repository's toolchain
//! pin, a `Cargo.lock` cut down from the root one, and every registry dependency vendored. Its
//! hash is [`SourceId::of_files`] over every file in it.
//!
//! [`build`] rebuilds a bundle under [`RECIPE`]. The recipe is `just build-contracts`'s:
//! `wasm32-unknown-unknown`, the toolchain's `wasm-component-ld`, `overflow-checks`, symbols
//! stripped, and the paths that end up in panic locations remapped. Three trees are remapped. The
//! vendored sources go to the registry path a normal build writes, so a bundle build and a
//! `build-contracts` build of the same source give the same bytes. The `rust-src` sysroot goes to
//! `/rustc/<commit>`, as in `build-contracts`. The workspace's own crates need no remap, because
//! cargo hands rustc their paths relative to the workspace root, and a bundle keeps them.
//!
//! A bundle comes from whoever publishes the package, so [`build`] trusts no file in it that steers
//! the build rather than being built. The toolchain pin, the workspace manifest and the source
//! replacement must be the ones [`pack`] writes from this repository, which this tool carries from
//! its own build. Every registry package the lockfile pins must be pinned, with its checksum, by
//! this repository's `Cargo.lock`, and the vendored sources must equal what `cargo vendor` fetches
//! for that lockfile. Cargo runs with its environment cleared and an empty `CARGO_HOME`, and
//! refuses to start under a directory that holds a cargo config of its own. What is left for the
//! publisher to choose is the guest's source and its path crates, which an operator reads.

use altcanton_model::{PackageId, SourceId};
use anyhow::{anyhow, bail, ensure, Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The recipe a bundle names. A toolchain bump or a change to the flags below is a new recipe, so
/// a bundle keeps rebuilding the way it was built.
pub const RECIPE: &str = "altcanton-wasm-1";

/// Where a normal build's registry sources sit after `build-contracts` remaps `CARGO_HOME` to
/// `/cargo`. The vendored copies are remapped here.
const REGISTRY_SRC: &str = "/cargo/registry/src/index.crates.io-1949cf8c6b5b557f";

/// The contract world every guest's `wit_bindgen::generate!` reads, by a path relative to it.
pub const WIT: &str = "crates/altcanton-execution/wit";

/// The file that names the recipe and the package, so `build` needs no argument but the bundle.
const MANIFEST: &str = "BUNDLE";

const TARGET: &str = "wasm32-unknown-unknown";

/// This repository's toolchain pin, root manifest and lockfile, as the tool was built from them. A
/// bundle verifies only with a tool built from the same three, which is what makes the recipe
/// the tool's rather than the publisher's.
const PIN: &str = include_str!("../../../rust-toolchain.toml");
const ROOT_MANIFEST: &str = include_str!("../../../Cargo.toml");
const ROOT_LOCK: &str = include_str!("../../../Cargo.lock");

include!(concat!(env!("OUT_DIR"), "/platform.rs"));

/// The source replacement that points cargo at the vendored copies.
const VENDOR_CONFIG: &str =
    "[source.crates-io]\nreplace-with = \"vendored-sources\"\n\n[source.vendored-sources]\ndirectory = \"vendor\"\n";

/// The variables a build keeps. Every other one goes, `CARGO_*` and `RUSTFLAGS` among them, and
/// `CARGO_HOME` points at an empty directory, so no setting outside the recipe reaches cargo.
/// The rest are what the host's own linker needs for build scripts and proc macros on macOS and
/// Windows; none of them reaches a `wasm32-unknown-unknown` compile.
const KEPT_ENV: &[&str] = &["PATH", "HOME", "RUSTUP_HOME", "TMPDIR", "LANG", "SDKROOT", "DEVELOPER_DIR",
    "SYSTEMROOT", "TEMP", "TMP", "USERPROFILE", "LIB", "LIBPATH", "INCLUDE"];

/// Variables that would change the build behind the recipe's back. `RUSTUP_TOOLCHAIN` goes too,
/// so rustup reads the bundle's own `rust-toolchain.toml`.
const HIDDEN_ENV: &[&str] = &["RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS", "CARGO_BUILD_RUSTFLAGS",
    "RUSTC_WRAPPER", "CARGO_BUILD_RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_TARGET_DIR",
    "CARGO_BUILD_TARGET_DIR", "CARGO_BUILD_TARGET", "RUSTUP_TOOLCHAIN", "RUSTC"];

fn cargo(dir: &Path) -> Command {
    let mut c = Command::new("cargo");
    c.current_dir(dir);
    for v in HIDDEN_ENV { c.env_remove(v); }
    c
}

fn run(mut c: Command, what: &str) -> Result<Vec<u8>> {
    let out = c.output().with_context(|| format!("{what}: cannot start"))?;
    ensure!(out.status.success(), "{what} failed: {}", String::from_utf8_lossy(&out.stderr).trim_end());
    Ok(out.stdout)
}

/// The workspace directories, relative to the root, of `package` and of every path crate it
/// builds against: normal and build dependencies, not dev ones.
pub fn closure(repo: &Path, package: &str) -> Result<BTreeSet<String>> {
    let mut c = cargo(repo);
    c.args(["metadata", "--format-version", "1", "--locked"]);
    let meta: serde_json::Value = serde_json::from_slice(&run(c, "cargo metadata")?)?;
    let root = meta["workspace_root"].as_str().ok_or_else(|| anyhow!("no workspace_root"))?;
    let packages = meta["packages"].as_array().ok_or_else(|| anyhow!("no packages"))?;
    let by_id: BTreeMap<&str, &serde_json::Value> =
        packages.iter().filter_map(|p| Some((p["id"].as_str()?, p))).collect();
    let start = packages.iter().find(|p| p["name"] == package && p["source"].is_null())
        .ok_or_else(|| anyhow!("{package} is not a path package of this workspace"))?["id"]
        .as_str().unwrap_or_default().to_string();
    let nodes: BTreeMap<&str, &serde_json::Value> = meta["resolve"]["nodes"].as_array()
        .ok_or_else(|| anyhow!("no resolve graph"))?.iter()
        .filter_map(|n| Some((n["id"].as_str()?, n))).collect();
    let (mut seen, mut todo, mut dirs) = (BTreeSet::new(), vec![start], BTreeSet::new());
    while let Some(id) = todo.pop() {
        if !seen.insert(id.clone()) { continue; }
        let p = by_id.get(id.as_str()).ok_or_else(|| anyhow!("unknown package {id}"))?;
        if !p["source"].is_null() { continue; }
        let manifest = Path::new(p["manifest_path"].as_str().unwrap_or_default());
        let dir = manifest.parent().and_then(|d| d.strip_prefix(root).ok())
            .ok_or_else(|| anyhow!("{} sits outside the workspace", manifest.display()))?;
        dirs.insert(slash(dir)?);
        for dep in nodes.get(id.as_str()).and_then(|n| n["deps"].as_array()).into_iter().flatten() {
            let kinds = dep["dep_kinds"].as_array().cloned().unwrap_or_default();
            if kinds.iter().any(|k| k["kind"].is_null() || k["kind"] == "build") {
                todo.push(dep["pkg"].as_str().unwrap_or_default().to_string());
            }
        }
    }
    Ok(dirs)
}

fn slash(p: &Path) -> Result<String> {
    let parts: Option<Vec<&str>> = p.components().map(|c| c.as_os_str().to_str()).collect();
    Ok(parts.ok_or_else(|| anyhow!("{} is not UTF-8", p.display()))?.join("/"))
}

/// The bundle's workspace manifest: the root's, with `members` cut to `dirs`. Every other table
/// (`[workspace.package]`, `[workspace.dependencies]`, any profile or patch) is kept as written,
/// because a member inherits from the first two and the others change the build.
pub fn workspace_manifest(root: &str, dirs: &BTreeSet<String>) -> Result<String> {
    let mut sections: Vec<(String, String)> = Vec::new();
    for line in root.lines() {
        if line.starts_with('[') { sections.push((line.trim().to_string(), String::new())); }
        else if let Some((_, body)) = sections.last_mut() { body.push_str(line); body.push('\n'); }
        else if !line.trim().is_empty() && !line.trim_start().starts_with('#') {
            bail!("the root manifest has a key before its first table: {line}");
        }
    }
    let ws = sections.iter().find(|(h, _)| h == "[workspace]")
        .ok_or_else(|| anyhow!("the root manifest has no [workspace] table"))?;
    let resolver = ws.1.lines().find_map(|l| l.trim().strip_prefix("resolver"))
        .map(|r| r.trim().trim_start_matches('=').trim().to_string());
    let mut out = String::from("[workspace]\n");
    if let Some(r) = resolver { out.push_str(&format!("resolver = {r}\n")); }
    out.push_str("members = [\n");
    for d in dirs { out.push_str(&format!("    \"{d}\",\n")); }
    out.push_str("]\n");
    for (header, body) in sections.iter().filter(|(h, _)| h != "[workspace]") {
        out.push('\n');
        out.push_str(header);
        out.push('\n');
        out.push_str(body.trim_end_matches('\n'));
        out.push('\n');
    }
    Ok(out)
}

/// Every `(name, version)` a lockfile pins.
pub fn locked(lock: &str) -> BTreeSet<(String, String)> {
    let mut out = BTreeSet::new();
    let mut name = None;
    for line in lock.lines() {
        if let Some(n) = line.strip_prefix("name = ") { name = Some(n.trim_matches('"').to_string()); }
        if let Some(v) = line.strip_prefix("version = ")
            && let Some(n) = name.take()
        {
            out.insert((n, v.trim_matches('"').to_string()));
        }
    }
    out
}

/// Writes the bundle for `package` into `out`, which must not exist, and returns its hash.
/// Vendoring reads the registry, from cargo's cache when it holds every crate.
pub fn pack(repo: &Path, package: &str, out: &Path) -> Result<SourceId> {
    ensure!(!out.exists(), "{} already exists", out.display());
    let dirs = closure(repo, package)?;
    let mut tracked = dirs.clone();
    tracked.insert(WIT.to_string());
    std::fs::create_dir_all(out)?;
    for dir in &tracked {
        let mut git = Command::new("git");
        git.current_dir(repo).args(["ls-files", "-z", "--"]).arg(dir);
        let files = run(git, "git ls-files")?;
        let files: Vec<&[u8]> = files.split(|b| *b == 0).filter(|f| !f.is_empty()).collect();
        ensure!(!files.is_empty(), "git tracks no file under {dir}");
        for f in files {
            let rel = std::str::from_utf8(f)?;
            let to = out.join(rel);
            std::fs::create_dir_all(to.parent().unwrap_or(out))?;
            std::fs::copy(repo.join(rel), &to).with_context(|| format!("copying {rel}"))?;
        }
    }
    std::fs::copy(repo.join("rust-toolchain.toml"), out.join("rust-toolchain.toml"))?;
    let root = std::fs::read_to_string(repo.join("Cargo.toml"))?;
    std::fs::write(out.join("Cargo.toml"), workspace_manifest(&root, &dirs)?)?;
    let root_lock = std::fs::read_to_string(repo.join("Cargo.lock"))?;
    std::fs::write(out.join("Cargo.lock"), &root_lock)?;
    // Cargo drops the entries no member needs and changes no version, because every one it keeps
    // is pinned. The check below makes sure of the second half.
    let mut prune = cargo(out);
    prune.args(["metadata", "--format-version", "1", "--offline"]);
    run(prune, "pruning Cargo.lock")?;
    let extra: Vec<_> = locked(&std::fs::read_to_string(out.join("Cargo.lock"))?)
        .difference(&locked(&root_lock)).cloned().collect();
    ensure!(extra.is_empty(), "pruning Cargo.lock resolved versions the root lock does not pin: {extra:?}");
    let mut vendor = cargo(out);
    vendor.args(["vendor", "--versioned-dirs", "--locked", "vendor"]);
    run(vendor, "cargo vendor")?;
    std::fs::create_dir_all(out.join(".cargo"))?;
    std::fs::write(out.join(".cargo/config.toml"), VENDOR_CONFIG)?;
    std::fs::write(out.join(MANIFEST), format!("recipe = \"{RECIPE}\"\npackage = \"{package}\"\n"))?;
    source_of(out)
}

/// Every file under `dir`, as (relative path with `/` separators, contents). A symlink is refused:
/// what it points at would sit outside the bundle's hash.
pub fn files(dir: &Path) -> Result<Vec<(String, Vec<u8>)>> {
    let mut out = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(&d).with_context(|| format!("reading {}", d.display()))? {
            let e = e?;
            let t = e.file_type()?;
            ensure!(!t.is_symlink(), "{} is a symlink", e.path().display());
            if t.is_dir() { todo.push(e.path()); continue; }
            let rel = slash(e.path().strip_prefix(dir)?)?;
            out.push((rel, std::fs::read(e.path())?));
        }
    }
    // Two paths that differ only in case are one file on a case-insensitive file system, so the
    // bundle would build differently there from what its hash names.
    let mut folded = BTreeSet::new();
    for (rel, _) in &out {
        ensure!(folded.insert(rel.to_lowercase()), "{rel} differs from another path only in case");
    }
    Ok(out)
}

/// The members a workspace manifest written by [`workspace_manifest`] lists.
fn members(manifest: &str) -> Result<BTreeSet<String>> {
    let start = manifest.find("\nmembers = [\n").ok_or_else(|| anyhow!("the bundle's Cargo.toml lists no members"))?;
    let body = &manifest[start + "\nmembers = [\n".len()..];
    let end = body.find("\n]").ok_or_else(|| anyhow!("the bundle's members list is not closed"))?;
    body[..end].lines().map(|l| l.trim().strip_prefix('"').and_then(|l| l.strip_suffix("\","))
        .map(String::from).ok_or_else(|| anyhow!("the bundle's members list holds {l}"))).collect()
}

/// Every registry package a lockfile pins: name, version, source and checksum. A package with a
/// source and no checksum is refused rather than left out.
fn registry_pins(lock: &str) -> Result<BTreeSet<[String; 4]>> {
    let mut out = BTreeSet::new();
    for block in lock.split("[[package]]").skip(1) {
        let field = |k: &str| block.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix(" = "))
            .map(|v| v.trim_matches('"').to_string());
        let Some(source) = field("source") else { continue };
        let name = field("name").ok_or_else(|| anyhow!("a Cargo.lock package names no name"))?;
        let (version, checksum) = (field("version"), field("checksum"));
        let (Some(version), Some(checksum)) = (version, checksum)
            else { bail!("Cargo.lock pins {name} from {source} with no version or no checksum") };
        out.insert([name, version, source, checksum]);
    }
    Ok(out)
}

/// Refuses a bundle whose platform crates or WIT differ from the ones this tool was built with,
/// or whose own crates run code at build time. The platform is what every guest builds against
/// and no publisher writes, so an operator vetting a package reads the guest's crates and not it;
/// a changed copy would change the build unseen. A build script or a proc macro of the
/// publisher's would run at build time, where it can overwrite the artifact `verify` reads.
pub fn check_platform(bundle: &Path) -> Result<()> {
    let want: BTreeMap<&str, [u8; 32]> = PLATFORM_FILES.iter().copied().collect();
    let mut have = BTreeMap::new();
    for (rel, bytes) in files(bundle)? {
        if rel.starts_with("vendor/") { continue; }
        if PLATFORM_DIRS.iter().any(|d| rel.starts_with(&format!("{d}/"))) {
            have.insert(rel, <[u8; 32]>::from(<sha2::Sha256 as sha2::Digest>::digest(&bytes)));
            continue;
        }
        ensure!(!rel.starts_with("crates/"), "the bundle holds {rel}, under crates/ but in no platform crate");
        let name = rel.rsplit('/').next().unwrap_or_default();
        ensure!(name != "build.rs", "the bundle's {rel} is a build script, which would run at build time");
        if name == "Cargo.toml" && rel.contains('/') {
            let text = String::from_utf8_lossy(&bytes);
            for line in text.lines().map(str::trim) {
                let key = line.split('=').next().unwrap_or_default().trim();
                ensure!(key != "build" && !key.ends_with(".build") && !line.contains("proc-macro") && !line.contains("proc_macro"),
                    "the bundle's {rel} declares a build script or a proc macro: {line}");
            }
        }
    }
    let differ: Vec<&str> = want.keys().copied().filter(|k| have.get(*k) != want.get(k))
        .chain(have.keys().map(String::as_str).filter(|k| !want.contains_key(k))).collect();
    ensure!(differ.is_empty(), "the bundle's platform files are not the ones this tool was built with: {differ:?}");
    Ok(())
}

/// Refuses a bundle whose build-steering files are not the ones [`pack`] writes from this
/// repository, or whose lockfile pins a registry package this repository's does not.
pub fn check_steering(bundle: &Path) -> Result<()> {
    let read = |rel: &str| std::fs::read_to_string(bundle.join(rel)).with_context(|| format!("the bundle has no {rel}"));
    ensure!(read("rust-toolchain.toml")? == PIN, "the bundle's rust-toolchain.toml is not this repository's pin");
    ensure!(!bundle.join("rust-toolchain").exists(), "the bundle holds a rust-toolchain file, which rustup would read first");
    let manifest = read("Cargo.toml")?;
    ensure!(manifest == workspace_manifest(ROOT_MANIFEST, &members(&manifest)?)?,
        "the bundle's Cargo.toml is not this repository's, cut to its members");
    ensure!(read(".cargo/config.toml")? == VENDOR_CONFIG, "the bundle's .cargo/config.toml is not the source replacement pack writes");
    ensure!(!bundle.join(".cargo/config").exists(), "the bundle holds a .cargo/config, which cargo would also read");
    let foreign: Vec<_> = registry_pins(&read("Cargo.lock")?)?.difference(&registry_pins(ROOT_LOCK)?)
        .map(|[n, v, ..]| format!("{n} {v}")).collect();
    ensure!(foreign.is_empty(), "the bundle's Cargo.lock pins registry packages this repository's does not, or with other checksums: {foreign:?}");
    Ok(())
}

/// The bundle's hash: [`SourceId::of_files`] over every file in it.
pub fn source_of(dir: &Path) -> Result<SourceId> { Ok(SourceId::of_files(&files(dir)?)) }

/// The recipe and the package a bundle names.
pub fn manifest(dir: &Path) -> Result<(String, String)> {
    let text = std::fs::read_to_string(dir.join(MANIFEST)).with_context(|| format!("{} has no {MANIFEST}", dir.display()))?;
    let field = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)?.trim().strip_prefix('=')
        .map(|v| v.trim().trim_matches('"').to_string()));
    Ok((field("recipe").ok_or_else(|| anyhow!("{MANIFEST} names no recipe"))?,
        field("package").ok_or_else(|| anyhow!("{MANIFEST} names no package"))?))
}

/// Copies every file under `from` but those under a top-level directory in `skip`.
fn copy_tree(from: &Path, to: &Path, skip: &[&str]) -> Result<()> {
    for (rel, bytes) in files(from)? {
        if skip.iter().any(|d| rel.starts_with(&format!("{d}/"))) { continue; }
        let p = to.join(&rel);
        std::fs::create_dir_all(p.parent().unwrap_or(to))?;
        std::fs::write(p, bytes)?;
    }
    Ok(())
}

/// A command with its environment cleared to [`KEPT_ENV`] and `CARGO_HOME` set to `cargo_home`.
fn clean(program: &str, dir: &Path, cargo_home: &Path) -> Command {
    let mut c = Command::new(program);
    c.current_dir(dir).env_clear().env("CARGO_HOME", cargo_home);
    for k in KEPT_ENV {
        if let Some(v) = std::env::var_os(k) { c.env(k, v); }
    }
    c
}

/// Rebuilds the bundle in `scratch`, which must not exist, and returns the component's bytes.
///
/// The bundle is checked ([`check_steering`]) and copied without its `vendor/` and `.cargo/`. The
/// vendored sources are fetched again for its lockfile, from cargo's cache or the registry, and
/// must equal the bundle's, so its hash still names what was built. The copy, and not the
/// bundle, is built, into a target directory outside it, so nothing left in the bundle or edited
/// in it later reaches the build.
pub fn build(bundle: &Path, scratch: &Path) -> Result<Vec<u8>> {
    let (recipe, package) = manifest(bundle)?;
    ensure!(recipe == RECIPE, "the bundle names recipe {recipe}, and this tool builds {RECIPE}");
    check_steering(bundle)?;
    check_platform(bundle)?;
    ensure!(!scratch.exists(), "{} already exists", scratch.display());
    let src = scratch.join("src");
    copy_tree(bundle, &src, &["vendor", ".cargo", "target"])?;
    let src = src.canonicalize()?;
    for dir in src.ancestors().skip(1) {
        for f in [".cargo/config.toml", ".cargo/config"] {
            ensure!(!dir.join(f).exists(), "{} would reach the build; choose a scratch directory outside it", dir.join(f).display());
        }
    }
    let mut vendor = cargo(&src);
    vendor.args(["vendor", "--versioned-dirs", "--locked", "vendor"]);
    run(vendor, "cargo vendor")?;
    ensure!(files(&src.join("vendor"))?.into_iter().collect::<BTreeMap<_, _>>()
        == files(&bundle.join("vendor"))?.into_iter().collect::<BTreeMap<_, _>>(),
        "the bundle's vendored sources are not what its Cargo.lock pins");
    std::fs::create_dir_all(src.join(".cargo"))?;
    std::fs::write(src.join(".cargo/config.toml"), VENDOR_CONFIG)?;
    let cargo_home = scratch.join("cargo-home");
    std::fs::create_dir_all(&cargo_home)?;
    let target = scratch.join("target");
    let rustc = |arg: &str| -> Result<String> {
        let mut c = clean("rustc", &src, &cargo_home);
        c.arg(arg);
        Ok(String::from_utf8(run(c, "rustc")?)?)
    };
    let sysroot = rustc("--print=sysroot")?.trim().to_string();
    let vv = rustc("-vV")?;
    let field = |k: &str| vv.lines().find_map(|l| l.strip_prefix(k)).map(str::trim).map(String::from)
        .ok_or_else(|| anyhow!("rustc -vV gives no {k}"));
    let (host, commit) = (field("host:")?, field("commit-hash:")?);
    let linker = Path::new(&sysroot).join("lib/rustlib").join(&host).join("bin/wasm-component-ld");
    let rust_src = Path::new(&sysroot).join("lib/rustlib/src/rust");
    let vendor = src.join("vendor");
    let mut c = clean("cargo", &src, &cargo_home);
    c.env("CARGO_TARGET_DIR", &target)
        .args(["build", "--offline", "--locked", "--release", "--target", TARGET, "-p", &package])
        .arg("--config").arg(format!("target.{TARGET}.linker={:?}", linker.display().to_string()))
        .arg("--config").arg(format!("target.{TARGET}.rustflags=[{:?}, {:?}]",
            format!("--remap-path-prefix={}={REGISTRY_SRC}", vendor.display()),
            format!("--remap-path-prefix={}=/rustc/{commit}", rust_src.display())))
        .args(["--config", "profile.release.strip=\"symbols\"", "--config", "profile.release.overflow-checks=true"]);
    run(c, "cargo build")?;
    let wasm = target.join(TARGET).join("release").join(format!("{}.wasm", package.replace('-', "_")));
    std::fs::read(&wasm).with_context(|| format!("the build wrote no {}", wasm.display()))
}

/// What a check of a bundle against a package found.
pub struct Verified { pub source: SourceId, pub built: PackageId }

/// Hashes the bundle, rebuilds it in a fresh directory under `scratch_root`, and fails unless the
/// build's package id is `expected`. The scratch directory is removed either way.
pub fn verify(bundle: &Path, expected: &PackageId, scratch_root: &Path) -> Result<Verified> {
    let source = source_of(bundle)?;
    let scratch = scratch_dir(scratch_root);
    let built = build(bundle, &scratch);
    let _ = std::fs::remove_dir_all(&scratch);
    let built = PackageId::of_bytes(&built?);
    ensure!(&built == expected, "the bundle {} rebuilds to package {}, not {}",
        source.to_hex(), built.to_hex(), expected.to_hex());
    Ok(Verified { source, built })
}

/// A directory under `root` that does not exist yet.
pub fn scratch_dir(root: &Path) -> PathBuf {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    root.join(format!("altcanton-bundle-{}-{nanos}", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> PathBuf { Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap() }

    /// A guest's bundle holds the guest and the path crates it builds against, and no crate that
    /// only a dev-dependency or another guest needs.
    #[test]
    fn a_guests_closure_is_its_crate_and_the_path_crates_it_builds_against() {
        let set = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<BTreeSet<_>>();
        assert_eq!(closure(&repo(), "counter-guest").unwrap(), set(&["crates/altcanton-contract",
            "crates/altcanton-contract-macros", "example-contracts/counter"]));
        assert_eq!(closure(&repo(), "token-guest").unwrap(), set(&["crates/altcanton-contract",
            "crates/altcanton-contract-macros", "example-contracts/token", "example-contracts/token-lib"]));
        assert!(closure(&repo(), "no-such-guest").unwrap_err().to_string().contains("not a path package"));
    }

    #[test]
    fn the_workspace_manifest_keeps_every_table_but_the_members() {
        let root = "# a comment\n[workspace]\nresolver = \"3\"\nmembers = [\n    \"crates/*\",\n]\n\n\
            [workspace.package]\nedition = \"2024\"\n\n[profile.release]\nlto = true\n";
        let dirs = ["b", "a"].iter().map(|s| s.to_string()).collect();
        assert_eq!(workspace_manifest(root, &dirs).unwrap(), "[workspace]\nresolver = \"3\"\nmembers = [\n    \"a\",\n    \"b\",\n]\n\n\
            [workspace.package]\nedition = \"2024\"\n\n[profile.release]\nlto = true\n");
        assert!(workspace_manifest("x = 1\n[workspace]\n", &dirs).is_err());
    }

    #[test]
    fn a_lockfile_reads_as_its_pins() {
        let lock = "version = 4\n\n[[package]]\nname = \"a\"\nversion = \"1.0.0\"\nsource = \"x\"\n\n[[package]]\nname = \"b\"\nversion = \"2.0.0\"\n";
        let want: BTreeSet<_> = [("a", "1.0.0"), ("b", "2.0.0")].iter().map(|(n, v)| (n.to_string(), v.to_string())).collect();
        assert_eq!(locked(lock), want);
    }

    #[test]
    fn a_bundles_hash_covers_every_file_and_refuses_a_symlink() {
        let dir = scratch_dir(&std::env::temp_dir());
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub/a.rs"), b"one").unwrap();
        std::fs::write(dir.join("b"), b"two").unwrap();
        let want = SourceId::of_files(&[("sub/a.rs".into(), b"one".to_vec()), ("b".into(), b"two".to_vec())]);
        assert_eq!(source_of(&dir).unwrap(), want);
        std::fs::write(dir.join("sub/a.rs"), b"One").unwrap();
        assert_ne!(source_of(&dir).unwrap(), want);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/etc/hostname", dir.join("link")).unwrap();
            assert!(source_of(&dir).unwrap_err().to_string().contains("symlink"));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Each file that steers a build must be the one `pack` writes; a publisher who adds a
    /// profile, a rustflag, another toolchain or a registry pin of their own is refused.
    #[test]
    fn a_bundle_steers_its_build_only_with_the_files_pack_writes() {
        let dir = scratch_dir(&std::env::temp_dir());
        std::fs::create_dir_all(dir.join(".cargo")).unwrap();
        let members = ["example-contracts/counter".to_string()].into_iter().collect();
        let manifest = workspace_manifest(ROOT_MANIFEST, &members).unwrap();
        let (name, rest) = ROOT_LOCK.split_once("[[package]]\nname = \"anyhow\"").unwrap();
        let pinned = format!("{name}[[package]]\nname = \"anyhow\"{}", rest.split("\n\n").next().unwrap());
        let write = |rel: &str, text: &str| std::fs::write(dir.join(rel), text).unwrap();
        let honest = || {
            write("rust-toolchain.toml", PIN);
            write("Cargo.toml", &manifest);
            write(".cargo/config.toml", VENDOR_CONFIG);
            write("Cargo.lock", &pinned);
        };
        honest();
        check_steering(&dir).unwrap();
        let refused = |rel: &str, text: String, why: &str| {
            honest();
            write(rel, &text);
            let err = check_steering(&dir).unwrap_err().to_string();
            assert!(err.contains(why), "{rel}: {err}");
        };
        refused("Cargo.toml", format!("{manifest}\n[profile.release.package.counter-guest]\noverflow-checks = false\n"), "Cargo.toml is not");
        refused(".cargo/config.toml", format!("{VENDOR_CONFIG}\n[build]\nrustflags = [\"-Coverflow-checks=off\"]\n"), "config.toml is not");
        refused("rust-toolchain.toml", PIN.replace("1.", "2."), "rust-toolchain.toml is not");
        refused("Cargo.lock", pinned.replacen("checksum = \"", "checksum = \"0", 1), "other checksums");
        honest();
        write("rust-toolchain", "nightly");
        assert!(check_steering(&dir).unwrap_err().to_string().contains("rust-toolchain file"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The platform must be the tool's own, and the publisher's crates may run nothing at build
    /// time: an edited `Int`, a build script or a proc macro is refused.
    #[test]
    fn a_bundle_carries_the_tools_platform_and_no_build_time_code() {
        let dir = scratch_dir(&std::env::temp_dir());
        let write = |rel: &str, bytes: &[u8]| {
            std::fs::create_dir_all(dir.join(rel).parent().unwrap()).unwrap();
            std::fs::write(dir.join(rel), bytes).unwrap();
        };
        let honest = || {
            let _ = std::fs::remove_dir_all(&dir);
            for (rel, _) in PLATFORM_FILES { write(rel, &std::fs::read(repo().join(rel)).unwrap()); }
            write("example-contracts/g/Cargo.toml", b"[package]\nname = \"g\"\n\n[build-dependencies]\n");
            write("example-contracts/g/src/lib.rs", b"");
            write("vendor/x-1.0.0/build.rs", b"fn main() {}");
        };
        honest();
        check_platform(&dir).unwrap();
        let refused = |rel: &str, bytes: &[u8], why: &str| {
            honest();
            write(rel, bytes);
            let err = check_platform(&dir).unwrap_err().to_string();
            assert!(err.contains(why), "{rel}: {err}");
        };
        refused("crates/altcanton-contract/src/int.rs", b"// wraps", "platform files are not");
        refused("crates/altcanton-contract/build.rs", b"fn main() {}", "platform files are not");
        refused("crates/altcanton-execution/wit/extra.wit", b"", "platform files are not");
        refused("crates/other/src/lib.rs", b"", "in no platform crate");
        refused("example-contracts/g/build.rs", b"fn main() {}", "is a build script");
        refused("example-contracts/g/Cargo.toml", b"[package]\nname = \"g\"\nbuild = \"gen.rs\"\n", "build script or a proc macro");
        refused("example-contracts/g/Cargo.toml", b"[lib]\nproc-macro = true\n", "build script or a proc macro");
        honest();
        std::fs::remove_file(dir.join("crates/altcanton-contract/Cargo.toml")).unwrap();
        assert!(check_platform(&dir).unwrap_err().to_string().contains("altcanton-contract/Cargo.toml"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_registry_pin_without_a_checksum_is_refused() {
        let lock = "version = 4\n\n[[package]]\nname = \"a\"\nversion = \"1.0.0\"\nsource = \"registry+x\"\n";
        assert!(registry_pins(lock).unwrap_err().to_string().contains("no checksum"));
        assert!(registry_pins("version = 4\n\n[[package]]\nname = \"p\"\nversion = \"0.1.0\"\n").unwrap().is_empty());
    }

    #[test]
    fn two_paths_that_differ_only_in_case_are_refused() {
        let dir = scratch_dir(&std::env::temp_dir());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.rs"), b"one").unwrap();
        std::fs::write(dir.join("A.rs"), b"two").unwrap();
        // A case-insensitive file system holds one file, and then nothing collides.
        if std::fs::read(dir.join("a.rs")).unwrap() == b"one" {
            assert!(source_of(&dir).unwrap_err().to_string().contains("only in case"));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_manifest_names_the_recipe_and_the_package() {
        let dir = scratch_dir(&std::env::temp_dir());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(MANIFEST), "recipe = \"altcanton-wasm-0\"\npackage = \"counter-guest\"\n").unwrap();
        assert_eq!(manifest(&dir).unwrap(), ("altcanton-wasm-0".into(), "counter-guest".into()));
        let err = build(&dir, &dir.join("scratch")).unwrap_err().to_string();
        assert!(err.contains("recipe altcanton-wasm-0") && err.contains(RECIPE), "{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
