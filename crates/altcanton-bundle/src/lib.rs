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
    std::fs::write(out.join(".cargo/config.toml"),
        "[source.crates-io]\nreplace-with = \"vendored-sources\"\n\n[source.vendored-sources]\ndirectory = \"vendor\"\n")?;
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
    Ok(out)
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

fn copy_tree(from: &Path, to: &Path) -> Result<()> {
    for (rel, bytes) in files(from)? {
        let p = to.join(&rel);
        std::fs::create_dir_all(p.parent().unwrap_or(to))?;
        std::fs::write(p, bytes)?;
    }
    Ok(())
}

/// Rebuilds the bundle in `scratch`, which must not exist, and returns the component's bytes. The
/// bundle is copied first, so a `target/` or an edit left in it later cannot reach the build.
pub fn build(bundle: &Path, scratch: &Path) -> Result<Vec<u8>> {
    let (recipe, package) = manifest(bundle)?;
    ensure!(recipe == RECIPE, "the bundle names recipe {recipe}, and this tool builds {RECIPE}");
    ensure!(!scratch.exists(), "{} already exists", scratch.display());
    let src = scratch.join("src");
    copy_tree(bundle, &src)?;
    let src = src.canonicalize()?;
    let rustc = |arg: &str| -> Result<String> {
        let mut c = Command::new("rustc");
        c.current_dir(&src).arg(arg);
        for v in HIDDEN_ENV { c.env_remove(v); }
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
    let mut c = cargo(&src);
    c.env("CARGO_TARGET_DIR", src.join("target"))
        .args(["build", "--offline", "--locked", "--release", "--target", TARGET, "-p", &package])
        .arg("--config").arg(format!("target.{TARGET}.linker={:?}", linker.display().to_string()))
        .arg("--config").arg(format!("target.{TARGET}.rustflags=[{:?}, {:?}]",
            format!("--remap-path-prefix={}={REGISTRY_SRC}", vendor.display()),
            format!("--remap-path-prefix={}=/rustc/{commit}", rust_src.display())))
        .args(["--config", "profile.release.strip=\"symbols\"", "--config", "profile.release.overflow-checks=true"]);
    run(c, "cargo build")?;
    let wasm = src.join("target").join(TARGET).join("release").join(format!("{}.wasm", package.replace('-', "_")));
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
