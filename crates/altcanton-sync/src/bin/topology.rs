//! Piece 3's admin client (T6). It orders one topology transaction through a running
//! synchronizer's admin call and prints the sequence and serial it took:
//!
//! ```text
//! altcanton-topology <synchronizer-url> add|remove member <id> [<base58-key>]
//! altcanton-topology <synchronizer-url> add|remove hosting <party> <participant>
//! ```
//!
//! `cargo xtask topology` runs it with the same arguments. The synchronizer fills the serial and
//! signs with the domain's topology key, so this client holds no key of its own.

use altcanton_model::topology::{Mapping, Op};
use altcanton_model::PartyId;
use solana_address::Address;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

const USAGE: &str = "usage: altcanton-topology <synchronizer-url> add|remove member <id> [<base58-key>]\n       \
    altcanton-topology <synchronizer-url> add|remove hosting <party> <participant>";

fn parse(args: &[String]) -> Result<(String, Op, Mapping), String> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (url, op, rest) = match args.as_slice() {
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
        ["member", id, key] => {
            let key: Address = key.parse().map_err(|e| format!("member key: not a public key: {e}"))?;
            Mapping::Member { id: id.to_string(), key: Some(key.to_bytes()) }
        }
        ["hosting", party, participant] =>
            Mapping::Hosting { party: PartyId(party.to_string()), participant: participant.to_string() },
        _ => return Err(USAGE.into()),
    };
    Ok((url, op, mapping))
}

#[tokio::main]
async fn main() -> Result<(), BoxError> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (url, op, mapping) = parse(&args)?;
    let (sequence, serial) = altcanton_sync::topology::order_remote(&url, op, &mapping).await?;
    println!("{} {}: sequence {sequence}, serial {serial}", op.as_str(),
        altcanton_sync::topology::describe(&mapping));
    Ok(())
}
