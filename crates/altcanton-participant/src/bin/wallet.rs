//! Piece 5-3's wallet (K5): an external party's key, kept away from every participant.
//!
//! ```text
//! altcanton-wallet keygen <keypair-file>
//! altcanton-wallet pubkey <keypair-file>
//! altcanton-wallet id <name> <keypair-file>
//! altcanton-wallet submit <participant-url> <keypair-file> <name> --create <module>:<template> [field=value]...
//! altcanton-wallet submit <participant-url> <keypair-file> <name> --exercise <contract-id> <choice> [field=value]...
//! altcanton-wallet reassign <participant-url> <keypair-file> <name> <contract-id> <target-domain>
//! ```
//!
//! `just party` runs it, and adds `register`. A keypair file is a Solana CLI keypair file.
//! `<name>` is the party's plain name, completed to `name::fingerprint` with the file's key (K12).
//! A field value that parses as an integer is an `int`, `true` and `false` are a `bool`, and
//! anything else is a `str`.

use altcanton_model::PartyId;
use altcanton_participant::wallet;
use altcanton_proto::participant::submission_client::SubmissionClient;
use altcanton_proto::participant::{command, Arguments, Command, CreateCommand, ExerciseCommand,
    ReassignRequest, SubmitCommandsRequest};
use altcanton_proto::transaction as tx;
use altcanton_validation::topology::SigningKey;
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::process::ExitCode;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

const USAGE: &str = "usage: altcanton-wallet keygen <keypair-file>\n       \
    altcanton-wallet pubkey <keypair-file>\n       \
    altcanton-wallet id <name> <keypair-file>\n       \
    altcanton-wallet submit <participant-url> <keypair-file> <name> --create <module>:<template> [field=value]...\n       \
    altcanton-wallet submit <participant-url> <keypair-file> <name> --exercise <contract-id> <choice> [field=value]...\n       \
    altcanton-wallet reassign <participant-url> <keypair-file> <name> <contract-id> <target-domain>";

fn read(path: &str) -> Result<Keypair, BoxError> {
    solana_keypair::read_keypair_file(path).map_err(|e| format!("{path}: {e}").into())
}

fn party_of(name: &str, keypair: &Keypair) -> PartyId {
    PartyId::with_fingerprint(name, &keypair.pubkey().to_bytes())
}

/// `field=value` pairs, typed by the rule the module doc gives.
fn arguments(pairs: &[String]) -> Result<Arguments, String> {
    let fields = pairs.iter().map(|p| {
        let (key, raw) = p.split_once('=').ok_or_else(|| format!("not field=value: {p}"))?;
        let v = match raw {
            "true" => tx::value::V::Bool(true),
            "false" => tx::value::V::Bool(false),
            _ => raw.parse::<i64>().map(tx::value::V::Int).unwrap_or_else(|_| tx::value::V::Str(raw.into())),
        };
        Ok(tx::FieldEntry { key: key.into(), value: Some(tx::Value { v: Some(v) }) })
    }).collect::<Result<_, String>>()?;
    Ok(Arguments { fields })
}

/// The one command a `submit` line names.
fn command_of(rest: &[String]) -> Result<Command, String> {
    let kind = match rest {
        [flag, template, fields @ ..] if flag == "--create" => {
            let (module, name) = template.split_once(':')
                .ok_or_else(|| format!("not module:template: {template}"))?;
            command::Kind::Create(CreateCommand {
                code_ref: Some(tx::CodeRef { module: module.into(), name: name.into() }),
                arguments: Some(arguments(fields)?),
            })
        }
        [flag, target, choice, fields @ ..] if flag == "--exercise" => command::Kind::Exercise(ExerciseCommand {
            target: target.clone(),
            choice: choice.clone(),
            argument: Some(arguments(fields)?),
            code_ref: None,
        }),
        _ => return Err(USAGE.into()),
    };
    Ok(Command { kind: Some(kind) })
}

async fn run(args: &[String]) -> Result<(), BoxError> {
    match args {
        [cmd, path] if cmd == "keygen" => {
            let keypair = Keypair::new();
            let bytes: Vec<String> = keypair.to_bytes().iter().map(u8::to_string).collect();
            std::fs::write(path, format!("[{}]", bytes.join(",")))?;
            println!("{}", keypair.pubkey());
        }
        [cmd, path] if cmd == "pubkey" => println!("{}", read(path)?.pubkey()),
        [cmd, name, path] if cmd == "id" => println!("{}", party_of(name, &read(path)?).0),
        [cmd, url, path, name, rest @ ..] if cmd == "submit" => {
            let keypair = read(path)?;
            let party = party_of(name, &keypair);
            let key = SigningKey::from_bytes(keypair.secret_bytes());
            let request = SubmitCommandsRequest {
                // A new change on every call: this command is one submission, never a resend.
                command_id: altcanton_participant::dedup::fresh_command_id(),
                act_as: vec![party.0.clone()],
                // The participant mixes this with its own entropy.
                seed: Keypair::new().secret_bytes().to_vec(),
                commands: vec![command_of(rest)?],
                domain: None,
            };
            let mut client = SubmissionClient::connect(url.clone()).await?;
            let (reviewed, response) = wallet::submit(&mut client, request, &party, &key).await?;
            println!("prepared on domain {}, root hash {} (recomputed from {} views), ledger time {} µs",
                reviewed.domain, reviewed.root_hash, reviewed.views.len(), reviewed.ledger_time);
            for line in wallet::summary(&reviewed) {
                println!("  {line}");
            }
            println!("signed as {}; outcome {:?} at sequence {}{}", party.0, response.outcome(),
                response.sequence,
                if response.reason.is_empty() { String::new() } else { format!(": {}", response.reason) });
        }
        [cmd, url, path, name, contract, target] if cmd == "reassign" => {
            let keypair = read(path)?;
            let party = party_of(name, &keypair);
            let key = SigningKey::from_bytes(keypair.secret_bytes());
            let request = ReassignRequest { submitter: party.0.clone(), contract_id: contract.clone(),
                target: target.clone(), seed: Keypair::new().secret_bytes().to_vec() };
            let mut client = SubmissionClient::connect(url.clone()).await?;
            let (reviewed, response) = wallet::reassign(&mut client, request, &party, &key).await?;
            println!("prepared the unassignment of {} from {} to {}, root hash {} (recomputed)",
                contract, reviewed.domain, target, reviewed.root_hash);
            let half = |h: Option<altcanton_proto::participant::HalfOutcome>| h.map_or("not sent".to_string(),
                |h| format!("{:?} on {} at sequence {}", h.outcome(), h.domain, h.sequence));
            println!("signed as {}; unassign {}, assign {}", party.0, half(response.unassign),
                half(response.assign));
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
