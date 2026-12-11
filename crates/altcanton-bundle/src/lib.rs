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

/// The contract world `altcanton-contract`'s `wit_bindgen::generate!` reads, by a path relative to it.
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
    prune.args(["metadata", "--format-version", "1"]);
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
            // A file system's own case folding and normalization of other characters differ from
            // anything this tool could compute, so a bundle keeps to ASCII paths.
            ensure!(rel.is_ascii(), "{rel} is not an ASCII path");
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

/// A bundle read into memory once, by relative path. Every check, the hash and the copy that is
/// built read this one map, so a bundle that changes on disk while it is verified cannot pass a
/// check with one file and build another.
pub type Files = BTreeMap<String, Vec<u8>>;

/// Reads a bundle into memory.
pub fn read_bundle(dir: &Path) -> Result<Files> { Ok(files(dir)?.into_iter().collect()) }

/// The bundle's hash: [`SourceId::of_files`] over every file in it.
pub fn source_of(dir: &Path) -> Result<SourceId> { Ok(SourceId::of_files(&files(dir)?)) }

fn text<'a>(bundle: &'a Files, rel: &str) -> Result<&'a str> {
    let bytes = bundle.get(rel).ok_or_else(|| anyhow!("the bundle has no {rel}"))?;
    std::str::from_utf8(bytes).with_context(|| format!("the bundle's {rel} is not UTF-8"))
}

/// The files at the bundle's root that steer its build, every one checked by [`check_steering`].
const STEERING: &[&str] = &["rust-toolchain.toml", "Cargo.toml", "Cargo.lock", ".cargo/config.toml", MANIFEST];

/// Refuses a bundle whose toolchain pin, workspace manifest or source replacement is not the one
/// [`pack`] writes from this repository. Returns the workspace members it names. The lockfile is
/// checked by [`check_lock`], once the workspace is on disk.
pub fn check_steering(bundle: &Files) -> Result<BTreeSet<String>> {
    ensure!(text(bundle, "rust-toolchain.toml")? == PIN, "the bundle's rust-toolchain.toml is not this repository's pin");
    let manifest = text(bundle, "Cargo.toml")?;
    let members = members(manifest)?;
    ensure!(manifest == workspace_manifest(ROOT_MANIFEST, &members)?,
        "the bundle's Cargo.toml is not this repository's, cut to its members");
    ensure!(text(bundle, ".cargo/config.toml")? == VENDOR_CONFIG, "the bundle's .cargo/config.toml is not the source replacement pack writes");
    Ok(members)
}

/// Refuses a file that sits nowhere an operator reads or the tool checks, and platform files
/// that differ from the ones this tool was built with.
///
/// A file is allowed in four places: the steering files, `vendor/` (fetched again and compared),
/// the platform crates and WIT (compared with what this tool's `build.rs` recorded), and a member
/// crate's directory, which is the publisher's code an operator reads. A file anywhere else could
/// still reach the build through `include!`, `#[path]` or a `[lib] path`, unread. The platform is
/// what every guest builds against and no publisher writes, so a changed copy would change the
/// build unseen.
pub fn check_layout(bundle: &Files, members: &BTreeSet<String>) -> Result<()> {
    let under = |rel: &str, dir: &str| rel.starts_with(&format!("{dir}/"));
    let mut platform = BTreeMap::new();
    for (rel, bytes) in bundle {
        if STEERING.contains(&rel.as_str()) || under(rel, "vendor") { continue; }
        if PLATFORM_DIRS.iter().any(|d| under(rel, d)) {
            platform.insert(rel.as_str(), <[u8; 32]>::from(<sha2::Sha256 as sha2::Digest>::digest(bytes)));
            continue;
        }
        let member = members.iter().find(|m| under(rel, m))
            .ok_or_else(|| anyhow!("the bundle's {rel} sits in no member crate, the platform or vendor/"))?;
        ensure!(member != "crates" && !under(member, "crates"), "the bundle's member {member} is under crates/ but no platform crate");
    }
    let want: BTreeMap<&str, [u8; 32]> = PLATFORM_FILES.iter().copied().collect();
    let differ: Vec<&str> = want.keys().copied().filter(|k| platform.get(k) != want.get(k))
        .chain(platform.keys().copied().filter(|k| !want.contains_key(k))).collect();
    ensure!(differ.is_empty(), "the bundle's platform files are not the ones this tool was built with: {differ:?}");
    Ok(())
}

