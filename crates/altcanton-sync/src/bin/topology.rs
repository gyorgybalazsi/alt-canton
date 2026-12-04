//! Piece 3's admin client (T6). It orders one topology transaction through a running
//! synchronizer's admin call and prints the sequence and serial it took:
//!
//! ```text
//! altcanton-topology <synchronizer-url> add|remove member <id> [<base58-key>] [--sign <keypair>]...
//! altcanton-topology <synchronizer-url> add|remove hosting <party> <participant> [--sign <keypair>]...
//! altcanton-topology <synchronizer-url> add|remove party-key <party> <base58-key> [--sign <keypair>]...
//! altcanton-topology <synchronizer-url> add|remove vet <participant> <module> <bundle-dir> [--sign <keypair>]...
//! altcanton-topology <synchronizer-url> add|remove vet <participant> <module> <package-hex|component.wasm> <source-hex> [--sign <keypair>]...
//! ```
//!
//! **Code identity C5: `vet` names the package a participant runs as a module.** The participant's
//! own key co-signs it.
//!
//! **The overflow guarantee design's O2: a vetting names the source it was rebuilt from.** Given a
//! source bundle (`altcanton-bundle pack`), `vet` rebuilds it under the pinned recipe, checks the
//! rebuilt component's admission and its `module()` against the module, and vets the package it
//! rebuilt to, with the bundle's source id. It orders nothing when the rebuild fails. The second
//! form, a package as 64 hex digits or a component file plus a source id, rebuilds nothing: it is
//! the bypass the design accepts, for an operator who checked the source some other way.
//!
//! `just topology` runs it with the same arguments. The synchronizer fills the serial and
//! signs with the domain's topology key, so this client holds no topology key of its own.
//!
//! **Piece 5: each `--sign` is a consenting key** (K7, K8), a Solana CLI keypair file: the
//! member's own key for its admission and for a hosting on it, and an external party's own key
//! for its key and its hosting. The client asks the synchronizer for the serial, builds the hash
//! itself, and signs it with each file.
//!
//! **K12: a plain party name is completed** to `name::fingerprint` with the key that creates the
//! party: a `party-key`'s own key, or a hosting's first `--sign` key, which is the participant's
//! for a local party. A name that already carries `::` is passed as given.

use altcanton_model::topology::{Mapping, Op};
use altcanton_model::{PackageId, PartyId, SourceId};
use solana_address::Address;
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::path::PathBuf;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

const USAGE: &str = "usage: altcanton-topology <synchronizer-url> add|remove member <id> [<base58-key>] [--sign <keypair>]...\n       \
    altcanton-topology <synchronizer-url> add|remove hosting <party> <participant> [--sign <keypair>]...\n       \
    altcanton-topology <synchronizer-url> add|remove party-key <party> <base58-key> [--sign <keypair>]...\n       \
    altcanton-topology <synchronizer-url> add|remove vet <participant> <module> <bundle-dir> [--sign <keypair>]...\n       \
    altcanton-topology <synchronizer-url> add|remove vet <participant> <module> <package-hex|component.wasm> <source-hex> [--sign <keypair>]...";

fn key(s: &str, what: &str) -> Result<[u8; 32], String> {
    let key: Address = s.parse().map_err(|e| format!("{what}: not a public key: {e}"))?;
    Ok(key.to_bytes())
}

/// A package as 64 hex digits, or the SHA-256 of the component file at that path.
fn package(s: &str) -> Result<PackageId, String> {
    if let Some(p) = PackageId::from_hex(s) { return Ok(p); }
    let bytes = std::fs::read(s).map_err(|e| format!("package: {s} is neither 64 hex digits nor a readable file: {e}"))?;
    Ok(PackageId::of_bytes(&bytes))
}

