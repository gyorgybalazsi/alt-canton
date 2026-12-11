//! Issue #315: a client for a participant's party management service, on its `--admin-listen`
//! address.
//!
//! ```text
//! altcanton-parties allocate <admin-url> [<hint>] [--domain <id>]
//! altcanton-parties list <admin-url> [--filter <prefix>]
//! altcanton-parties get <admin-url> <party>...
//! altcanton-parties id <admin-url>
//! ```
//!
//! `just parties` runs it. `allocate` prints the new party's id and the sequence its hosting was
//! ordered at; with no hint the participant draws a name. `list` reads every page, and prints one
//! party a line, with `local` when the participant hosts it and the domains it is hosted on.
//!
//! **`--token-file <path>`**, anywhere after the verb, sends the token in that file on every
//! call, for a participant started with `--auth` (issue #415), where every call needs a user
//! holding `ParticipantAdmin`. The admin address is plaintext, so there is no TLS flag.

use altcanton_proto::admin::party_management_service_client::PartyManagementServiceClient;
use altcanton_proto::admin::{AllocatePartyRequest, GetParticipantIdRequest, GetPartiesRequest,
    ListKnownPartiesRequest, PartyDetails};
use altcanton_auth::layer::Bearer;
use std::process::ExitCode;

type BoxError = Box<dyn std::error::Error>;

const USAGE: &str = "usage: altcanton-parties allocate <admin-url> [<hint>] [--domain <id>] [--token-file <path>]\n\
    \x20      altcanton-parties list <admin-url> [--filter <prefix>] [--token-file <path>]\n\
    \x20      altcanton-parties get <admin-url> <party>... [--token-file <path>]\n\
    \x20      altcanton-parties id <admin-url> [--token-file <path>]";

/// One parsed command line.
#[derive(Debug, PartialEq, Eq)]
enum Command {
    Allocate { url: String, hint: String, domain: String },
    List { url: String, filter: String },
    Get { url: String, parties: Vec<String> },
    Id { url: String },
}

fn parse(args: &[String]) -> Result<Command, String> {
    let (verb, rest) = args.split_first().ok_or(USAGE)?;
    let (url, rest) = rest.split_first().ok_or(USAGE)?;
    let url = url.clone();
    // `--domain` and `--filter` may stand anywhere after the URL.
    let flag = |name: &str, rest: &mut Vec<String>| -> Result<String, String> {
        match rest.iter().position(|a| a == name) {
            None => Ok(String::new()),
            Some(i) if i + 1 < rest.len() => { let v = rest.remove(i + 1); rest.remove(i); Ok(v) }
            Some(_) => Err(format!("{name} needs a value")),
        }
    };
    let mut rest = rest.to_vec();
    match verb.as_str() {
        "allocate" => {
            let domain = flag("--domain", &mut rest)?;
            if rest.len() > 1 { return Err(USAGE.into()); }
            Ok(Command::Allocate { url, hint: rest.pop().unwrap_or_default(), domain })
        }
        "list" => {
            let filter = flag("--filter", &mut rest)?;
            if !rest.is_empty() { return Err(USAGE.into()); }
            Ok(Command::List { url, filter })
        }
        "get" if !rest.is_empty() => Ok(Command::Get { url, parties: rest }),
        "id" if rest.is_empty() => Ok(Command::Id { url }),
        _ => Err(USAGE.into()),
    }
}

/// Takes `--token-file <path>` out of the arguments after the verb, wherever it stands.
fn token_file(args: &[String]) -> Result<(Vec<String>, Option<String>), String> {
    let mut rest = args.to_vec();
    let Some(i) = rest.iter().skip(1).position(|a| a == "--token-file").map(|i| i + 1) else {
        return Ok((rest, None));
    };
    if i + 1 >= rest.len() { return Err("--token-file needs a value".into()); }
    let path = rest.remove(i + 1);
    rest.remove(i);
    if rest.iter().skip(1).any(|a| a == "--token-file") { return Err("--token-file given twice".into()); }
    Ok((rest, Some(path)))
}

fn line(d: &PartyDetails) -> String {
    format!("{}{}\t{}", d.party, if d.is_local { "\tlocal" } else { "" }, d.domains.join(","))
}