/// The platform's crate names.
const PLATFORM_CRATES: &[(&str, &str)] =
    &[("altcanton-contract", "crates/altcanton-contract"), ("altcanton-contract-macros", "crates/altcanton-contract-macros")];

/// Refuses a workspace, as cargo itself reads it, in which a platform crate's name belongs to
/// another directory or is borrowed by a renamed dependency, or in which any crate but the
/// platform's has a build script or a proc macro. With none of those, no code of the publisher's
/// runs at build time, where it could overwrite the artifact `verify` reads.
pub fn check_packages(src: &Path, cargo_home: &Path, members: &BTreeSet<String>) -> Result<()> {
    let mut c = clean("cargo", src, cargo_home);
    c.args(["metadata", "--offline", "--format-version", "1"]);
    let meta: serde_json::Value = serde_json::from_slice(&run(c, "cargo metadata")?)?;
    let workspace: BTreeSet<&str> = meta["workspace_members"].as_array().into_iter().flatten().filter_map(|m| m.as_str()).collect();
    let platform_name = |n: &str| PLATFORM_CRATES.iter().any(|(p, _)| *p == n.replace('_', "-"));
    let mut member_dirs = BTreeSet::new();
    // Every package of the resolved graph, not only the members: a path dependency cargo does not
    // count as a member (one spelled through `/proc/self/cwd`, say) still builds, scripts and all.
    for p in meta["packages"].as_array().ok_or_else(|| anyhow!("cargo metadata lists no packages"))? {
        let name = p["name"].as_str().unwrap_or_default();
        if !p["source"].is_null() {
            ensure!(p["source"] == CRATES_IO, "{name} comes from {}, not crates.io", p["source"]);
            continue;
        }
        ensure!(workspace.contains(p["id"].as_str().unwrap_or_default()),
            "{name} is a path package but no workspace member, so no check reached it");
        let manifest = Path::new(p["manifest_path"].as_str().unwrap_or_default());
        let dir = slash(manifest.parent().and_then(|d| d.strip_prefix(src).ok())
            .ok_or_else(|| anyhow!("{name} sits outside the bundle"))?)?;
        member_dirs.insert(dir.clone());
        let platform = PLATFORM_CRATES.iter().any(|(_, d)| *d == dir);
        if platform_name(name) {
            ensure!(PLATFORM_CRATES.contains(&(name, dir.as_str())), "the bundle's {dir} is named {name}, a platform crate's name");
        }
        for dep in p["dependencies"].as_array().into_iter().flatten() {
            if let Some(r) = dep["rename"].as_str() {
                ensure!(!platform_name(r), "{name} renames {} to {r}, a platform crate's name", dep["name"]);
            }
        }
        if platform { continue; }
        for t in p["targets"].as_array().into_iter().flatten() {
            ensure!(!platform_name(t["name"].as_str().unwrap_or_default()),
                "the bundle's {name} names a target {}, a platform crate's name", t["name"]);
            let kinds: Vec<&str> = t["kind"].as_array().into_iter().flatten().chain(t["crate_types"].as_array().into_iter().flatten())
                .filter_map(|k| k.as_str()).collect();
            ensure!(!kinds.iter().any(|k| *k == "custom-build" || *k == "proc-macro"),
                "the bundle's {name} has a build script or a proc macro, which would run at build time");
        }
    }
    ensure!(&member_dirs == members, "cargo reads the members as {member_dirs:?}, and the manifest's list as {members:?}");
    Ok(())
}

