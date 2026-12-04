//! The operator's source-bundle tool (the overflow guarantee design, O2).
//!
//! ```text
//! altcanton-bundle pack <package> <out-dir> [--repo <dir>]   writes a bundle, prints its source id
//! altcanton-bundle source <bundle>                           prints a bundle's source id
//! altcanton-bundle build <bundle> <out.wasm> [--scratch <dir>]   rebuilds it, prints the package id
//! altcanton-bundle verify <bundle> <package-hex|component.wasm> [--scratch <dir>]
//! ```
//!
//! `verify` rebuilds the bundle and exits non-zero unless the build is that package. It prints the
//! source id, the crate the bundle builds (the one an operator reads as the guest) and the package
//! id on success, which is what a vetting records.
//!
//! `--scratch` names where a rebuild happens, the system temporary directory by default. It must
//! not sit under a directory that holds a cargo config, such as a home directory with
//! `~/.cargo/config.toml`, because cargo would read that config; the tool refuses one that does.

use altcanton_bundle as bundle;
use altcanton_model::PackageId;
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

const USAGE: &str = "usage: altcanton-bundle pack <package> <out-dir> [--repo <dir>]\n       \
    altcanton-bundle source <bundle>\n       \
    altcanton-bundle build <bundle> <out.wasm> [--scratch <dir>]\n       \
    altcanton-bundle verify <bundle> <package-hex|component.wasm> [--scratch <dir>]";

fn package(s: &str) -> Result<PackageId> {
    if let Some(p) = PackageId::from_hex(s) { return Ok(p); }
    let bytes = std::fs::read(s).with_context(|| format!("{s} is neither 64 hex digits nor a readable file"))?;
    Ok(PackageId::of_bytes(&bytes))
}

/// Where a rebuild happens: `--scratch <dir>`, or the system temporary directory.
fn scratch(rest: &[&str]) -> Result<PathBuf> {
    match rest {
        [] => Ok(std::env::temp_dir()),
        ["--scratch", dir] => Ok(PathBuf::from(dir)),
        _ => bail!(USAGE),
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        ["pack", pkg, out, rest @ ..] => {
            let repo = match rest {
                [] => std::env::current_dir()?,
                ["--repo", dir] => PathBuf::from(dir),
                _ => bail!(USAGE),
            };
            println!("{}", bundle::pack(&repo, pkg, Path::new(out))?.to_hex());
        }
        ["source", b] => println!("{}", bundle::source_of(Path::new(b))?.to_hex()),
        ["build", b, out, rest @ ..] => {
            let scratch = bundle::scratch_dir(&scratch(rest)?);
            let bytes = bundle::build(Path::new(b), &scratch);
            let _ = std::fs::remove_dir_all(&scratch);
            let bytes = bytes?;
            std::fs::write(out, &bytes)?;
            println!("{}", PackageId::of_bytes(&bytes).to_hex());
        }
        ["verify", b, p, rest @ ..] => {
            let v = bundle::verify(Path::new(b), &package(p)?, &scratch(rest)?)?;
            println!("source {}\ncrate {}\npackage {}", v.source.to_hex(), v.package, v.built.to_hex());
        }
        _ => bail!(USAGE),
    }
    Ok(())
}
