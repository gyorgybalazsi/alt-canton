//! Piece 5-3's wallet (K5): an external party's key, kept away from every participant.
//!
//! ```text
//! altcanton-wallet keygen [--scheme ed25519|ml-dsa-65] <keypair-file>
//! altcanton-wallet pubkey <keypair-file>
//! altcanton-wallet id <name> <keypair-file>
//! altcanton-wallet allocate <admin-url> <keypair-file> <name> [--domain <id>]
//! altcanton-wallet submit <participant-url> <keypair-file>[,<keypair-file>]... <name> --create <module>:<template> [field[:kind]=value]...
//! altcanton-wallet submit <participant-url> <keypair-file>[,<keypair-file>]... <name> --exercise <contract-id> <choice> [field[:kind]=value]...
//! altcanton-wallet reassign <participant-url> <keypair-file>[,<keypair-file>]... <name> <contract-id> <target-domain>
//! ```
//!
//! **Issue #317: `--ca <pem>` checks an `https://` participant's certificate**, and
//! `--client-cert <pem>` with `--client-key <pem>` answer its `--tls-client-ca`.
//! **`--token-file <path>`** (stage A2) sends the token in that file as
//! `authorization: Bearer <token>` on every call, for a participant run with `--auth`; the
//! request then runs under the token's user. They may stand anywhere on the line.
//!
//! **`allocate` onboards the party through a participant's admin address** (#315 P4, R14): the
//! participant generates the party's key set and its hosting on itself, the wallet checks them
//! against its own key and name, signs both, and the participant co-signs the hosting and orders
//! them. No synchronizer admin call and no participant key file take part.
//!
//! `just party` runs it, and adds `register`, the older path through the synchronizer. A keypair file is a Solana CLI keypair file for an
//! Ed25519 key, or `ml-dsa-65:<seed hex>` for an ML-DSA-65 one (#285, stage B), which
//! `keygen --scheme ml-dsa-65` writes. `pubkey` prints an Ed25519 key as a Solana address and
//! any other as `<scheme>:<hex>`, the forms `altcanton-topology` reads.
//! `<name>` is the party's plain name, completed to `name::fingerprint` with the file's key (K12).
//! A party with a key set (#306 A4b) lists a file per key, comma-separated, and the wallet signs
//! with each: the first names the party, as `altcanton-topology`'s `party-key` does. List only
//! keys of a scheme the domain still accepts; a signature by a retired one is refused.
//! A field is `name=value` or `name:kind=value`. Without a kind, a value that parses as an
//! integer is an `int64`, `true` and `false` are a `bool`, and anything else is `text`. A kind
//! says what the value is: `int64`, `bool`, `text`, `party`, `cid`, `timestamp` (microseconds
//! since the epoch), `date` (days since the epoch) or `numeric` (decimal digits, whose scale is
//! the count after the point: `12.50` is scale 2). A contract's party field needs `:party`, because
//! a payload reads a party and a text strictly apart. A nested value has no command-line form.

use altcanton_auth::layer::Bearer;
use altcanton_auth::tls::{ClientTls, TOOL_FLAGS};
use altcanton_model::value::{Numeric, Value};
use altcanton_model::PartyId;
use altcanton_participant::wallet;
use altcanton_proto::admin::party_management_service_client::PartyManagementServiceClient;
use altcanton_proto::participant::submission_client::SubmissionClient;
use altcanton_proto::participant::{command, Arguments, Command, CreateCommand, ExerciseCommand,
    ReassignRequest, SubmitCommandsRequest};
use altcanton_proto::transaction as tx;
use altcanton_validation::topology::SigningKey;
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::process::ExitCode;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

