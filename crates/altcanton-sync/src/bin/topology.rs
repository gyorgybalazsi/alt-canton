//! Piece 3's admin client (T6). It orders one topology transaction through a running
//! synchronizer's admin call and prints the sequence and serial it took:
//!
//! ```text
//! altcanton-topology <synchronizer-url> add|remove member <id> [<base58-key>] [--sign <keypair>]...
//! altcanton-topology <synchronizer-url> add|remove hosting <party> <participant> [--sign <keypair>]...
//! altcanton-topology <synchronizer-url> add|remove party-key <party> <base58-key> [--sign <keypair>]...
//! ```
//!
//! `cargo xtask topology` runs it with the same arguments. The synchronizer fills the serial and
//! signs with the domain's topology key, so this client holds no topology key of its own.
//!
//! **Piece 5: each `--sign` is a consenting key** (K7, K8), a Solana CLI keypair file: the
//! member's own key for its admission and for a hosting on it, and an external party's own key
//! for its key and its hosting. The client asks the synchronizer for the serial, builds the hash
//! itself, and signs it with each file.

use altcanton_model::topology::{Mapping, Op};
use altcanton_model::PartyId;
use solana_address::Address;
use solana_keypair::Keypair;
use std::path::PathBuf;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

const USAGE: &str = "usage: altcanton-topology <synchronizer-url> add|remove member <id> [<base58-key>] [--sign <keypair>]...\n       \
    altcanton-topology <synchronizer-url> add|remove hosting <party> <participant> [--sign <keypair>]...\n       \
    altcanton-topology <synchronizer-url> add|remove party-key <party> <base58-key> [--sign <keypair>]...";

fn key(s: &str, what: &str) -> Result<[u8; 32], String> {
    let key: Address = s.parse().map_err(|e| format!("{what}: not a public key: {e}"))?;
    Ok(key.to_bytes())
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
        _ => return Err(USAGE.into()),
    };
    Ok((url, op, mapping, signers))
}

#[tokio::main]
async fn main() -> Result<(), BoxError> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (url, op, mapping, paths) = parse(&args)?;
    let signers = paths.iter()
        .map(|p| solana_keypair::read_keypair_file(p).map_err(|e| format!("--sign {}: {e}", p.display())))
        .collect::<Result<Vec<Keypair>, String>>()?;
    let signers: Vec<&Keypair> = signers.iter().collect();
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
    fn a_party_key_needs_its_key() {
        assert!(parse(&args("http://x add party-key bob")).is_err());
    }
}
