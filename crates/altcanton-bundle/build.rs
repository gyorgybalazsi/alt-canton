//! Records the platform's source as this tool is built: every tracked file of the crates a guest
//! builds against but does not write, and of the contract WIT, by path and SHA-256. `verify`
//! refuses a bundle whose copies differ, because an operator vetting a package reads the guest,
//! not these.

use sha2::{Digest, Sha256};
use std::path::Path;
use std::process::Command;

const PLATFORM: &[&str] = &["crates/altcanton-contract", "crates/altcanton-contract-macros", "crates/altcanton-execution/wit"];

fn main() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut out = String::from("/// The platform's tracked files, by path and SHA-256, as this tool was built.\npub const PLATFORM_FILES: &[(&str, [u8; 32])] = &[\n");
    for dir in PLATFORM {
        println!("cargo::rerun-if-changed={}", repo.join(dir).display());
        let ls = Command::new("git").current_dir(&repo).args(["ls-files", "-z", "--", dir]).output()
            .expect("the bundle tool's build needs git, to list the platform's tracked files");
        assert!(ls.status.success() && !ls.stdout.is_empty(), "git lists no file under {dir}");
        let mut files: Vec<&str> = ls.stdout.split(|b| *b == 0).filter(|f| !f.is_empty())
            .map(|f| std::str::from_utf8(f).expect("a platform path is not UTF-8")).collect();
        files.sort();
        for f in files {
            let hash: [u8; 32] = Sha256::digest(std::fs::read(repo.join(f)).expect("reading a platform file")).into();
            out.push_str(&format!("    ({f:?}, {hash:?}),\n"));
        }
    }
    out.push_str(&format!("];\n/// The directories those files sit in.\npub const PLATFORM_DIRS: &[&str] = &{PLATFORM:?};\n"));
    std::fs::write(Path::new(&std::env::var("OUT_DIR").unwrap()).join("platform.rs"), out).unwrap();
}