const USAGE: &str = "usage: altcanton-wallet keygen [--scheme ed25519|ml-dsa-65] <keypair-file>\n       \
    altcanton-wallet pubkey <keypair-file>\n       \
    altcanton-wallet id <name> <keypair-file>\n       \
    altcanton-wallet allocate <admin-url> <keypair-file> <name> [--domain <id>]\n       \
    altcanton-wallet submit <participant-url> <keypair-file>[,<keypair-file>]... <name> --create <module>:<template> [field[:kind]=value]...\n       \
    altcanton-wallet submit <participant-url> <keypair-file>[,<keypair-file>]... <name> --exercise <contract-id> <choice> [field[:kind]=value]...\n       \
    altcanton-wallet reassign <participant-url> <keypair-file>[,<keypair-file>]... <name> <contract-id> <target-domain>\n\n\
    Over TLS, give an https:// url and --ca <pem>, with --client-cert <pem> --client-key <pem>\n\
    when the participant requires a client certificate. With --auth on the participant, give\n\
    --token-file <path>.";

fn read(path: &str) -> Result<SigningKey, BoxError> {
    Ok(SigningKey::read_key_file(std::path::Path::new(path))?)
}

/// Every key of a comma-separated list of keypair files, in order (A4b), and the party the
/// first one names.
fn keys_of(name: &str, paths: &str) -> Result<(PartyId, Vec<SigningKey>), BoxError> {
    let keys = paths.split(',').map(read).collect::<Result<Vec<_>, _>>()?;
    let party = party_of(name, &keys[0]);
    Ok((party, keys))
}

fn party_of(name: &str, key: &SigningKey) -> PartyId {
    PartyId::with_fingerprint(name, key.public_key())
}

/// A key as `altcanton-topology` reads it: an Ed25519 key as a Solana address, so the
/// wallet prints what it printed before stage B, and any other as `<scheme>:<hex>`.
fn printable(key: &altcanton_model::PublicKey) -> String {
    match key.as_ed25519() {
        Some(k) => solana_address::Address::from(k).to_string(),
        None => key.to_string(),
    }
}

/// `field=value` pairs, typed by the rule the module doc gives.
fn arguments(pairs: &[String]) -> Result<Arguments, String> {
    let fields = pairs.iter().map(|p| {
        let (lhs, raw) = p.split_once('=').ok_or_else(|| format!("not field=value: {p}"))?;
        let (key, kind) = match lhs.split_once(':') {
            Some((k, kind)) => (k, Some(kind)),
            None => (lhs, None),
        };
        let v = value_of(kind, raw).map_err(|e| format!("{p}: {e}"))?;
        Ok(tx::FieldEntry { key: key.into(), value: Some(altcanton_proto::codec::value_to_proto(&v)) })
    }).collect::<Result<_, String>>()?;
    Ok(Arguments { fields })
}