async fn run(command: Command, token: Option<Bearer>) -> Result<(), BoxError> {
    let connect = |url: String| PartyManagementServiceClient::connect(url);
    match command {
        Command::Allocate { url, hint, domain } => {
            let r = connect(url).await?
                .allocate_party(Bearer::request(token.as_ref(), AllocatePartyRequest { party_id_hint: hint, domain })).await?.into_inner();
            let party = r.party_details.ok_or("the answer names no party")?.party;
            println!("{party}");
            eprintln!("hosted from sequence {}", r.sequence + 1);
        }
        Command::List { url, filter } => {
            let mut client = connect(url).await?;
            let mut page_token = String::new();
            loop {
                let r = client.list_known_parties(Bearer::request(token.as_ref(), ListKnownPartiesRequest {
                    page_token, page_size: 0, filter_party: filter.clone() })).await?.into_inner();
                for d in &r.party_details { println!("{}", line(d)); }
                if r.next_page_token.is_empty() { break; }
                page_token = r.next_page_token;
            }
        }
        Command::Get { url, parties } => {
            let r = connect(url).await?.get_parties(Bearer::request(token.as_ref(), GetPartiesRequest { parties })).await?.into_inner();
            for d in &r.party_details { println!("{}", line(d)); }
        }
        Command::Id { url } => {
            let r = connect(url).await?.get_participant_id(Bearer::request(token.as_ref(), GetParticipantIdRequest {})).await?.into_inner();
            println!("{}", r.participant_id);
        }
    }
    Ok(())
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let parsed = token_file(&args).and_then(|(args, path)| Ok((parse(&args)?, path)));
    let (command, path) = match parsed {
        Ok(c) => c,
        Err(e) => { eprintln!("{e}"); return ExitCode::from(2); }
    };
    let token = match path.map(|p| Bearer::from_file(std::path::Path::new(&p))).transpose() {
        Ok(t) => t,
        Err(e) => { eprintln!("{e}"); return ExitCode::from(2); }
    };
    match run(command, token).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // A gRPC refusal reads best as its own message and code.
            match e.downcast_ref::<tonic::Status>() {
                Some(s) => eprintln!("{:?}: {}", s.code(), s.message()),
                None => eprintln!("{e}"),
            }
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(s: &str) -> Vec<String> { s.split_whitespace().map(String::from).collect() }

    #[test]
    fn each_command_parses_with_its_flags_anywhere() {
        assert_eq!(parse(&args("allocate http://x alice")), Ok(Command::Allocate {
            url: "http://x".into(), hint: "alice".into(), domain: String::new() }));
        assert_eq!(parse(&args("allocate http://x --domain d alice")), Ok(Command::Allocate {
            url: "http://x".into(), hint: "alice".into(), domain: "d".into() }));
        assert_eq!(parse(&args("allocate http://x")), Ok(Command::Allocate {
            url: "http://x".into(), hint: String::new(), domain: String::new() }));
        assert_eq!(parse(&args("list http://x --filter a")), Ok(Command::List {
            url: "http://x".into(), filter: "a".into() }));
        assert_eq!(parse(&args("get http://x p q")), Ok(Command::Get {
            url: "http://x".into(), parties: vec!["p".into(), "q".into()] }));
        assert_eq!(parse(&args("id http://x")), Ok(Command::Id { url: "http://x".into() }));
    }

    #[test]
    fn a_malformed_line_is_refused() {
        for bad in ["", "allocate", "allocate http://x a b", "list http://x extra", "get http://x",
            "id http://x y", "frobnicate http://x"] {
            assert!(parse(&args(bad)).is_err(), "{bad}");
        }
        assert_eq!(parse(&args("allocate http://x --domain")), Err("--domain needs a value".into()));
    }

    #[test]
    fn the_token_file_is_taken_from_anywhere_after_the_verb() {
        assert_eq!(token_file(&args("id http://x --token-file t")), Ok((args("id http://x"), Some("t".into()))));
        assert_eq!(token_file(&args("allocate --token-file t http://x a")),
            Ok((args("allocate http://x a"), Some("t".into()))));
        assert_eq!(token_file(&args("list http://x")), Ok((args("list http://x"), None)));
        assert_eq!(token_file(&args("id http://x --token-file")), Err("--token-file needs a value".into()));
        assert!(token_file(&args("id http://x --token-file a --token-file b")).is_err());
    }
}