/// Refuses a bundle in which a crate of the publisher's does not forbid `unsafe` at its root (B7
/// of the contract boilerplate design): its library's root file must carry
/// `#![forbid(unsafe_code)]` among the inner attributes and comments that open it, so the
/// source a vetting names is source an operator can review without hunting for `unsafe`.
///
/// rustc does not report the lint inside an expansion of another crate's macro, so a publisher's
/// library could export a `macro_rules!` that carries `unsafe` into a guest past the attribute.
/// So no source file of the publisher's crates may name `macro_export`. A registry dependency is
/// outside the rule: its source is vendored and reviewed as a dependency, not as the guest's.
/// `just lint` and `just build-contracts` check the same through `check-guests`.
pub fn check_no_unsafe(src: &Path, cargo_home: &Path) -> Result<()> {
    let mut c = clean("cargo", src, cargo_home);
    c.args(["metadata", "--offline", "--no-deps", "--format-version", "1"]);
    let meta: serde_json::Value = serde_json::from_slice(&run(c, "cargo metadata")?)?;
    for p in meta["packages"].as_array().ok_or_else(|| anyhow!("cargo metadata lists no packages"))? {
        let name = p["name"].as_str().unwrap_or_default();
        if PLATFORM_CRATES.iter().any(|(n, _)| *n == name) { continue; }
        let dir = Path::new(p["manifest_path"].as_str().unwrap_or_default()).parent()
            .ok_or_else(|| anyhow!("{name} has no manifest directory"))?;
        for (rel, bytes) in files(dir)? {
            if !rel.ends_with(".rs") { continue; }
            ensure!(!String::from_utf8_lossy(&bytes).contains("macro_export"),
                "the bundle's {name} exports a macro from {rel}, whose expansion the unsafe_code lint does not reach");
        }
        for t in p["targets"].as_array().into_iter().flatten() {
            let kinds: Vec<&str> = t["kind"].as_array().into_iter().flatten().filter_map(|k| k.as_str()).collect();
            if !kinds.iter().any(|k| matches!(*k, "lib" | "cdylib" | "rlib")) { continue; }
            let root = Path::new(t["src_path"].as_str().unwrap_or_default());
            let text = std::fs::read_to_string(root).with_context(|| format!("reading {}", root.display()))?;
            ensure!(forbids_unsafe(&text),
                "the bundle's {name} does not open its crate root with #![forbid(unsafe_code)]");
        }
    }
    Ok(())
}

/// Whether a crate root's opening lines, its inner attributes, comments and blank lines, include
/// `#![forbid(unsafe_code)]`. An attribute counts only whole on one line, closed and with its
/// quotes paired, and anything else ends the opening, so neither a block comment nor a string
/// spanning lines can hide the line.
fn forbids_unsafe(text: &str) -> bool {
    text.lines().map(str::trim)
        .take_while(|l| l.is_empty() || l.starts_with("//")
            || (l.starts_with("#![") && l.ends_with(']') && l.matches('"').count() % 2 == 0))
        .any(|l| l == "#![forbid(unsafe_code)]")
}

/// The registry every vendored package must come from.
const CRATES_IO: &str = "registry+https://github.com/rust-lang/crates.io-index";

/// Refuses a bundle lockfile that is not exactly the one cargo writes for the workspace at `src`
/// from `root_lock`, this repository's. The bundle's lockfile is never parsed: cargo prunes the
/// trusted one to what the members need, and the two must be equal byte for byte. Cargo's
/// own output is then read for its registry pins, which must all be `root_lock`'s, with their
/// checksums, so a dependency the root does not pin is refused even when cargo's cache could
/// resolve it. `src` must hold no source replacement while this runs.
pub fn check_lock(src: &Path, bundle_lock: &str, root_lock: &str) -> Result<()> {
    std::fs::write(src.join("Cargo.lock"), root_lock)?;
    let mut prune = cargo(src);
    prune.args(["metadata", "--format-version", "1"]);
    run(prune, "pruning this repository's Cargo.lock to the bundle's members")?;
    let pruned = std::fs::read_to_string(src.join("Cargo.lock"))?;
    let foreign: Vec<_> = registry_pins(&pruned)?.difference(&registry_pins(root_lock)?)
        .map(|[n, v, ..]| format!("{n} {v}")).collect();
    ensure!(foreign.is_empty(), "the bundle's members need registry packages this repository does not pin: {foreign:?}");
    ensure!(pruned == bundle_lock, "the bundle's Cargo.lock is not this repository's, pruned to its members");
    Ok(())
}