/// One command-line value, by the rule the module doc gives.
fn value_of(kind: Option<&str>, raw: &str) -> Result<Value, String> {
    let int = |raw: &str| raw.parse::<i64>().map_err(|_| format!("{raw} is not an integer"));
    Ok(match kind {
        None => match raw {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => raw.parse::<i64>().map(Value::Int64).unwrap_or_else(|_| Value::Text(raw.into())),
        },
        Some("int64") => Value::Int64(int(raw)?),
        Some("bool") => Value::Bool(raw.parse().map_err(|_| format!("{raw} is not true or false"))?),
        Some("text") => Value::Text(raw.into()),
        Some("party") => Value::Party(raw.into()),
        Some("cid") => Value::ContractId(raw.into()),
        Some("timestamp") => Value::Timestamp(int(raw)?),
        Some("date") => Value::Date(raw.parse().map_err(|_| format!("{raw} is not a day count"))?),
        Some("numeric") => {
            let (whole, frac) = raw.split_once('.').unwrap_or((raw, ""));
            let digits = format!("{whole}{frac}");
            let mantissa = digits.parse::<i128>().map_err(|_| format!("{raw} is not a decimal"))?;
            let scale = u8::try_from(frac.len()).map_err(|_| format!("{raw} has too many decimals"))?;
            Value::Numeric(Numeric::new(mantissa, scale).map_err(|e| e.to_string())?)
        }
        Some(other) => return Err(format!("{other} is not a kind")),
    })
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

/// The participant at `url`, over TLS for an `https://` one (issue #317).
async fn connect(url: &str, tls: Option<&ClientTls>) -> Result<SubmissionClient<tonic::transport::Channel>, BoxError> {
    Ok(SubmissionClient::new(altcanton_auth::tls::endpoint(url, tls)?.connect().await?))
}

/// Write a fresh key of `scheme` to a new file at `path`, readable by its owner alone, and
/// print its public half. An existing file is never overwritten, as `solana-keygen` refuses
/// to without `--force`.
fn keygen(scheme: &str, path: &str) -> Result<(), BoxError> {
    let (text, public) = match scheme {
        "ed25519" => {
            let keypair = Keypair::new();
            let bytes: Vec<String> = keypair.to_bytes().iter().map(u8::to_string).collect();
            (zeroize::Zeroizing::new(format!("[{}]", bytes.join(","))), keypair.pubkey().to_string())
        }
        "ml-dsa-65" => {
            let key = SigningKey::generate_ml_dsa_65()?;
            (key.to_key_file().expect("an ML-DSA-65 key has a key file"), printable(key.public_key()))
        }
        other => return Err(format!("{other} is not a scheme: ed25519 or ml-dsa-65").into()),
    };
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path).map_err(|e| format!("{path}: {e}"))?;
    std::io::Write::write_all(&mut file, text.as_bytes())?;
    println!("{public}");
    Ok(())
}

