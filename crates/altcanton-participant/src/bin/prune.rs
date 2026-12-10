//! Issue #254: a client for a participant's pruning service, on its `--admin-listen` address.
//!
//! ```text
//! altcanton-prune prune <admin-url> <offset> [--state match|match-mismatch|all]
//! altcanton-prune safe <admin-url> [<before-or-at>] [--state match|match-mismatch|all]
//! altcanton-prune no-wait get <admin-url>
//! altcanton-prune no-wait set|reset <admin-url> <domain> <participant>...
//! ```
//!
//! `just prune`, `just prune-safe` and `just prune-no-wait` run it. `prune` returns once the
//! participant has pruned up to `<offset>`, or prints the refusal, which names the domain, the
//! bound and the largest safe offset. `safe` prints the largest offset a prune may reach whose
//! updates are stamped at or before `<before-or-at>` (microseconds since the epoch; omitted,
//! any time), or `none`. `--state` is Canton's `SafeToPruneCommitmentState`, `match` by default.

use altcanton_proto::pruning::get_safe_pruning_offset_response::Response as Safe;
use altcanton_proto::pruning::pruning_service_client::PruningServiceClient;
use altcanton_proto::pruning::{self as pb, SafeToPruneCommitmentState as State};
use std::process::ExitCode;

type BoxError = Box<dyn std::error::Error>;

const USAGE: &str = "usage: altcanton-prune prune <admin-url> <offset> [--state match|match-mismatch|all]\n\
    \x20      altcanton-prune safe <admin-url> [<before-or-at>] [--state match|match-mismatch|all]\n\
    \x20      altcanton-prune no-wait get <admin-url>\n\
    \x20      altcanton-prune no-wait set|reset <admin-url> <domain> <participant>...";

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Prune { url: String, offset: i64, state: Option<State> },
    Safe { url: String, before_or_at: i64, state: Option<State> },
    NoWaitGet { url: String },
    NoWait { set: bool, url: String, domain: String, participants: Vec<String> },
}

fn parse(args: &[String]) -> Result<Command, String> {
    let mut rest = args.to_vec();
    let state = match rest.iter().position(|a| a == "--state") {
        None => None,
        Some(i) if i + 1 < rest.len() => {
            let v = rest.remove(i + 1);
            rest.remove(i);
            Some(match v.as_str() {
                "match" => State::Match,
                "match-mismatch" => State::MatchMismatch,
                "all" => State::All,
                other => return Err(format!("--state {other}: not match, match-mismatch or all")),
            })
        }
        Some(_) => return Err("--state needs a value".into()),
    };
    let number = |s: &str, what: &str| s.parse::<i64>().map_err(|_| format!("{what}: not a number: {s}"));
    let words: Vec<&str> = rest.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["prune", url, offset] => Ok(Command::Prune { url: url.to_string(), offset: number(offset, "offset")?, state }),
        ["safe", url] => Ok(Command::Safe { url: url.to_string(), before_or_at: i64::MAX, state }),
        ["safe", url, t] => Ok(Command::Safe { url: url.to_string(), before_or_at: number(t, "before-or-at")?, state }),
        ["no-wait", "get", url] if state.is_none() => Ok(Command::NoWaitGet { url: url.to_string() }),
        ["no-wait", verb @ ("set" | "reset"), url, domain, participants @ ..] if !participants.is_empty() && state.is_none() =>
            Ok(Command::NoWait { set: *verb == "set", url: url.to_string(), domain: domain.to_string(),
                participants: participants.iter().map(|p| p.to_string()).collect() }),
        _ => Err(USAGE.into()),
    }
}

fn setups(label: &str, s: &[pb::WaitCommitmentsSetup]) {
    for w in s {
        let domains = w.synchronizers.as_ref().map(|d| d.synchronizer_ids.join(",")).unwrap_or_default();
        println!("{label}\t{}\t{domains}", w.counter_participant_uid);
    }
}

async fn run(command: Command) -> Result<(), BoxError> {
    let connect = |url: String| PruningServiceClient::connect(url);
    match command {
        Command::Prune { url, offset, state } => {
            connect(url).await?.prune(pb::PruneRequest { prune_up_to: offset,
                counter_participants_commitments_state: state.map(|s| s as i32) }).await?;
            println!("pruned up to {offset}");
        }
        Command::Safe { url, before_or_at, state } => {
            let mut client = connect(url).await?;
            // The service caps the answer at the ledger end it is given; the largest offset
            // there is stands for "the participant's own".
            let r = client.get_safe_pruning_offset(pb::GetSafePruningOffsetRequest { before_or_at,
                ledger_end: i64::MAX, counter_participants_commitments_state: state.map(|s| s as i32) })
                .await?.into_inner();
            match r.response {
                Some(Safe::SafePruningOffset(o)) => println!("{o}"),
                _ => println!("none"),
            }
        }
        Command::NoWaitGet { url } => {
            let r = connect(url).await?.get_no_wait_commitments_from(pb::GetNoWaitCommitmentsFromRequest {
                synchronizer_ids: vec![], participant_uids: vec![] }).await?.into_inner();
            setups("no-wait", &r.ignored_participants);
            setups("wait", &r.not_ignored_participants);
        }
        Command::NoWait { set, url, domain, participants } => {
            let mut client = connect(url).await?;
            if set {
                client.set_no_wait_commitments_from(pb::SetNoWaitCommitmentsFromRequest {
                    counter_participant_ids: participants, synchronizer_ids: vec![domain] }).await?;
            } else {
                client.reset_no_wait_commitments_from(pb::ResetNoWaitCommitmentsFromRequest {
                    counter_participant_ids: participants, synchronizer_ids: vec![domain] }).await?;
            }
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
    fn each_command_parses_and_a_malformed_one_is_refused() {
        assert_eq!(parse(&args("prune http://h 7")).unwrap(),
            Command::Prune { url: "http://h".into(), offset: 7, state: None });
        assert_eq!(parse(&args("prune http://h 7 --state all")).unwrap(),
            Command::Prune { url: "http://h".into(), offset: 7, state: Some(State::All) });
        assert_eq!(parse(&args("safe http://h")).unwrap(),
            Command::Safe { url: "http://h".into(), before_or_at: i64::MAX, state: None });
        assert_eq!(parse(&args("safe --state match-mismatch http://h 99")).unwrap(),
            Command::Safe { url: "http://h".into(), before_or_at: 99, state: Some(State::MatchMismatch) });
        assert_eq!(parse(&args("no-wait set http://h d p1 p2")).unwrap(),
            Command::NoWait { set: true, url: "http://h".into(), domain: "d".into(), participants: vec!["p1".into(), "p2".into()] });
        assert_eq!(parse(&args("no-wait get http://h")).unwrap(), Command::NoWaitGet { url: "http://h".into() });
        for bad in ["", "prune http://h", "prune http://h x", "safe", "no-wait set http://h d",
            "prune http://h 7 --state some", "no-wait get http://h --state all"] {
            assert!(parse(&args(bad)).is_err(), "{bad}");
        }
    }
}