/// The recipe and the package a bundle names.
pub fn manifest(bundle: &Files) -> Result<(String, String)> {
    let text = text(bundle, MANIFEST)?;
    let field = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)?.trim().strip_prefix('=')
        .map(|v| v.trim().trim_matches('"').to_string()));
    Ok((field("recipe").ok_or_else(|| anyhow!("{MANIFEST} names no recipe"))?,
        field("package").ok_or_else(|| anyhow!("{MANIFEST} names no package"))?))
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
pub fn build(bundle: &Path, scratch: &Path) -> Result<Vec<u8>> { build_files(&read_bundle(bundle)?, scratch) }

/// Rebuilds a bundle read into memory.
///
/// The steering files and the layout are checked first, then everything but `vendor/` is written
/// to `scratch/src`, where cargo prunes the trusted lockfile for comparison ([`check_lock`]). The
/// vendored sources are fetched again for the lockfile, from cargo's cache or the registry, and
/// must equal the bundle's, so its hash still names what was built. Then cargo resolves the whole
/// graph and every package in it is checked ([`check_packages`]). No step before the build runs
/// any code from the bundle. The build runs with a cleared environment
/// and an empty `CARGO_HOME`, into a target directory outside the copy.
pub fn build_files(bundle: &Files, scratch: &Path) -> Result<Vec<u8>> {
    let (recipe, package) = manifest(bundle)?;
    ensure!(recipe == RECIPE, "the bundle names recipe {recipe}, and this tool builds {RECIPE}");
    let members = check_steering(bundle)?;
    check_layout(bundle, &members)?;
    ensure!(!scratch.exists(), "{} already exists", scratch.display());
    let src = scratch.join("src");
    for (rel, bytes) in bundle.iter().filter(|(rel, _)| !rel.starts_with("vendor/")) {
        let p = src.join(rel);
        std::fs::create_dir_all(p.parent().unwrap_or(&src))?;
        std::fs::write(p, bytes)?;
    }
    let src = src.canonicalize()?;
    for dir in src.ancestors().skip(1) {
        for f in [".cargo/config.toml", ".cargo/config"] {
            ensure!(!dir.join(f).exists(), "{} would reach the build; choose a scratch directory outside it", dir.join(f).display());
        }
    }
    let cargo_home = scratch.join("cargo-home");
    std::fs::create_dir_all(&cargo_home)?;
    // Pruning the lockfile and `cargo vendor` must read the registry, not the source replacement
    // `vendor` is about to fill.
    std::fs::rename(src.join(".cargo"), scratch.join("cargo-config"))?;
    check_lock(&src, text(bundle, "Cargo.lock")?, ROOT_LOCK)?;
    let mut vendor = cargo(&src);
    vendor.args(["vendor", "--versioned-dirs", "--locked", "vendor"]);
    run(vendor, "cargo vendor")?;
    std::fs::rename(scratch.join("cargo-config"), src.join(".cargo"))?;
    let fetched: Files = files(&src.join("vendor"))?.into_iter().map(|(rel, b)| (format!("vendor/{rel}"), b)).collect();
    let shipped: Files = bundle.iter().filter(|(rel, _)| rel.starts_with("vendor/")).map(|(r, b)| (r.clone(), b.clone())).collect();
    ensure!(fetched == shipped, "the bundle's vendored sources are not what its Cargo.lock pins");
    check_packages(&src, &cargo_home, &members)?;
    check_no_unsafe(&src, &cargo_home)?;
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
pub struct Verified { pub source: SourceId, pub package: String, pub built: PackageId }

/// Reads the bundle once, hashes it, rebuilds it in a fresh directory under `scratch_root`, and
/// fails unless the build's package id is `expected`. The scratch directory is removed either way.
pub fn verify(bundle: &Path, expected: &PackageId, scratch_root: &Path) -> Result<Verified> {
    let files = read_bundle(bundle)?;
    let source = SourceId::of_files(&files.iter().map(|(r, b)| (r.clone(), b.clone())).collect::<Vec<_>>());
    let (_, package) = manifest(&files)?;
    let scratch = scratch_dir(scratch_root);
    let built = build_files(&files, &scratch);
    let _ = std::fs::remove_dir_all(&scratch);
    let built = PackageId::of_bytes(&built?);
    ensure!(&built == expected, "the bundle {} rebuilds to package {}, not {}",
        source.to_hex(), built.to_hex(), expected.to_hex());
    Ok(Verified { source, package, built })
}

/// What a vetting from a bundle records: the package the bundle rebuilt to, and the bundle; and
/// the rebuilt component's schema, which `vet` checks against the participant's lineage (the
/// smart contract upgrading design, U3).
#[derive(Debug, PartialEq, Eq)]
pub struct Vetting {
    pub package: PackageId,
    pub version: altcanton_model::schema::Version,
    pub source: SourceId,
    pub schema: altcanton_model::schema::Schema,
}

/// Rebuilds the bundle under `scratch_root` and returns what a vetting of it for `module` records,
/// or fails. The rebuilt component must pass the host's admission and its own `module()` export
/// must name `module`, exactly as a participant that loads it will check, so a vetting under the
/// wrong module fails here rather than at the first create. The version is the rebuilt
/// component's own `version()` (the smart contract upgrading design, U1).
pub fn vetting(bundle: &Path, module: &str, scratch_root: &Path) -> Result<Vetting> {
    rebuild(bundle, Some(module), scratch_root).map(|(v, _)| v)
}

/// [`vetting`], and the rebuilt component's bytes, for a client that uploads them to a
/// participant (issue #315, R9 and Q4). With `module` `None` the component names its own module,
/// as an upload takes it; every other check runs as [`vetting`] runs it.
pub fn rebuild(bundle: &Path, module: Option<&str>, scratch_root: &Path) -> Result<(Vetting, Vec<u8>)> {
    let files = read_bundle(bundle)?;
    let source = SourceId::of_files(&files.iter().map(|(r, b)| (r.clone(), b.clone())).collect::<Vec<_>>());
    let scratch = scratch_dir(scratch_root);
    let checked = build_files(&files, &scratch).and_then(|bytes| {
        let empty = altcanton_execution::host::ComponentRegistry::from_bytes(Vec::new())?;
        let (_, package, identity) = empty.with_component(module, bytes.clone()).with_context(|| match module {
            Some(m) => format!("the bundle {} rebuilt, but not as module {m}", source.to_hex()),
            None => format!("the bundle {} rebuilt, but not as a contract component", source.to_hex()),
        })?;
        Ok((package, identity.version, (*identity.schema).clone(), bytes))
    });
    let _ = std::fs::remove_dir_all(&scratch);
    let (package, version, schema, bytes) = checked?;
    Ok((Vetting { package, version, source, schema }, bytes))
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
            "crates/altcanton-contract-macros", "example-contracts/asset-lib", "example-contracts/token",
            "example-contracts/token-lib"]));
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

    fn bundle(entries: &[(&str, &[u8])]) -> Files {
        entries.iter().map(|(r, b)| (r.to_string(), b.to_vec())).collect()
    }

    /// Each file that steers a build must be the one `pack` writes; a publisher who adds a
    /// profile, a rustflag, another toolchain or a registry pin of their own is refused.
    #[test]
    fn a_bundle_steers_its_build_only_with_the_files_pack_writes() {
        let members: BTreeSet<String> = ["example-contracts/counter".to_string()].into_iter().collect();
        let manifest = workspace_manifest(ROOT_MANIFEST, &members).unwrap();
        let honest = bundle(&[("rust-toolchain.toml", PIN.as_bytes()), ("Cargo.toml", manifest.as_bytes()),
            (".cargo/config.toml", VENDOR_CONFIG.as_bytes())]);
        assert_eq!(check_steering(&honest).unwrap(), members);
        let refused = |rel: &str, text: String, why: &str| {
            let mut b = honest.clone();
            b.insert(rel.to_string(), text.into_bytes());
            let err = check_steering(&b).unwrap_err().to_string();
            assert!(err.contains(why), "{rel}: {err}");
        };
        refused("Cargo.toml", format!("{manifest}\n[profile.release.package.counter-guest]\noverflow-checks = false\n"), "Cargo.toml is not");
        refused(".cargo/config.toml", format!("{VENDOR_CONFIG}\n[build]\nrustflags = [\"-Coverflow-checks=off\"]\n"), "config.toml is not");
        refused("rust-toolchain.toml", PIN.replace("1.", "2."), "rust-toolchain.toml is not");
    }

    /// The bundle's lockfile must be exactly the trusted one as cargo prunes it, however the
    /// bundle spells it, and the members may need no registry package the trusted one lacks.
    #[test]
    fn a_bundle_lockfile_is_the_trusted_one_pruned_by_cargo() {
        let dir = scratch_dir(&std::env::temp_dir());
        std::fs::create_dir_all(dir.join("g/src")).unwrap();
        std::fs::write(dir.join("g/src/lib.rs"), "").unwrap();
        std::fs::write(dir.join("Cargo.toml"), "[workspace]\nresolver = \"3\"\nmembers = [\"g\"]\n").unwrap();
        let pkg = "[package]\nname = \"g\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
        std::fs::write(dir.join("g/Cargo.toml"), pkg).unwrap();
        let head = "# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\nversion = 4\n";
        let g = "\n[[package]]\nname = \"g\"\nversion = \"0.1.0\"\n";
        let (_, rest) = ROOT_LOCK.split_once("[[package]]\nname = \"anyhow\"").unwrap();
        let anyhow = format!("\n[[package]]\nname = \"anyhow\"{}\n", rest.split("\n\n").next().unwrap());
        // The trusted lock pins a package no member needs; cargo drops it.
        let root = format!("{head}{anyhow}{g}");
        let pruned = format!("{head}{g}");
        check_lock(&dir, &pruned, &root).unwrap();
        let respelled = format!("{pruned}{}", anyhow.replace("source = ", "source="));
        assert!(check_lock(&dir, &respelled, &root).unwrap_err().to_string().contains("pruned to its members"));
        // A member that needs a registry package the trusted lock does not pin is refused, even
        // though cargo's cache resolves it.
        std::fs::write(dir.join("g/Cargo.toml"), format!("{pkg}\n[dependencies]\nanyhow = \"1\"\n")).unwrap();
        let err = check_lock(&dir, &pruned, &pruned).unwrap_err().to_string();
        assert!(err.contains("does not pin") && err.contains("anyhow"), "{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A file must sit in a member crate, the platform, vendor/ or the steering files, and the
    /// platform must be the tool's own: an edited `Int` or WIT, or a stray file, is refused.
    #[test]
    fn a_bundle_holds_the_tools_platform_and_no_stray_file() {
        let members: BTreeSet<String> = ["example-contracts/g".to_string()].into_iter().collect();
        let mut honest: Files = PLATFORM_FILES.iter().map(|(rel, _)| (rel.to_string(), std::fs::read(repo().join(rel)).unwrap())).collect();
        honest.extend(bundle(&[("example-contracts/g/Cargo.toml", b"[package]\nname = \"g\"\n"),
            ("example-contracts/g/src/lib.rs", b""), ("vendor/x-1.0.0/build.rs", b"fn main() {}"), ("Cargo.toml", b"")]));
        check_layout(&honest, &members).unwrap();
        let refused = |rel: &str, bytes: &[u8], members: &BTreeSet<String>, why: &str| {
            let mut b = honest.clone();
            b.insert(rel.to_string(), bytes.to_vec());
            let err = check_layout(&b, members).unwrap_err().to_string();
            assert!(err.contains(why), "{rel}: {err}");
        };
        refused("crates/altcanton-contract/src/int.rs", b"// wraps", &members, "platform files are not");
        refused("crates/altcanton-contract/build.rs", b"fn main() {}", &members, "platform files are not");
        refused("crates/altcanton-execution/wit/extra.wit", b"", &members, "platform files are not");
        refused("docs/lib.rs", b"", &members, "sits in no member crate");
        refused("rust-toolchain", b"nightly", &members, "sits in no member crate");
        let mut wider = members.clone();
        wider.insert("crates/other".into());
        refused("crates/other/src/lib.rs", b"", &wider, "no platform crate");
        let mut named = members.clone();
        named.insert("crates".into());
        refused("crates/src/lib.rs", b"", &named, "no platform crate");
        let mut b = honest.clone();
        b.remove("crates/altcanton-contract/Cargo.toml");
        assert!(check_layout(&b, &members).unwrap_err().to_string().contains("altcanton-contract/Cargo.toml"));
    }

    /// Cargo's own reading of the workspace decides: a build script or proc macro of the
    /// publisher's, however the manifest spells it, or a platform name on another crate, is refused.
    #[test]
    fn no_publisher_crate_runs_at_build_time_or_borrows_a_platform_name() {
        let check_with = |g: &str, platform: bool, extra: Option<&str>| -> Result<()> {
            let dir = scratch_dir(&std::env::temp_dir());
            let write = |rel: &str, text: &str| {
                std::fs::create_dir_all(dir.join(rel).parent().unwrap()).unwrap();
                std::fs::write(dir.join(rel), text).unwrap();
            };
            let mut members = vec!["\"g\"", "\"c\""];
            let mut dirs: BTreeSet<String> = ["g".to_string(), "c".to_string()].into_iter().collect();
            if platform {
                members.push("\"crates/altcanton-contract\"");
                dirs.insert("crates/altcanton-contract".into());
                write("crates/altcanton-contract/Cargo.toml", "[package]\nname = \"altcanton-contract\"\nversion = \"0.1.0\"\nedition = \"2024\"\n");
                write("crates/altcanton-contract/src/lib.rs", "");
            }
            dirs.extend(extra.map(String::from));
            write("Cargo.toml", &format!("[workspace]\nresolver = \"3\"\nmembers = [{}]\n", members.join(", ")));
            write("g/Cargo.toml", g);
            for f in ["g/src/lib.rs", "g/gen.rs", "c/src/lib.rs", "g/x/src/lib.rs", "g/x/b.rs"] { write(f, ""); }
            write("g/x/Cargo.toml", "[package]\nname = \"x\"\nversion = \"0.1.0\"\nedition = \"2024\"\nbuild = \"b.rs\"\n");
            write("c/Cargo.toml", "[package]\nname = \"c\"\nversion = \"0.1.0\"\nedition = \"2024\"\n");
            let home = dir.join("home");
            std::fs::create_dir_all(&home).unwrap();
            let r = check_packages(&dir.canonicalize().unwrap(), &home, &dirs);
            std::fs::remove_dir_all(&dir).unwrap();
            r
        };
        let check = |g: &str, platform: bool| check_with(g, platform, None);
        let pkg = "[package]\nname = \"g\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
        check(pkg, true).unwrap();
        // The member list this tool read must be the one cargo reads.
        assert!(check_with(pkg, true, Some("d")).unwrap_err().to_string().contains("cargo reads the members"));
        let refused = |g: String, platform: bool, why: &str| {
            let err = check(&g, platform).unwrap_err().to_string();
            assert!(err.contains(why), "{g}: {err}");
        };
        refused(format!("{pkg}\"build\" = \"gen.rs\"\n"), true, "build script or a proc macro");
        refused(format!("{pkg}build = \"gen.rs\"\n"), true, "build script or a proc macro");
        refused(format!("{pkg}\n[lib]\n\"proc\\u002Dmacro\" = true\n"), true, "build script or a proc macro");
        refused(pkg.replace("name = \"g\"", "name = \"altcanton-contract\""), false, "a platform crate's name");
        refused(format!("{pkg}\n[dependencies]\naltcanton_contract = {{ path = \"../c\", package = \"c\" }}\n"), true, "renames");
        refused(format!("{pkg}\n[lib]\nname = \"altcanton_contract\"\n"), true, "names a target");
        // Cargo counts a path dependency as a member only when its path starts with the root's, so
        // one spelled another way builds unchecked unless the whole graph is read.
        #[cfg(target_os = "linux")]
        refused(format!("{pkg}\n[dependencies]\nx = {{ path = \"/proc/self/cwd/g/x\" }}\n"), true, "no workspace member");
        refused(format!("{pkg}\n[dependencies]\nx = {{ path = \"x\" }}\n"), true, "build script or a proc macro");
    }

    /// B7: only the opening lines count, and only the exact attribute.
    #[test]
    fn a_crate_root_forbids_unsafe_only_in_its_opening_lines() {
        assert!(forbids_unsafe("#![forbid(unsafe_code)]\n#![no_std]\n"));
        assert!(forbids_unsafe("//! Docs.\n//!\n\n#![no_std]\n  #![forbid(unsafe_code)]\nuse x;\n"));
        assert!(!forbids_unsafe("#![no_std]\n"));
        assert!(!forbids_unsafe("use x;\n#![forbid(unsafe_code)]\n"));
        assert!(!forbids_unsafe("/*\n#![forbid(unsafe_code)]\n*/\n"));
        assert!(!forbids_unsafe("#![deny(unsafe_code)]\n"));
        assert!(!forbids_unsafe("// #![forbid(unsafe_code)]\n"));
        // A string spanning lines inside an attribute is not an opening line.
        assert!(!forbids_unsafe("#![doc = \"\n#![forbid(unsafe_code)]\n\"]\nuse x;\n"));
        assert!(forbids_unsafe("#![doc = \"one line\"]\n#![forbid(unsafe_code)]\n"));
    }

    /// A vetting from a bundle rebuilds it and checks its `module()`: the counter's bundle vets as
    /// the committed fixture under `counter`, and is refused under any other module. It packs and
    /// rebuilds, about 40 s, so it runs only with `--ignored`.
    #[test]
    #[ignore]
    fn a_bundle_vets_as_its_own_module_only() {
        let root = scratch_dir(&std::env::temp_dir());
        std::fs::create_dir_all(&root).unwrap();
        let bundle = root.join("bundle");
        let source = pack(&repo(), "counter-guest", &bundle).unwrap();
        let fixture = std::fs::read(repo().join("crates/altcanton-execution/tests/fixtures/counter.wasm")).unwrap();
        let v = vetting(&bundle, "counter", &root).unwrap();
        assert_eq!((v.package, v.version, v.source, v.schema.module.as_str()), (PackageId::of_bytes(&fixture),
            altcanton_model::schema::Version::parse("1.0.0").unwrap(), source, "counter"));
        let err = format!("{:#}", vetting(&bundle, "token", &root).unwrap_err());
        assert!(err.contains("not as module token") && err.contains("serves module counter"), "{err}");
        std::fs::remove_dir_all(&root).unwrap();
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
        std::fs::write(dir.join("crate\u{17f}.rs"), b"three").unwrap();
        assert!(source_of(&dir).unwrap_err().to_string().contains("not an ASCII path"));
        std::fs::remove_file(dir.join("crate\u{17f}.rs")).unwrap();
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
        assert_eq!(manifest(&read_bundle(&dir).unwrap()).unwrap(), ("altcanton-wasm-0".into(), "counter-guest".into()));
        let err = build(&dir, &dir.join("scratch")).unwrap_err().to_string();
        assert!(err.contains("recipe altcanton-wasm-0") && err.contains(RECIPE), "{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