async fn run(args: &[String], tls: Option<&ClientTls>, token: Option<&Bearer>) -> Result<(), BoxError> {
    match args {
        [cmd, path] if cmd == "keygen" => keygen("ed25519", path)?,
        [cmd, flag, scheme, path] if cmd == "keygen" && flag == "--scheme" => keygen(scheme, path)?,
        [cmd, path] if cmd == "pubkey" => println!("{}", printable(read(path)?.public_key())),
        [cmd, name, path] if cmd == "id" => println!("{}", party_of(name, &read(path)?).0),
        [cmd, url, path, name, rest @ ..] if cmd == "allocate" => {
            let domain = match rest {
                [] => "",
                [flag, d] if flag == "--domain" => d.as_str(),
                _ => return Err(USAGE.into()),
            };
            let key = read(path)?;
            let mut client = PartyManagementServiceClient::new(
                altcanton_auth::tls::endpoint(url, tls)?.connect().await?);
            let (reviewed, response) = wallet::allocate(&mut client, domain, name, &key, token).await?;
            println!("{} is hosted on {} with Confirmation on domain {}, from sequence {}; only its own key \
                can submit for it", response.party_id, reviewed.host, reviewed.domain, response.sequence + 1);
        }
        [cmd, url, path, name, rest @ ..] if cmd == "submit" => {
            let (party, keys) = keys_of(name, path)?;
            let keys: Vec<&SigningKey> = keys.iter().collect();
            let request = SubmitCommandsRequest { disclosed_contracts: vec![],
                // A new change on every call: this command is one submission, never a resend.
                command_id: altcanton_participant::dedup::fresh_command_id(),
                act_as: vec![party.0.clone()],
                // The participant mixes this with its own entropy.
                seed: Keypair::new().secret_bytes().to_vec(),
                commands: vec![command_of(rest)?],
                domain: None,
                // Empty: the participant takes the token's user (#317, D7).
                user_id: String::new(),
            };
            let mut client = connect(url, tls).await?;
            let (reviewed, response) = wallet::submit_with(&mut client, request, &party, &keys, token).await?;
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
            let (party, keys) = keys_of(name, path)?;
            let keys: Vec<&SigningKey> = keys.iter().collect();
            let request = ReassignRequest { submitter: party.0.clone(), contract_id: contract.clone(),
                target: target.clone(), seed: Keypair::new().secret_bytes().to_vec(), user_id: String::new() };
            let mut client = connect(url, tls).await?;
            let (reviewed, response) = wallet::reassign_with(&mut client, request, &party, &keys, token).await?;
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

/// `--token-file <path>` taken out of `args`, wherever it stands.
fn take_token(args: Vec<String>) -> Result<(Vec<String>, Option<Bearer>), String> {
    let (mut rest, mut token) = (Vec::new(), None);
    let mut it = args.into_iter();
    while let Some(a) = it.next() {
        if a == "--token-file" {
            let path = it.next().ok_or("--token-file needs a value")?;
            if token.is_some() { return Err("--token-file is given twice".into()); }
            token = Some(Bearer::from_file(std::path::Path::new(&path))?);
        } else {
            rest.push(a);
        }
    }
    Ok((rest, token))
}

#[tokio::main]
async fn main() -> ExitCode {
    let outcome = match altcanton_auth::tls::take_client_flags(std::env::args().skip(1), TOOL_FLAGS)
        .and_then(|(args, tls)| take_token(args).map(|(args, token)| (args, tls, token)))
    {
        // Only `allocate`, `submit` and `reassign` dial; a TLS flag or a token on any other
        // command would go unused.
        Ok((args, tls, token)) if (tls.is_some() || token.is_some())
            && !matches!(args.first().map(String::as_str), Some("allocate" | "submit" | "reassign")) =>
            Err("--ca, --client-cert, --client-key and --token-file apply only to allocate, submit and reassign".into()),
        Ok((args, tls, token)) => run(&args, tls.as_ref(), token.as_ref()).await,
        Err(e) => Err(e.into()),
    };
    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kind_types_a_value_and_its_absence_falls_back_to_the_guess() {
        assert_eq!(value_of(None, "7"), Ok(Value::Int64(7)));
        assert_eq!(value_of(None, "true"), Ok(Value::Bool(true)));
        assert_eq!(value_of(None, "alice"), Ok(Value::Text("alice".into())));
        assert_eq!(value_of(Some("party"), "alice::12"), Ok(Value::Party("alice::12".into())));
        assert_eq!(value_of(Some("text"), "7"), Ok(Value::Text("7".into())));
        assert_eq!(value_of(Some("cid"), "00ab"), Ok(Value::ContractId("00ab".into())));
        assert_eq!(value_of(Some("numeric"), "-12.50"), Ok(Value::Numeric(Numeric::new(-1250, 2).unwrap())));
        assert_eq!(value_of(Some("numeric"), "3"), Ok(Value::Numeric(Numeric::new(3, 0).unwrap())));
        assert_eq!(value_of(Some("date"), "-1"), Ok(Value::Date(-1)));
        assert!(value_of(Some("int64"), "x").is_err());
        assert!(value_of(Some("float"), "1").is_err());
    }

    /// #285 stage B: `keygen` writes a key file of either scheme that reads back as that
    /// scheme, readable by its owner alone, and never overwrites an existing file.
    #[test]
    fn keygen_writes_a_private_new_file_of_either_scheme() {
        let dir = std::env::temp_dir().join(format!("altcanton-wallet-keygen-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for scheme in ["ed25519", "ml-dsa-65"] {
            let path = dir.join(scheme);
            let path_str = path.to_str().unwrap();
            keygen(scheme, path_str).unwrap();
            assert_eq!(read(path_str).unwrap().scheme().as_str(), scheme);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600, "{scheme}");
            }
            let before = std::fs::read(&path).unwrap();
            assert!(keygen(scheme, path_str).is_err(), "{scheme}: an existing file is never overwritten");
            assert_eq!(std::fs::read(&path).unwrap(), before);
        }
        assert!(keygen("rsa", dir.join("rsa").to_str().unwrap()).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