/// The url, the op, the mapping and every `--sign` path, in the order given.
fn parse(args: &[String]) -> Result<(String, Op, Mapping, Vec<PathBuf>), String> {
    let mut positional = Vec::new();
    let mut signers = Vec::new();
    let mut args = args.iter();
    while let Some(a) = args.next() {
        if a == "--sign" {
            signers.push(PathBuf::from(args.next().ok_or_else(|| format!("--sign needs a keypair file\n{USAGE}"))?));
        } else {
            positional.push(a.as_str());
        }
    }
    let (url, op, rest) = match positional.as_slice() {
        [url, op, rest @ ..] => (url.to_string(), *op, rest),
        _ => return Err(USAGE.into()),
    };
    let op = match op {
        "add" => Op::Replace,
        "remove" => Op::Remove,
        other => return Err(format!("not add or remove: {other}\n{USAGE}")),
    };
    let mapping = match rest {
        ["member", id] => Mapping::Member { id: id.to_string(), key: None },
        ["member", id, k] => Mapping::Member { id: id.to_string(), key: Some(key(k, "member key")?) },
        ["hosting", party, participant] =>
            Mapping::Hosting { party: PartyId(party.to_string()), participant: participant.to_string() },
        ["party-key", party, k] => Mapping::PartyKey { party: PartyId(party.to_string()), key: key(k, "party key")? },
        ["vet", participant, module, dir] => {
            if !std::path::Path::new(dir).is_dir() {
                return Err(format!("vet: {dir} is no bundle directory; a package or component file needs its source id\n{USAGE}"));
            }
            let v = altcanton_bundle::vetting(std::path::Path::new(dir), module, &std::env::temp_dir())
                .map_err(|e| format!("vet: {e:#}"))?;
            eprintln!("rebuilt {dir} (source {}) to package {}, serving module {module}",
                v.source.to_hex(), v.package.to_hex());
            Mapping::VettedPackage { participant: participant.to_string(), module: module.to_string(),
                package: v.package, source: v.source }
        }
        ["vet", participant, module, p, s] => Mapping::VettedPackage { participant: participant.to_string(),
            module: module.to_string(), package: package(p)?,
            source: SourceId::from_hex(s).ok_or_else(|| format!("source: {s} is not 64 hex digits"))? },
        _ => return Err(USAGE.into()),
    };
    Ok((url, op, mapping, signers))
}

/// K12: a plain party name, completed with the fingerprint of the key that creates the party.
fn complete(mapping: Mapping, first_signer: Option<[u8; 32]>) -> Mapping {
    let named = |party: PartyId, key: Option<[u8; 32]>| match key {
        Some(k) if !party.0.contains("::") => PartyId::with_fingerprint(&party.0, &k),
        _ => party,
    };
    match mapping {
        Mapping::Hosting { party, participant } =>
            Mapping::Hosting { party: named(party, first_signer), participant },
        Mapping::PartyKey { party, key } => Mapping::PartyKey { party: named(party, Some(key)), key },
        member => member,
    }
}

