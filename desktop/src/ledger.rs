//! What the window asks of a participant: its store, read through `altcanton_view::browse`, and
//! its submission service, over the same gRPC a client in any other language would use.
//!
//! Every function returns `Result<_, String>`, because an error ends as one line in the window
//! and nothing branches on its kind.

use crate::args::parse_fields;
use altcanton_proto::codec::args_to_proto;
use altcanton_proto::participant::{
    command, submission_client::SubmissionClient, Arguments, Command, CreateCommand,
    ExerciseCommand, HalfOutcome, Outcome, ReassignRequest, SubmitCommandsRequest,
    SubmitCommandsResponse,
};
use altcanton_proto::transaction::CodeRef;
use altcanton_view::browse::{self, ContractSummary, DomainCursor, TopologyEntry, TransactionSummary};
use altcanton_validation::StoreError;
use altcanton_view::ParticipantStore;
use std::sync::Arc;
use std::time::Duration;

/// How many transactions a refresh reads, newest first.
pub const TRANSACTION_LIMIT: i64 = 200;

/// A connected store. A newtype so the window's message can derive `Debug`, which the store
/// does not implement.
#[derive(Clone)]
pub struct Store(pub Arc<ParticipantStore>);

impl std::fmt::Debug for Store {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("Store") }
}

/// How long a connection may take. neo4rs retries a refused connection with backoff for far longer
/// than a person waits at a window, so an address with nothing behind it would show "connecting…"
/// with no end.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(8);

pub async fn connect(uri: String, user: String, password: String) -> Result<Store, String> {
    let attempt = async {
        // The node name only labels this reader's events; the window writes nothing.
        let store = ParticipantStore::connect("desktop", &uri, &user, &password).await.map_err(|e| e.to_string())?;
        // A pool connects lazily, so a wrong address or password shows here and not at the first read.
        browse::domains(&store).await.map_err(|e| e.to_string())?;
        Ok(Store(Arc::new(store)))
    };
    tokio::time::timeout(CONNECT_TIMEOUT, attempt).await
        .unwrap_or_else(|_| Err(format!("no answer from {uri} within {} s", CONNECT_TIMEOUT.as_secs())))
}

/// One refresh's worth of the store.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub domains: Vec<DomainCursor>,
    pub contracts: Vec<ContractSummary>,
    pub transactions: Vec<TransactionSummary>,
    pub topology: Vec<TopologyEntry>,
    pub parties: Vec<String>,
}

pub async fn load(store: Store) -> Result<Snapshot, String> {
    let s = &store.0;
    let e = |e: StoreError| e.to_string();
    Ok(Snapshot {
        domains: browse::domains(s).await.map_err(e)?,
        // Archived ones too: the window filters, so the toggle needs no reread.
        contracts: browse::contracts(s, true).await.map_err(e)?,
        transactions: browse::transactions(s, TRANSACTION_LIMIT).await.map_err(e)?,
        topology: browse::topology(s).await.map_err(e)?,
        parties: browse::parties(s).await.map_err(e)?,
    })
}

/// What the command form sends.
#[derive(Debug, Clone)]
pub enum CommandSpec {
    Create { module: String, template: String },
    Exercise { target: String, choice: String },
}

/// A fresh 32-byte seed. A contract id folds the seed in, so two submissions with one seed and
/// one payload would mint the same id; the operating system's randomness keeps them apart.
fn seed() -> Result<Vec<u8>, String> {
    let mut s = vec![0u8; 32];
    getrandom::fill(&mut s).map_err(|e| e.to_string())?;
    Ok(s)
}

/// Submit one command as `act_as`, and describe what the participant answered.
pub async fn submit(endpoint: String, act_as: String, spec: CommandSpec, args_text: String,
    domain: Option<String>) -> Result<String, String>
{
    let fields = args_to_proto(&parse_fields(&args_text)?);
    let kind = match spec {
        CommandSpec::Create { module, template } => command::Kind::Create(CreateCommand {
            code_ref: Some(CodeRef { module, name: template }),
            arguments: Some(Arguments { fields }),
        }),
        CommandSpec::Exercise { target, choice } => command::Kind::Exercise(ExerciseCommand {
            target, choice, argument: Some(Arguments { fields }), code_ref: None,
        }),
    };
    let request = SubmitCommandsRequest {
        act_as: vec![act_as],
        seed: seed()?,
        commands: vec![Command { kind: Some(kind) }],
        domain,
    };
    let mut client = SubmissionClient::connect(endpoint).await.map_err(|e| e.to_string())?;
    let response = client.submit_commands(request).await.map_err(|s| s.message().to_string())?;
    Ok(describe(&response.into_inner()))
}

/// Move one contract to `target`, as `submitter`.
pub async fn reassign(endpoint: String, submitter: String, contract_id: String, target: String)
    -> Result<String, String>
{
    let request = ReassignRequest { submitter, contract_id, target, seed: seed()? };
    let mut client = SubmissionClient::connect(endpoint).await.map_err(|e| e.to_string())?;
    let r = client.reassign(request).await.map_err(|s| s.message().to_string())?.into_inner();
    let half = |name: &str, h: &Option<HalfOutcome>| match h {
        None => format!("{name}: not sent"),
        Some(h) => format!("{name}: {} on {} at {}{}", outcome(h.outcome), h.domain, h.sequence, reason(&h.reason)),
    };
    Ok(format!("{}; {} ({} attempt{})", half("unassign", &r.unassign), half("assign", &r.assign),
        r.assign_attempts, if r.assign_attempts == 1 { "" } else { "s" }))
}

fn outcome(o: i32) -> &'static str {
    match Outcome::try_from(o) {
        Ok(Outcome::Applied) => "applied",
        Ok(Outcome::Rejected) => "rejected",
        Ok(Outcome::Skipped) => "skipped",
        Ok(Outcome::PartiallyApplied) => "partially applied",
        _ => "unknown outcome",
    }
}

fn reason(r: &str) -> String { if r.is_empty() { String::new() } else { format!(": {r}") } }

fn describe(r: &SubmitCommandsResponse) -> String {
    format!("{} on {}, ordered at {}, verdict at {}{}", outcome(r.outcome), r.domain, r.sequence,
        r.verdict_sequence, reason(&r.reason))
}
