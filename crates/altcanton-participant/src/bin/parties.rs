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

use altcanton_proto::admin::party_management_service_client::PartyManagementServiceClient;
use altcanton_proto::admin::{AllocatePartyRequest, GetParticipantIdRequest, GetPartiesRequest,
    ListKnownPartiesRequest, PartyDetails};
use std::process::ExitCode;

type BoxError = Box<dyn std::error::Error>;

const USAGE: &str = "usage: altcanton-parties allocate <admin-url> [<hint>] [--domain <id>]\n\
    \x20      altcanton-parties list <admin-url> [--filter <prefix>]\n\
    \x20      altcanton-parties get <admin-url> <party>...\n\
    \x20      altcanton-parties id <admin-url>";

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

fn line(d: &PartyDetails) -> String {
    format!("{}{}\t{}", d.party, if d.is_local { "\tlocal" } else { "" }, d.domains.join(","))
}

async fn run(command: Command) -> Result<(), BoxError> {
    let connect = |url: String| PartyManagementServiceClient::connect(url);
    match command {
        Command::Allocate { url, hint, domain } => {
            let r = connect(url).await?
                .allocate_party(AllocatePartyRequest { party_id_hint: hint, domain }).await?.into_inner();
            let party = r.party_details.ok_or("the answer names no party")?.party;
            println!("{party}");
            eprintln!("hosted from sequence {}", r.sequence + 1);
        }
        Command::List { url, filter } => {
            let mut client = connect(url).await?;
            let mut page_token = String::new();
            loop {
                let r = client.list_known_parties(ListKnownPartiesRequest {
                    page_token, page_size: 0, filter_party: filter.clone() }).await?.into_inner();
                for d in &r.party_details { println!("{}", line(d)); }
                if r.next_page_token.is_empty() { break; }
                page_token = r.next_page_token;
            }
        }
        Command::Get { url, parties } => {
            let r = connect(url).await?.get_parties(GetPartiesRequest { parties }).await?.into_inner();
            for d in &r.party_details { println!("{}", line(d)); }
        }
        Command::Id { url } => {
            let r = connect(url).await?.get_participant_id(GetParticipantIdRequest {}).await?.into_inner();
            println!("{}", r.participant_id);
        }
    }
    Ok(())
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = match parse(&args) {
        Ok(c) => c,
        Err(e) => { eprintln!("{e}"); return ExitCode::from(2); }
    };
    match run(command).await {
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
}