#[tokio::main]
async fn main() -> Result<(), BoxError> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (url, op, mapping, paths) = parse(&args)?;
    let signers = paths.iter()
        .map(|p| solana_keypair::read_keypair_file(p).map_err(|e| format!("--sign {}: {e}", p.display())))
        .collect::<Result<Vec<Keypair>, String>>()?;
    let signers: Vec<&Keypair> = signers.iter().collect();
    let mapping = complete(mapping, signers.first().map(|k| k.pubkey().to_bytes()));
    let (sequence, serial) = altcanton_sync::topology::order_remote(&url, op, &mapping, &signers).await?;
    println!("{} {}: sequence {sequence}, serial {serial}", op.as_str(),
        altcanton_sync::topology::describe(&mapping));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> { s.split_whitespace().map(String::from).collect() }

    #[test]
    fn every_sign_flag_is_read_wherever_it_stands() {
        let k = Address::from([7; 32]).to_string();
        let (url, op, mapping, signers) =
            parse(&args(&format!("http://x --sign a.json add party-key bob {k} --sign b.json"))).unwrap();
        assert_eq!((url.as_str(), op), ("http://x", Op::Replace));
        assert_eq!(mapping, Mapping::PartyKey { party: PartyId("bob".into()), key: [7; 32] });
        assert_eq!(signers, vec![PathBuf::from("a.json"), PathBuf::from("b.json")]);
    }

    #[test]
    fn a_sign_flag_without_a_file_is_refused() {
        assert!(parse(&args("http://x add hosting alice p1 --sign")).unwrap_err().contains("--sign needs"));
    }

    #[test]
    fn a_plain_party_name_is_completed_by_the_key_that_creates_it() {
        let hosting = |party: &str| Mapping::Hosting { party: PartyId(party.into()), participant: "p1".into() };
        assert_eq!(complete(hosting("alice"), Some([4; 32])),
            Mapping::Hosting { party: PartyId::with_fingerprint("alice", &[4; 32]), participant: "p1".into() });
        let full = PartyId::with_fingerprint("alice", &[5; 32]).0;
        assert_eq!(complete(hosting(&full), Some([4; 32])), hosting(&full), "a full id is kept");
        assert_eq!(complete(hosting("alice"), None), hosting("alice"), "no signer, nothing to complete with");
        assert_eq!(complete(Mapping::PartyKey { party: PartyId("bob".into()), key: [6; 32] }, Some([4; 32])),
            Mapping::PartyKey { party: PartyId::with_fingerprint("bob", &[6; 32]), key: [6; 32] });
    }

    /// The bypass form: a hex package or a component file, with the source id the operator vouches
    /// for. Without the source id a file is refused, because no vetting goes without one (O-Q5).
    #[test]
    fn a_vetting_takes_a_hex_package_or_hashes_a_file_and_names_its_source() {
        let hex = PackageId([0xab; 32]).to_hex();
        let src = SourceId([0xcd; 32]).to_hex();
        let (_, op, mapping, _) = parse(&args(&format!("http://x remove vet p1 token {hex} {src}"))).unwrap();
        assert_eq!(op, Op::Remove);
        assert_eq!(mapping, Mapping::VettedPackage { participant: "p1".into(), module: "token".into(),
            package: PackageId([0xab; 32]), source: SourceId([0xcd; 32]) });
        let file = std::env::temp_dir().join(format!("altcanton-vet-{}.wasm", std::process::id()));
        std::fs::write(&file, b"component bytes").unwrap();
        let (_, _, mapping, _) = parse(&args(&format!("http://x add vet p1 token {} {src}", file.display()))).unwrap();
        let without = parse(&args(&format!("http://x add vet p1 token {}", file.display()))).unwrap_err();
        std::fs::remove_file(&file).unwrap();
        assert_eq!(mapping, Mapping::VettedPackage { participant: "p1".into(), module: "token".into(),
            package: PackageId::of_bytes(b"component bytes"), source: SourceId([0xcd; 32]) });
        assert!(without.contains("needs its source id"), "{without}");
        assert!(parse(&args(&format!("http://x add vet p1 token /no/such/file.wasm {src}"))).unwrap_err().contains("neither"));
        assert!(parse(&args(&format!("http://x add vet p1 token {hex} xyz"))).unwrap_err().contains("source: xyz"));
    }

    /// The bundle form rebuilds and checks the module before anything is ordered: a bundle
    /// directory that is no bundle fails in `parse`.
    #[test]
    fn a_bundle_that_does_not_rebuild_orders_nothing() {
        let dir = std::env::temp_dir().join(format!("altcanton-vet-dir-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let err = parse(&args(&format!("http://x add vet p1 token {}", dir.display()))).unwrap_err();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(err.starts_with("vet: ") && err.contains("BUNDLE"), "{err}");
    }

    #[test]
    fn a_party_key_needs_its_key() {
        assert!(parse(&args("http://x add party-key bob")).is_err());
    }
}
