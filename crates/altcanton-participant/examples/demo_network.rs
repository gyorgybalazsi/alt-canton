//! Layer 3 (3b) demo: two participants build different views of one ordered
//! stream, each in its own SurrealDB database.
//!
//! 1. Start the server and its databases: `just surreal`
//! 2. Pack the guest's source bundle, which the demo uploads (issue #444): `just demo-bundles demo_network`
//!    (`DEMO_BUNDLES` names another folder)
//! 3. Run this demo: `cargo run -p altcanton-participant --example demo_network`
//!    (or `just demo-network-up` for both steps at once)
//! 3. Watch the two stores in SurrealDB Explorer: `just explorer alice` and
//!    `just explorer bob` open its Canton view on each (`just demo-network-up` opens
//!    both itself). It connects to `ws://localhost:8000`, namespace `altcanton`,
//!    database `alice` or `bob`, signing in as the database user of the same name
//!    with password `password`. The demo prints its guide's queries when it finishes,
//!    to paste into the explorer's query panel, and `docs/demo-surrealql.md` holds them too.
//!
//! Override the connection with env vars: SURREAL_URL, SURREAL_NAMESPACE,
//! STORE_PASSWORD. Each participant signs in as its own database's user.
//!
//! `--ordering solana` runs the same scenario on a local Solana validator instead
//! of the in-process sequencer: `just solana-validator` starts the chain and
//! `just demo-network-up solana` does both steps at once. The demo then
//! generates every key it needs, funds each from the validator's faucet, creates
//! the ordering counter, and runs the relay in this process. `--rpc-url` points it
//! at another endpoint than http://127.0.0.1:8899. No key is committed.
//!
//! The sequencer, both participants' submission services and both apply loops
//! run as tasks in this one process, but they talk over real gRPC on
//! localhost and run the real interpreter and the real apply loop, so only
//! the process boundary is simulated.
//!
//! The five transactions below make the whole of 3b visible in the browser:
//! the two stores hold different graphs, bob ends up holding an event node that
//! points at no contract, and both participants reject a double spend with no
//! coordinator between them. A sixth, after them, leaves one contract both
//! participants hold as stakeholders, so the ACS commitment check has something
//! to compare.
//! Each participant groups its own slice under a Transaction node of its own,
//! so bob witnesses fewer transactions than alice and the graph says so.
//!
//! The demo submits every command to alice's own 3c submission service, which runs the
//! `disclosure` example contracts in WASM through the Layer 2 interpreter, so the party
//! sets, the consuming flags and the content-addressed ids are all the contracts' own
//! work rather than this file's. Run `just demo-bundles demo_network` first, or use
//! `just demo-network-up`, which does it for you: the guest arrives by upload, not from a file.
//!
//! It builds its commands with `altcanton_contract::create_args` and `exercise_args`, from the very
//! types `disclosure-lib` defines and the `disclosure` component compiles. Nothing below writes the
//! package name or a choice name as a string — including the interpreter registration, which reads
//! `Shared::MODULE`. That is what those helpers are for.

use altcanton_chain::config::{ChainConfig, Ordering};
use altcanton_chain::reader::{self, Start};
use altcanton_chain::{solana, Delivery, Orderer};
use altcanton_contract::{create_args, exercise_args};
use altcanton_model::topology::{Mapping, Op};
use altcanton_model::{ContractId, DomainId, PartyId, Topology};
use altcanton_participant::client;
use altcanton_participant::run;
use altcanton_participant::submission::SubmissionService;
use altcanton_participant::topology::{Topologies, LATEST};
use altcanton_proto::participant::submission_client::SubmissionClient;
use altcanton_proto::participant::submission_server::SubmissionServer;
use altcanton_proto::participant::{
    command::Kind, Arguments, Command, CreateCommand, ExerciseCommand, Outcome,
    SubmitCommandsRequest, SubmitCommandsResponse,
};
use altcanton_proto::topology_proto::topology_admin_server::TopologyAdminServer;
use altcanton_proto::transaction as tx;
use altcanton_proto::{codec, SequencerServer};
use altcanton_store::{StoreConfig, SurrealStore};
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::on_chain::{self, ChainDomainConfig, Running};
use altcanton_participant::admin::PartyAdmin;
use altcanton_sync::topology::{describe as topology_line, order_remote};
use altcanton_sync::{SequencerHandle, SequencerService, SharedTopology, TopologyAdminService,
    TopologyKey};
use altcanton_validation::topology::SigningKey;
use altcanton_view::ParticipantStore;
use altcanton_contract::Template as _;
use disclosure_lib::{Private, Reveal, Revealed, Shared};
use solana_keypair::Keypair;
use solana_signer::Signer as _;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tokio_stream::Stream;
use tonic::transport::{Channel, Server};

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// §13's party map, and the name the informee tree is addressed to. The
/// synchronizer and both participants read these same two constants. A
/// submitter that spells the mediator differently from the synchronizer
/// addresses every tree to nobody, and every transaction then times out.
const PARTY_MAP: &str = "alice=alice-node,bob=bob-node";
const MEDIATOR: &str = "mediator";

/// Where `--ordering solana` looks for the chain when `--rpc-url` is absent. It is the port
/// `just solana-validator` binds.
const DEFAULT_RPC_URL: &str = "http://127.0.0.1:8899";

/// The demo's two flags. **It takes neither `--keypair` nor `--member-keys`**, the seven other
/// flags `altcanton_chain::config::ChainOptions` parses for the two binaries: this demo generates
/// every key and every address itself, so there is nothing for an operator to name. `Ordering` is
/// that parser's own type, so `grpc` and `solana` are spelled in one place.
fn args() -> Result<(Ordering, String), BoxError> {
    let mut ordering = Ordering::Grpc;
    let mut rpc_url = DEFAULT_RPC_URL.to_string();
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        match flag.as_str() {
            "--ordering" => {
                ordering = match it.next().as_deref() {
                    Some("grpc") => Ordering::Grpc,
                    Some("solana") => Ordering::Solana,
                    Some(other) => return Err(format!("--ordering: not grpc or solana: {other}").into()),
                    None => return Err("--ordering needs a value".into()),
                }
            }
            "--rpc-url" => rpc_url = it.next().ok_or("--rpc-url needs a value")?,
            other => return Err(format!("this demo takes --ordering and --rpc-url, not {other}").into()),
        }
    }
    Ok((ordering, rpc_url))
}


/// The contract ids the scenario produced, for `describe` to look up in each
/// participant's store afterward.
struct Scenario {
    contracts: Vec<(&'static str, String)>,
    /// The sequence of the last verdict this scenario drew. **Read from the
    /// last response rather than written as a constant**: under the
    /// confirmation path a request costs three sequences, not one, so the last
    /// sequence moves with the scenario. A constant went stale at the flip —
    /// it still said 4 while the last verdict landed at 14 — and `wait_for`
    /// then returned during the second transaction, letting `describe` print
    /// bob's store before bob had applied the rest.
    last_seq: i64,
}

/// The demo drives the same commands the interpreter used to run in-process. It
/// keeps building them from the contract types, so no package, template or choice
/// appears as a string; `docs/contract-language.md` asserts that.
async fn submit(
    client: &mut SubmissionClient<Channel>,
    act_as: &str,
    seed: u8,
    commands: Vec<Command>,
) -> Result<SubmitCommandsResponse, BoxError> {
    let resp = client
        .submit_commands(SubmitCommandsRequest { disclosed_contracts: vec![],
            command_id: altcanton_participant::dedup::fresh_command_id(),
            domain: None,
            act_as: vec![act_as.to_string()],
            seed: vec![seed; 32],
            commands,
            user_id: String::new(),
        })
        .await?
        .into_inner();
    Ok(resp)
}

/// The one active contract of a template, read from the submitter's own graph.
/// `SubmitCommandsResponse` carries only the outcome, not what was created, so
/// each create step looks its contract up here right after — in the same store
/// the submission service just wrote to, since `wait_for_outcome` inside it
/// only returns once the apply loop has committed.
async fn active_contract_id(
    store: &ParticipantStore,
    module: &str,
    name: &str,
) -> Result<String, BoxError> {
    let mut r = store
        .inner
        .db
        .query(
            "SELECT VALUE contract_id FROM created \
             WHERE template_module = $m AND template_name = $n AND array::len(<-consumes) = 0",
        )
        .bind(("m", module.to_string()))
        .bind(("n", name.to_string()))
        .await?;
    let ids: Vec<String> = r.take(0)?;
    Ok(ids.into_iter().next().ok_or("no active contract of that template")?)
}

/// The scenario, in submission order. Every command runs through alice's
/// submission service and the real Layer 2 interpreter, so the party sets, the
/// consuming flag and the content-addressed ids are all the contracts' own
/// work rather than this file's.
///
/// `alice` and `bob` are the full party ids, `name::fingerprint` (K12), which order_topology
/// derived from each host's member key.
///
/// `carol` is the external party and her wallet's key. Her one step goes through `Prepare` and
/// `Execute`, as `just party submit` does.
async fn scenario(client: &mut SubmissionClient<Channel>, store: &ParticipantStore, alice: &str, bob: &str,
    carol: (&PartyId, &SigningKey)) -> Result<Scenario, BoxError>
{
    // Every part of the command comes from one `Shared` value, in one call. A client
    // never holds a code ref and an argument set separately, so it cannot pair one
    // template's ref with another's values.
    let create_shared = create_args(
        &Shared { owner: alice.into(), watcher: bob.into(), amount: altcanton_contract::Int::new(100) },
        |module, name, fields| Command {
            kind: Some(Kind::Create(CreateCommand {
                code_ref: Some(tx::CodeRef { module: module.into(), name: name.into() }),
                arguments: Some(Arguments { fields: codec::args_to_proto(&altcanton_model::FieldMap::from_guest(fields).expect("a guest type writes valid values")) }),
            })),
        },
    );
    let resp = submit(client, alice, 0, vec![create_shared]).await?;
    assert_eq!(resp.outcome, Outcome::Applied as i32, "create Shared: {}", resp.reason);
    println!(
        "seq {}: create a Shared contract — alice signs it and bob watches, so both store it. \
         The mediator approved it at seq {}",
        resp.sequence, resp.verdict_sequence
    );
    let shared = active_contract_id(store, Shared::MODULE, Shared::NAME).await?;

    let create_private = create_args(
        &Private { owner: alice.into(), amount: altcanton_contract::Int::new(7) },
        |module, name, fields| Command {
            kind: Some(Kind::Create(CreateCommand {
                code_ref: Some(tx::CodeRef { module: module.into(), name: name.into() }),
                arguments: Some(Arguments { fields: codec::args_to_proto(&altcanton_model::FieldMap::from_guest(fields).expect("a guest type writes valid values")) }),
            })),
        },
    );
    let resp = submit(client, alice, 1, vec![create_private]).await?;
    assert_eq!(resp.outcome, Outcome::Applied as i32, "create Private: {}", resp.reason);
    println!(
        "seq {}: create a Private contract — alice alone, so bob never sees it. \
         The mediator approved it at seq {}",
        resp.sequence, resp.verdict_sequence
    );
    let private = active_contract_id(store, Private::MODULE, Private::NAME).await?;

    // `exercise_args` supplies the choice's **template** beside its name, so the host
    // can reject a command aimed at another package's contract. That is issue #40.
    let reveal = exercise_args(
        &Reveal { to: bob.into() },
        |module, name, choice, fields| Command {
            kind: Some(Kind::Exercise(ExerciseCommand {
                target: private.clone(),
                choice: choice.into(),
                argument: Some(Arguments { fields: codec::args_to_proto(&altcanton_model::FieldMap::from_guest(fields).expect("a guest type writes valid values")) }),
                code_ref: Some(tx::CodeRef { module: module.into(), name: name.into() }),
                interface: None,
            })),
        },
    );
    let resp = submit(client, alice, 2, vec![reveal]).await?;
    assert_eq!(resp.outcome, Outcome::Applied as i32, "Reveal: {}", resp.reason);
    println!(
        "seq {}: exercise Reveal on the Private contract — it consumes that contract and \
         creates a Revealed one. Bob is a choice observer, so he witnesses the \
         exercise and, by divulgence, the contract it creates — even though he \
         holds neither of them. The mediator approved it at seq {}",
        resp.sequence, resp.verdict_sequence
    );
    let revealed = active_contract_id(store, Revealed::MODULE, Revealed::NAME).await?;

    // One builder serves both archivals below. Both aim at the same `Shared` contract, so the
    // claim is the same too. `Archive` is the implicit choice `guest!` gives every template, so
    // the template names it rather than a choice type.
    let archive = |target: String| {
        altcanton_contract::archive_args::<Shared, _>(|module, name, choice, fields| Command {
            kind: Some(Kind::Exercise(ExerciseCommand {
                target,
                choice: choice.into(),
                argument: Some(Arguments { fields: codec::args_to_proto(&altcanton_model::FieldMap::from_guest(fields).expect("a guest type writes valid values")) }),
                code_ref: Some(tx::CodeRef { module: module.into(), name: name.into() }),
                interface: None,
            })),
        })
    };
    // Piece 4: the same archival, sent twice at once. The first to be ordered takes the
    // contract's lock, and the ordering authority refuses the other while that request is in
    // flight, so the other is never ordered at all.
    let mut beside = client.clone();
    let (one, other) = tokio::join!(
        submit(client, alice, 3, vec![archive(shared.clone())]),
        submit(&mut beside, alice, 5, vec![archive(shared.clone())]));
    let (resp, refused) = match (one, other) {
        (Ok(resp), Err(refused)) | (Err(refused), Ok(resp)) => (resp, refused),
        (one, other) => return Err(format!(
            "expected one archival ordered and one refused, got {one:?} and {other:?}").into()),
    };
    let refused = refused.downcast::<tonic::Status>().map_err(|e| format!("not a status: {e}"))?;
    assert_eq!(refused.code(), tonic::Code::Aborted, "{refused}");
    assert_eq!(resp.outcome, Outcome::Applied as i32, "archive Shared: {}", resp.reason);
    println!(
        "seq {}: archive the Shared contract — a consuming exercise informs the target's \
         stakeholders, signatories and observers alike, so bob sees the archival \
         of a contract he watches and the two copies agree. The mediator approved it \
         at seq {}",
        resp.sequence, resp.verdict_sequence
    );
    println!(
        "        the same archival, sent at the same moment, was refused before it was \
         ordered, because this one held the contract's lock: {}",
        refused.message()
    );

    // The interpreter reads only a contract's code ref and arguments, not whether
    // it is still active, so an exercise on an archived contract interprets
    // cleanly here too. **Under B2 the rejection moves earlier**: alice's own
    // check 4 refuses the view at confirmation time, and the mediator addresses
    // a reject verdict to the participants that received the view rather than
    // every holder rejecting it at apply time.
    let resp = submit(client, alice, 4, vec![archive(shared.clone())]).await?;
    assert_eq!(resp.outcome, Outcome::Rejected as i32, "expected the replay to be rejected");
    println!(
        "seq {}: archive it again — the interpreter does not check activeness, so this \
         reaches the sequencer. Alice's own check 4 rejects it at confirmation time now, \
         and the mediator addresses a reject verdict to the participants that received \
         the view at seq {}: {}",
        resp.sequence, resp.verdict_sequence, resp.reason
    );

    // Piece 5-3: carol is external, so her participant cannot submit for her on its own.
    let (carol, carol_key) = carol;
    let create_carols = || create_args(
        &Private { owner: carol.0.as_str().into(), amount: altcanton_contract::Int::new(3) },
        |module, name, fields| Command {
            kind: Some(Kind::Create(CreateCommand {
                code_ref: Some(tx::CodeRef { module: module.into(), name: name.into() }),
                arguments: Some(Arguments { fields: codec::args_to_proto(&altcanton_model::FieldMap::from_guest(fields).expect("a guest type writes valid values")) }),
            })),
        },
    );
    let refused = submit(client, &carol.0, 6, vec![create_carols()]).await
        .expect_err("a participant cannot submit for an external party");
    println!("carol is external: alice's participant refuses to submit for her alone: {}",
        refused.downcast::<tonic::Status>().map_err(|e| format!("not a status: {e}"))?.message());
    let request = SubmitCommandsRequest { disclosed_contracts: vec![], command_id: altcanton_participant::dedup::fresh_command_id(), domain: None, act_as: vec![carol.0.clone()], seed: vec![6; 32],
        commands: vec![create_carols()], user_id: String::new() };
    let (reviewed, resp) = altcanton_participant::wallet::submit(client, request, carol, &[carol_key]).await?;
    assert_eq!(resp.outcome, Outcome::Applied as i32, "carol's Private: {}", resp.reason);
    println!("        so her wallet calls Prepare, which answers with {} view and root hash {}.",
        reviewed.views.len(), reviewed.root_hash);
    for line in altcanton_participant::wallet::summary(&reviewed) {
        println!("          {line}");
    }
    println!("        The wallet recomputes that root hash from the views, signs it with carol's \
         own key, and calls Execute.");
    println!(
        "seq {}: carol's Private contract, signed by carol and by alice's participant, \
         which hosts her. The mediator approved it at seq {}",
        resp.sequence, resp.verdict_sequence
    );

    Ok(Scenario {
        // The labels come from the types too, so a rename cannot leave the printout lying.
        contracts: vec![
            (Shared::NAME, shared),
            (Private::NAME, private),
            (Revealed::NAME, revealed),
        ],
        // The last response's verdict is the last sequence either participant
        // has to apply, so it is what `wait_for` waits for.
        last_seq: resp.verdict_sequence as i64,
    })
}

/// The guide's six queries live beside this file as `.surql`, and `docs/demo-surrealql.md` shows
/// the same text. The files are the source, and the doc quotes them. `tests/guide_queries.rs` fails
/// when the two drift, which is what issue #23 item 3 asked for. Each file ends with a newline, so
/// every use trims it.
const Q_LEDGER: &str = include_str!("guide/ledger.surql");
const Q_CONTRACTS_HELD: &str = include_str!("guide/contracts_held.surql");
const Q_DIVULGED_EVENTS: &str = include_str!("guide/divulged_events.surql");
const Q_TRANSACTION_STRUCTURE: &str = include_str!("guide/transaction_structure.surql");
const Q_WHO_SEES_WHAT: &str = include_str!("guide/who_sees_what.surql");
const Q_PROGRESS: &str = include_str!("guide/progress.surql");

/// The guide, printed when the demo finishes: what to run against each participant's
/// database, and what the answers show. The explorer has no guide a server can push, so the
/// queries arrive as text to paste.
fn guide() -> String {
    let slides = [
        (
            "Each participant's ledger",
            "Each database holds only what its participant's parties witness. alice and bob \
             have different databases with different graphs. Neither holds the whole ledger — \
             the ledger is the two of them added together. Run every query below against both.",
            Q_LEDGER,
        ),
        (
            "Contracts held",
            "Every contract this participant stores, and whether it is still active. Compare the \
             answer with the other participant's. Both agree the first Shared contract is archived: \
             bob watches it, and a consuming exercise informs the target's stakeholders. Both \
             hold the second one, still active, which the ACS commitments compare. They \
             differ on the Private contract, which bob never saw at all. Both hold the Revealed \
             one, which the Reveal exercise created — bob only through divulgence. The ids are \
             content-addressed, so they are SHA-256 of what the contract holds.",
            Q_CONTRACTS_HELD,
        ),
        (
            "Divulged events",
            "An event that points at no contract is correct, not corruption. The participant \
             witnessed an action on a contract it is not a stakeholder of, so it keeps the event \
             and stores no contract it was never told about. Empty for alice, one row for bob: \
             the Reveal exercise, whose target — the Private contract — bob never saw.",
            Q_DIVULGED_EVENTS,
        ),
        (
            "Transaction structure",
            "Each transaction record groups one participant's slice of one transaction, and holds \
             nothing else. An action edge points at a root of that slice, and its index says where \
             the action sat in the original transaction, so pruning never renumbers it. A \
             consequence edge joins two events the participant witnessed. Here it joins the Reveal \
             exercise to the contract it created. Bob has that edge too: he witnessed the \
             exercise, so divulgence gave him its consequence, a contract he is not a stakeholder \
             of.",
            Q_TRANSACTION_STRUCTURE,
        ),
        (
            "Who sees what",
            "The party roles this participant recorded. A participant only ever stores roles on \
             events it witnessed.",
            Q_WHO_SEES_WHAT,
        ),
        (
            "Progress through the stream",
            "The watermark holds the next expected sequence, so subtract one. Both participants \
             reach the same sequence. Bob applied every message but witnessed nothing in several.",
            Q_PROGRESS,
        ),
    ];
    slides
        .iter()
        .map(|(title, text, query)| format!("\n== {title}\n{text}\n\n{}\n", query.trim_end()))
        .collect()
}

/// The sequencer, with §10's mediator running beside it.
///
/// **Without the mediator the demo commits nothing.** Under B2 a submitter
/// addresses an informee tree to `MEDIATOR` and then waits for the verdict that
/// tree draws. Nothing else produces one, so every transaction
/// below would wait for ever.
///
/// **It starts with an empty topology** (piece 3). It serves the admin call beside the
/// sequencer, and returns the topology key's public half with the address, so the participants
/// can check what the admin call orders.
async fn start_sequencer() -> Result<(String, altcanton_model::PublicKey), BoxError> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let handle = SequencerHandle::spawn(1024);
    let signer = Arc::new(Keypair::new());
    let key = altcanton_model::PublicKey::ed25519(signer.pubkey().to_bytes());
    let state = SharedTopology::new(Topology::genesis());
    // Subscribe, then spawn. Delivery is live-only, so a mediator that
    // subscribed inside its own spawned future could miss a tree submitted
    // meanwhile. `altcanton-sync/src/main.rs` states the rule and this follows
    // it.
    let cfg = MediatorConfig {
        mediator: MEDIATOR.to_string(),
        parties: state.clone(),
        confirmation_timeout_ms: 30_000,
        deadline_backstop_ms: 30_000,
        topology_key: Some(TopologyKey { domain: DomainId::default_domain(), key: key.clone() }),
        domain: DomainId::default_domain(),
        // K11: the topology key signs the mediator's verdicts.
        signers: SigningKey::from_bytes(signer.secret_bytes()).into(),
        limits: altcanton_sync::MediatorLimits::default(),
    };
    let inbox = handle.subscribe(MEDIATOR.to_string()).await;
    tokio::spawn(altcanton_sync::mediator::run(handle.clone(), cfg, inbox));
    let svc = SequencerService::new(handle.clone());
    let admin = TopologyAdminService { orderer: handle, sender: "synchronizer".to_string(),
        signers: signer.into(), domain: DomainId::default_domain(), state };
    tokio::spawn(async move {
        Server::builder()
            .add_service(SequencerServer::new(svc))
            .add_service(TopologyAdminServer::new(admin))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    Ok((format!("http://{addr}"), key))
}

/// The two participants' chain configurations. The mediator's stays inside `start_chain`, which
/// is the only thing that uses it.
struct Chain {
    alice: ChainConfig,
    bob: ChainConfig,
    /// The admin call on the relay's port, the topology key, and each participant's Solana key,
    /// which its member transaction carries (a chain domain needs one on every member).
    admin: Admin,
}

/// What the demo orders its topology through: the admin call's address, the topology key's
/// public half, and the Solana key each member transaction names, which only a chain needs.
struct Admin {
    url: String,
    key: altcanton_model::PublicKey,
    member_keys: std::collections::BTreeMap<String, Arc<Keypair>>,
}

/// The chain path's start-up: `start_sequencer`'s counterpart under `--ordering solana`.
///
/// **It generates the four keys it needs and funds each from the faucet**, so the demo commits
/// none and a run leaves nothing behind but its ledger. The relay's key is the one the counter's
/// address derives from, so a fresh key starts a fresh sequence at 0 even on a ledger that holds
/// an older run's.
///
/// The relay and the mediator run in this process, as the sequencer and the mediator do on the
/// gRPC path. Only the process boundary is simulated; the chain is real.
async fn start_chain(rpc_url: &str) -> Result<Chain, BoxError> {
    let relay_keypair = Arc::new(Keypair::new());
    let relay_key = relay_keypair.pubkey();
    let alice_key = Keypair::new();
    let bob_key = Keypair::new();
    let mediator_key = Keypair::new();
    // Piece 3: the domain starts with the mediator alone, and the participants join as
    // topology transactions the demo orders through the admin call. The mediator's key is the
    // topology key, as `altcanton-sync`'s own `--keypair` is on the chain.
    let topology_key = altcanton_model::PublicKey::ed25519(mediator_key.pubkey().to_bytes());
    let member_keys = [("alice-node".to_string(), Arc::new(alice_key.insecure_clone())),
        ("bob-node".to_string(), Arc::new(bob_key.insecure_clone()))].into();
    let funded = [relay_key, alice_key.pubkey(), bob_key.pubkey(), mediator_key.pubkey()];

    // The relay's port, bound first so the participants' configurations can name it.
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let relay_uri = format!("http://{}", listener.local_addr()?);
    // One directory per run, so two demos never read each other's batches. The relay writes one
    // file per root into it and needs it to exist.
    let batch_dir =
        std::env::temp_dir().join(format!("altcanton-demo-batches-{}", std::process::id()));
    std::fs::create_dir_all(&batch_dir)?;

    // One configuration per node, differing only in the keypair. `ChainConfig` builds both the
    // submitter and the reader, so neither this demo nor either binary names `solana-client` or
    // decides a commitment level for itself.
    let config = |keypair: Keypair| ChainConfig {
        rpc_url: rpc_url.to_string(),
        relay: relay_uri.clone(),
        relay_tls: None,
        relay_key,
        keypair,
        fetch_timeout: reader::DEFAULT_FETCH_TIMEOUT,
        finality_timeout: altcanton_chain::config::DEFAULT_FINALITY_TIMEOUT,
        poll_interval: reader::DEFAULT_POLL_INTERVAL,
    };
    let alice = config(alice_key);
    let bob = config(bob_key);
    let mediator = config(mediator_key);

    println!("chain:         {rpc_url}");
    // **Before anything else touches the RPC endpoint.** `just solana-validator` returns as soon
    // as it has spawned the validator, and neither the airdrop below nor `initialize_if_absent`
    // retries a chain that is not there yet.
    wait_for_chain(&alice).await?;
    let rpc = alice.rpc();
    // `altcanton_chain::testing` sits behind the `testing` feature, which this crate's
    // dev-dependency on `altcanton-chain` turns on. Cargo links dev-dependencies into an example
    // whatever the command, so this is the one place outside a test that reaches the harness.
    for key in &funded {
        altcanton_chain::testing::fund_at(&rpc, key).await;
    }

    // Issue #199: the counter, the mediator reading the chain, and the relay with the admin call,
    // started by the same function the synchronizer binary's `--ordering solana` calls, at its
    // defaults.
    let domain = ChainDomainConfig {
        mediator: MEDIATOR.to_string(),
        domain: DomainId::default_domain(),
        relay_keypair,
        batch_dir: batch_dir.clone(),
        lock_ttl_ms: altcanton_sync::order_locks::DEFAULT_LOCK_TTL_MS,
        confirmation_timeout_ms: altcanton_sync::config::DEFAULT_CONFIRMATION_TIMEOUT_MS,
        deadline_backstop_ms: altcanton_sync::config::DEFAULT_DEADLINE_BACKSTOP_MS,
        limits: altcanton_sync::MediatorLimits::default(),
        receipt_ttl: altcanton_sync::relay::DEFAULT_RECEIPT_TTL,
        pruning_interval: altcanton_sync::relay::DEFAULT_PRUNING_INTERVAL,
        retention: altcanton_sync::relay::Retention::default(),
        tls: None,
        admin_auth: altcanton_auth::admin::AdminAuth::open(),
    };
    let Running { serving, reading, mediator: mediating } = on_chain::start(&mediator, domain, listener).await?;
    // Any of the three ending stops the domain, so each says how it ended, an `Ok` included.
    for (task, what) in [(serving, "the relay server"), (reading, "the chain reader"),
        (mediating, "the mediator")]
    {
        tokio::spawn(async move {
            match task.await {
                Ok(Ok(())) => tracing::error!(node = MEDIATOR, "{what} ended"),
                Ok(Err(e)) => tracing::error!(node = MEDIATOR, error = %e, "{what} failed"),
                Err(e) => tracing::error!(node = MEDIATOR, error = %e, "{what} panicked"),
            }
        });
    }
    println!("relay:         {relay_uri}");
    println!("batches:       {}", batch_dir.display());
    println!("counter:       {}", solana::counter_address(&relay_key));
    Ok(Chain { alice, bob, admin: Admin { url: relay_uri, key: topology_key, member_keys } })
}

/// Wait until the chain has finalized a slot. A preflight at finalized needs a finalized bank
/// that holds the ordering program, so "healthy" is not enough. The loop is
/// `altcanton_chain::testing::start`'s, bounded at 60 s.
///
/// **It takes the `ChainConfig` rather than an `RpcClient`.** Naming that type here would make
/// `solana-client` a dependency of this crate, and `ChainConfig::rpc` already builds the client
/// at the one commitment this design uses; `get_slot` reads at the client's own commitment,
/// which is that one.
async fn wait_for_chain(chain: &ChainConfig) -> Result<(), BoxError> {
    let rpc = chain.rpc();
    let started = std::time::Instant::now();
    loop {
        if let Ok(slot) = rpc.get_slot().await
            && slot > 0
        {
            return Ok(());
        }
        if started.elapsed() > Duration::from_secs(60) {
            return Err("the validator did not finalize a slot within 60 s; is `just solana-validator` running?".into());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// Bind and serve one participant's 3c submission service on an ephemeral port,
/// following `start_sequencer`'s bind-then-serve pattern above: binding before
/// serving means the port is already listening when this returns.
// Args are `SubmissionService::new`'s own, plus the address to bind.
//
// **Generic over the orderer**, because the two orderings hand it different ones: the gRPC path a
// `SequencerClient`, and the chain path a `SolanaOrderer`. The argument goes straight into
// `SubmissionService::new`, which is generic already, so the signature is the whole change.
#[allow(clippy::too_many_arguments)]
async fn start_submission<O: Orderer + Clone + Send + Sync + 'static>(
    id: String,
    topologies: Topologies,
    mediator: String,
    store: SurrealStore,
    components: altcanton_execution::host::Packages,
    orderer: O,
    signer: Arc<SigningKey>,
    outcomes: tokio::sync::broadcast::Receiver<run::ReportedOutcome>,
) -> Result<String, BoxError> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let domain = altcanton_model::DomainId::default_domain();
    let svc = SubmissionService::new(
        id, altcanton_participant::submission::one_route(domain, mediator, orderer, signer),
        store, components, outcomes, topologies);
    tokio::spawn(async move {
        Server::builder()
            .add_service(SubmissionServer::new(svc))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    Ok(format!("http://{addr}"))
}

/// Order every member `map` holds through the admin call at `url`, then have each participant
/// allocate its own parties through its party management (issue #315), and wait until every node
/// in `nodes` has folded the last of them. The admin call returns once the mediator has folded a
/// transaction; each participant folds on its own stream, in its own time.
///
/// **The map names each party plainly, and the participant derives its id** (K12):
/// `name::fingerprint`, under its own member key. The ids come back, keyed by name.
///
/// Piece 5-3: `carol` is external. Her own key, which only her wallet holds, names her and
/// consents to her key and to her hosting on alice's participant.
async fn order_topology(admin: &Admin, map: &Topology, nodes: &[&Topologies], carol: &Keypair,
    admin_urls: &std::collections::BTreeMap<String, String>, party_admins: &std::collections::BTreeMap<String, PartyAdmin>)
    -> Result<std::collections::BTreeMap<String, PartyId>, BoxError>
{
    let url = &admin.url;
    let domain = DomainId::default_domain();
    let members: Vec<String> = map.members(0).into_keys().collect();
    println!("topology: the domain starts empty, so order its members and its parties. A member is signed");
    println!("by the topology key and co-signed by its own key. Each participant then uploads the code it");
    println!("runs, which vets it, and allocates its own parties.");
    // Piece 5: every member has a key (K2), and it signs that member's requests and responses.
    // On the chain it is the participant's Solana key.
    let keys: std::collections::BTreeMap<String, Arc<Keypair>> = members.iter()
        .map(|id| (id.clone(), admin.member_keys.get(id).cloned().unwrap_or_else(|| Arc::new(Keypair::new()))))
        .collect();
    let mappings: Vec<(Mapping, &Keypair)> = members.iter()
        .map(|id| (Mapping::Member { id: id.clone(), key: Some(altcanton_model::PublicKey::ed25519(keys[id].pubkey().to_bytes())) },
            keys[id].as_ref()))
        .collect();
    let mut parties = std::collections::BTreeMap::new();
    // The ACS commitments design, section 7: a short reconciliation interval, so the demo sees
    // the participants compare their shared contracts within seconds rather than a minute.
    // The topology key alone sets a domain's parameters.
    let parameters = Mapping::DomainParameters {
        ledger_time_tolerance_micros: altcanton_model::topology::DEFAULT_LEDGER_TIME_TOLERANCE_MICROS,
        reconciliation_interval_secs: RECONCILIATION_INTERVAL_SECS,
        signing_schemes: altcanton_model::topology::default_signing_schemes() };
    let (seq, serial) = order_remote(url, None, None, Op::Replace, &parameters, &[]).await?;
    println!("  {} at sequence {seq}, serial {serial}", topology_line(&parameters));
    for (mapping, consent) in &mappings {
        let (seq, serial) = order_remote(url, None, None, Op::Replace, mapping, &[*consent]).await?;
        println!("  {} at sequence {seq}, serial {serial}", topology_line(mapping));
    }
    // A participant orders its parties under its own admission, so it waits until it has folded
    // every member: on the chain its reader attributes an order by the members as of its sequence.
    for node in nodes {
        while members.iter().any(|m| !node.read()[&domain].members(LATEST).contains_key(m)) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
    // Issue #444: no `--component`. Each participant takes the guest by upload, as `just packages
    // upload <admin-url> <bundle-dir>` does: the client rebuilds the source bundle, the participant
    // checks, stores and loads the bytes, and only then orders its vetting, signed by its own key.
    // A participant creates only under a build it vetted, and every recipient checks that each
    // informee's host vetted every package a view runs (code identity C5).
    let (bundle_dir, bundle) = altcanton_participant::packages::client::rebuild_for_demo("disclosure-guest")?;
    println!("each participant uploads it:");
    for (id, url) in admin_urls {
        altcanton_participant::packages::client::upload_for_demo(id, url, &bundle_dir, &bundle, "", None).await?;
    }
    for node in nodes {
        for id in &members {
            while !node.read()[&domain].vets(id, Shared::MODULE, &bundle.package, LATEST) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
    }
    // Issue #315: no synchronizer call. Each participant signs its party's hosting with its own
    // member key, orders it, and answers once it has folded it.
    println!("each participant allocates its own parties, through its party management:");
    for id in &members {
        for named in map.parties_of(id, 0) {
            let allocated = party_admins[id].allocate_party(&named.0, "").await
                .map_err(|e| format!("{id} allocating {}: {e:?}", named.0))?;
            println!("  {id} allocated {} at sequence {}", allocated.party.0, allocated.sequence);
            parties.insert(named.0, allocated.party);
        }
    }
    println!("and carol, an external party: her own key names her, and co-signs her key and her hosting.");
    let carol_id = PartyId::with_fingerprint("carol", &altcanton_model::PublicKey::ed25519(carol.pubkey().to_bytes()));
    parties.insert("carol".to_string(), carol_id.clone());
    for (mapping, consent) in [
        (Mapping::PartyKey { party: carol_id.clone(), keys: altcanton_model::topology::PartyKeys::single(altcanton_model::PublicKey::ed25519(carol.pubkey().to_bytes())) }, vec![carol]),
        (Mapping::single_host(carol_id, "alice-node"),
            vec![keys["alice-node"].as_ref(), carol]),
    ] {
        let consent: Vec<&dyn altcanton_sync::topology::CoSigner> = consent.into_iter().map(|k| k as _).collect();
        let (seq, serial) = order_remote(url, None, None, Op::Replace, &mapping, &consent).await?;
        println!("  {} at sequence {seq}, serial {serial}", topology_line(&mapping));
    }
    for node in nodes {
        for party in parties.values() {
            while node.hosts_of(&domain, party, LATEST).is_none() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
    }
    println!();
    Ok(parties)
}

/// The reconciliation interval the demo orders: 5 s, the ACS commitments design's section 7.
const RECONCILIATION_INTERVAL_SECS: u64 = 5;

/// The ACS commitments design's narration: alice's and bob's participants compare digests of
/// the contracts they share, each at every tick of the domain's 5 s grid, and each reports the
/// other's commitment matched. **A tick is any sequenced message**, and once the scenario stops
/// the domain is quiet, so alice's participant orders an empty batch each second until both
/// have matched, as a Canton participant requests a time proof to see time move. Each empty
/// batch reaches every member, which moves its watermark and nothing else.
///
/// The scenario archived the one contract both hold as stakeholders, so this first creates one
/// more `Shared` contract and leaves it active: two participants that share nothing have nothing
/// to compare, and send nothing.
async fn agree<O: Orderer + Clone + Send + Sync + 'static>(client: &mut SubmissionClient<Channel>,
    alice: &ParticipantStore, bob: &ParticipantStore, alice_party: &str, bob_party: &str, orderer: O)
    -> Result<(), BoxError>
{
    use altcanton_validation::commitment::PeriodState;
    println!("\nACS commitments: every {RECONCILIATION_INTERVAL_SECS} s of record time, each participant sends \
        the other a signed digest");
    println!("of the contracts they share, and checks the one it receives against its own.");
    let create_kept = create_args(
        &Shared { owner: alice_party.into(), watcher: bob_party.into(), amount: altcanton_contract::Int::new(25) },
        |module, name, fields| Command {
            kind: Some(Kind::Create(CreateCommand {
                code_ref: Some(tx::CodeRef { module: module.into(), name: name.into() }),
                arguments: Some(Arguments { fields: codec::args_to_proto(&altcanton_model::FieldMap::from_guest(fields).expect("a guest type writes valid values")) }),
            })),
        },
    );
    let resp = submit(client, alice_party, 9, vec![create_kept]).await?;
    assert_eq!(resp.outcome, Outcome::Applied as i32, "create the kept Shared: {}", resp.reason);
    println!("seq {}: create a second Shared contract, which stays active, so the two share a contract \
        again. The mediator approved it at seq {}", resp.sequence, resp.verdict_sequence);
    // **Only a period ending after the create counts.** The scenario ran on the same 5 s grid,
    // and under the Solana ordering it spans several ticks while the first `Shared` is active,
    // so an earlier period may already be matched. The create has been applied by now, so its
    // stamp is behind the domain's time.
    let kept_at = orderer.domain_time().await?;
    let ticker = tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if let Err(e) = orderer.submit("alice-node".to_string(), Vec::new()).await {
                tracing::warn!(node = "alice-node", error = %e, "the demo's tick was not ordered");
            }
        }
    });
    let domain = DomainId::default_domain();
    let periods = |store: &ParticipantStore, peer: &'static str| {
        let (store, domain) = (store.inner.clone(), domain.clone());
        async move {
            altcanton_view::commitment::load_commitments(&store, &domain).await
                .map(|c| c.periods.get(peer).cloned().unwrap_or_default())
        }
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(6 * RECONCILIATION_INTERVAL_SECS);
    let outcome = loop {
        let (a, b) = (periods(alice, "bob-node").await?, periods(bob, "alice-node").await?);
        let state = |ps: &[altcanton_validation::commitment::Period], s| ps.iter().any(|p| p.state == s);
        if state(&a, PeriodState::Mismatched) || state(&b, PeriodState::Mismatched) {
            break Err("the participants disagree: an ACS commitment mismatch, which their logs name".to_string());
        }
        let fresh = |ps: &[altcanton_validation::commitment::Period]| ps.iter()
            .find(|p| p.state == PeriodState::Matched && p.to_inclusive >= kept_at).cloned();
        if let (Some(pa), Some(pb)) = (fresh(&a), fresh(&b))
        {
            break Ok((pa, pb));
        }
        if std::time::Instant::now() > deadline {
            break Err(format!("no commitment matched within {} s; the logs say why",
                6 * RECONCILIATION_INTERVAL_SECS));
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    };
    ticker.abort();
    // A record time as UTC wall-clock time, to the second.
    let secs = |micros: i64| {
        let t = micros.div_euclid(1_000_000).rem_euclid(86_400);
        format!("{:02}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60)
    };
    match outcome {
        Ok((a, b)) => {
            println!("  alice's participant: bob's commitment for record time ({}, {}] UTC matched, digest {}…",
                secs(a.from_exclusive), secs(a.to_inclusive), &a.digest.to_string()[..12]);
            println!("  bob's participant:   alice's commitment for record time ({}, {}] UTC matched, digest {}…",
                secs(b.from_exclusive), secs(b.to_inclusive), &b.digest.to_string()[..12]);
            println!("alice's and bob's participants agree on their shared contracts. Neither sent the other a");
            println!("contract: a digest names their whole shared set, and a contract one side lacks would differ.");
        }
        Err(why) => println!("  {why}"),
    }
    Ok(())
}

/// Wait until the participant has worked through the stream. A demo can poll;
/// a real node cannot, which is why the loop reports rather than waits.
async fn wait_for(store: &ParticipantStore, name: &str, target: i64) -> Result<(), BoxError> {
    for _ in 0..100 {
        if store.applied_seq(&altcanton_model::DomainId::default_domain()).await? >= target {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err(format!(
        "{name} stopped at seq {} instead of {target}; see the log above for why",
        store.applied_seq(&altcanton_model::DomainId::default_domain()).await?
    )
    .into())
}

/// The number of records `surql` selects.
async fn count(store: &ParticipantStore, surql: &str) -> Result<usize, BoxError> {
    let mut r = store.inner.db.query(surql).await?;
    let ids: Vec<surrealdb::types::Value> = r.take(0)?;
    Ok(ids.len())
}

async fn describe(
    store: &ParticipantStore,
    name: &str,
    contracts: &[(&str, String)],
) -> Result<(), BoxError> {
    println!("\n{name}'s store");
    for (label, cid) in contracts {
        // Ids are content-addressed, so show a readable prefix rather than 64 hex chars.
        let short = &cid[..12.min(cid.len())];
        match store.inner.resolve_contract(&ContractId(cid.clone())).await? {
            Some(row) => println!(
                "  {label:<9} {short}…  {}  {}  signatories={:?} observers={:?}  {:?}",
                row.code_ref,
                if row.active { "active  " } else { "archived" },
                row.signatories,
                row.observers,
                // `FieldMap` has no `Display`; `Debug` prints the fields readably.
                row.arguments.0,
            ),
            None => println!("  {label:<9} {short}…  not held — {name} never witnessed its creation"),
        }
    }
    let events = count(store, "SELECT VALUE id FROM exercised").await?;
    let dangling = count(store, "SELECT VALUE id FROM exercised WHERE array::len(->target) = 0").await?;
    let tree = count(store, "SELECT VALUE id FROM consequence").await?;
    println!("  exercise events: {events}, of which {dangling} point at no contract");
    println!("  consequence edges: {tree}");
    let txs = count(store, "SELECT VALUE id FROM transaction").await?;
    println!("  transactions witnessed: {txs} of 5");
    println!("  applied through seq {}", store.applied_seq(&altcanton_model::DomainId::default_domain()).await?);
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), BoxError> {
    // The demo's own narration stays on stdout as `println!`. The event stream is
    // the binaries' (issues #62 and #363): in full in `.demo/log/demo-network.log`,
    // at the repository root whatever the working folder, and on stderr from WARN
    // up, so the terminal reads as a story with only what went wrong beside it.
    let logging = altcanton_participant::logging::init(&altcanton_participant::logging::LogOptions::from_env()?,
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../.demo/log/demo-network.log"))?;
    logging.report_drops("demo-network");

    let url = std::env::var("SURREAL_URL").unwrap_or_else(|_| "ws://127.0.0.1:8000".into());
    let namespace = std::env::var("SURREAL_NAMESPACE").unwrap_or_else(|_| "altcanton".into());
    let pass = std::env::var("STORE_PASSWORD").unwrap_or_else(|_| "password".into());
    // One server, a database each, and each participant signs in as its own database's user.
    let store_cfg = |db: &str| StoreConfig {
        url: url.clone(),
        namespace: namespace.clone(),
        database: db.to_string(),
        username: db.to_string(),
        password: pass.clone(),
    };
    let (alice_cfg, bob_cfg) = (store_cfg("alice"), store_cfg("bob"));

    let (ordering, rpc_url) = args()?;

    println!("alice's store: {url}, database {namespace}/alice");
    println!("bob's store:   {url}, database {namespace}/bob");
    let alice_store = ParticipantStore::connect("alice-node", &alice_cfg).await?;
    let bob_store = ParticipantStore::connect("bob-node", &bob_cfg).await?;
    alice_store.bootstrap().await?;
    bob_store.bootstrap().await?;

    // §13: the map is one source of truth: on either path it is what the demo orders as
    // topology transactions.
    let map = Topology::parse(PARTY_MAP)?;
    let demo = Demo {
        alice_cfg,
        bob_cfg,
        map,
        alice_store,
        bob_store,
    };

    // **The two orderings differ in exactly two things**: where a participant's deliveries come
    // from, and what it orders through. `run_demo` below takes both as parameters, so the rest of
    // the demo is written once.
    match ordering {
        Ordering::Grpc => {
            let (addr, key) = start_sequencer().await?;
            println!("sequencer:     {addr}\n");
            // Piece 5: each gRPC participant's member key, which signs its requests and responses
            // as `--signing-keypair` does in the binary.
            let member_keys = [("alice-node".to_string(), Arc::new(Keypair::new())),
                ("bob-node".to_string(), Arc::new(Keypair::new()))].into();
            let admin = Admin { url: addr.clone(), key, member_keys };

            // Each participant runs the same loop the binary runs. Subscribe here rather
            // than inside the spawned task: the sequencer registers before it answers,
            // so once these return every submission below is delivered. Delivery is
            // live-only, so a message missed while a subscription was still registering
            // would be gone, and sleeping and hoping is a race.
            let mut alice_client = client::connect(addr.clone()).await?;
            let mut bob_client = client::connect(addr).await?;
            let alice_stream =
                run::subscribe(&mut alice_client, "alice-node").await?;
            let bob_stream = run::subscribe(&mut bob_client, "bob-node").await?;
            // The gRPC stream carries no cursor, so no delivery ever reads this bound; the
            // binary passes the same default for the same reason.
            let topology = Topology::genesis();
            run_demo(
                demo,
                alice_stream,
                bob_stream,
                alice_client,
                bob_client,
                reader::DEFAULT_FETCH_TIMEOUT,
                Topologies::from_genesis([(DomainId::default_domain(), topology.clone())]),
                Topologies::from_genesis([(DomainId::default_domain(), topology)]),
                admin,
            )
            .await
        }
        Ordering::Solana => {
            let chain = start_chain(&rpc_url).await?;
            let genesis = || Topologies::from_genesis([(DomainId::default_domain(),
                on_chain::genesis(MEDIATOR, chain.admin.key.clone()))]);
            let (alice_topologies, bob_topologies) = (genesis(), genesis());
            let alice_members = alice_topologies.members(&DomainId::default_domain());
            let bob_members = bob_topologies.members(&DomainId::default_domain());
            // The same order as the gRPC arm: fix each reader's start position before the
            // scenario submits anything. `reader::read` returns once it is fixed, so an order
            // placed afterwards is delivered.
            let alice_orderer = chain.alice.orderer("alice-node", &alice_members)?;
            let bob_orderer = chain.bob.orderer("bob-node", &bob_members)?;
            let fetch_timeout = chain.alice.fetch_timeout;
            // Both stores are fresh every run — `just surreal` recreates the server —
            // so both readers start from genesis, as a fresh store in the binary
            // does (T9). The binary is what resumes; `reader::start_from` holds that decision.
            let alice_stream = reader::read(chain.alice.reader("alice-node", altcanton_model::DomainId::DEFAULT,
                &alice_members), Start::Genesis).await?;
            let bob_stream = reader::read(chain.bob.reader("bob-node", altcanton_model::DomainId::DEFAULT,
                &bob_members), Start::Genesis).await?;
            println!();
            let admin = chain.admin;
            run_demo(demo, alice_stream, bob_stream, alice_orderer, bob_orderer, fetch_timeout,
                alice_topologies, bob_topologies, admin)
                .await
        }
    }
}

/// Everything the demo's tail needs that neither ordering changes.
struct Demo {
    alice_cfg: StoreConfig,
    bob_cfg: StoreConfig,
    map: Topology,
    alice_store: ParticipantStore,
    bob_store: ParticipantStore,
}

/// Both apply loops, both submission services, the scenario and the printout: everything that is
/// the same on either ordering.
///
/// **Written once, generic over the stream and the orderer**, the way the participant binary's
/// `serve` is. The alternative duplicates the whole two-participant block per ordering, and the
/// two copies then drift.
///
/// `admin` is the synchronizer's admin call, the topology key and each member's key. The demo
/// orders `map` through it as topology transactions before the scenario, and each node signs with
/// its member key and checks verdicts against the topology key.
#[allow(clippy::too_many_arguments)]
async fn run_demo<S, M, E, O>(
    demo: Demo,
    alice_stream: S,
    bob_stream: S,
    alice_orderer: O,
    bob_orderer: O,
    fetch_timeout: Duration,
    alice_topologies: Topologies,
    bob_topologies: Topologies,
    admin: Admin,
) -> Result<(), BoxError>
where
    // `Send + 'static` on `M` and `E` as well as on `S`: `apply_stream` needs neither, and
    // `tokio::spawn` needs all three, because the spawned future holds them.
    S: Stream<Item = Result<M, E>> + Unpin + Send + 'static,
    M: Into<Delivery> + Send + 'static,
    E: Into<BoxError> + Send + 'static,
    O: Orderer + Clone + Send + Sync + 'static,
{
    let Demo {
        alice_cfg,
        bob_cfg,
        map,
        alice_store,
        bob_store,
    } = demo;
    // Piece 5-2: each node signs with its member key, and checks verdicts against the topology key.
    let signer = |id: &str| Arc::new(SigningKey::from_bytes(admin.member_keys[id].secret_bytes()));
    let route = |orderer: O, id: &str| run::default_route(MEDIATOR.to_string(), orderer, admin.key.clone(), signer(id));
    let (alice_outcomes, _) = tokio::sync::broadcast::channel(run::QUEUE);
    let (bob_outcomes, _) = tokio::sync::broadcast::channel(run::QUEUE);

    // Each apply loop takes its sender itself, not a clone, so it holds the last
    // one. A broadcast channel closes only when every sender drops, and a sender
    // kept here would leave a request waiting on a loop that has stopped.
    let alice_submission_outcomes = alice_outcomes.subscribe();
    let bob_submission_outcomes = bob_outcomes.subscribe();

    // Taken before `store` moves into the apply loop below. `SurrealStore` clones
    // as a handle onto one client, so the submission services open no third
    // connection to either database.
    let alice_submission_store = alice_store.inner.clone();
    let bob_submission_store = bob_store.inner.clone();

    // The handles are dropped rather than kept: `tokio::spawn` runs a task to
    // completion regardless, and this demo advertises both submission addresses
    // below and leaves them live while it parks, so it never aborts these.
    // One list, read by both the apply loops and the submission services. §9's
    // check 3 re-interprets every view a recipient receives, so a recipient
    // holding no component would reject everything it is sent.
    // Issue #444: both start with no `--component`; each takes the guest by upload below.
    let alice_packages = altcanton_participant::packages::client::empty_registry();
    let bob_packages = altcanton_participant::packages::client::empty_registry();
    let _alice_loop = tokio::spawn(run::apply_stream(
        vec![(altcanton_model::DomainId::default_domain(), alice_stream)],
        ParticipantStore::connect("alice-node", &alice_cfg).await?,
        "alice-node".to_string(),
        route(alice_orderer.clone(), "alice-node"),
        alice_packages.clone(),
        alice_outcomes,
        fetch_timeout,
        alice_topologies.clone()));
    let _bob_loop = tokio::spawn(run::apply_stream(
        vec![(altcanton_model::DomainId::default_domain(), bob_stream)],
        ParticipantStore::connect("bob-node", &bob_cfg).await?,
        "bob-node".to_string(),
        route(bob_orderer.clone(), "bob-node"),
        bob_packages.clone(),
        bob_outcomes,
        fetch_timeout,
        bob_topologies.clone()));

    // Carol's wallet key. The demo plays her wallet too, and no participant is given it.
    let carol_key = Keypair::new();
    // Issue #315: each participant's party management, ordering through its own orderer.
    let party_admins = std::collections::BTreeMap::from([
        ("alice-node".to_string(), PartyAdmin::new("alice-node".into(), std::collections::BTreeMap::from([
            (DomainId::default_domain(), (alice_orderer.clone(), signer("alice-node")))]), alice_topologies.clone())),
        ("bob-node".to_string(), PartyAdmin::new("bob-node".into(), std::collections::BTreeMap::from([
            (DomainId::default_domain(), (bob_orderer.clone(), signer("bob-node")))]), bob_topologies.clone())),
    ]);
    // Each participant's admin services, on an address of its own, as `--admin-listen` serves them.
    let mut admin_urls = std::collections::BTreeMap::new();
    for (id, store, packages) in [("alice-node", &alice_submission_store, &alice_packages),
        ("bob-node", &bob_submission_store, &bob_packages)]
    {
        let package_admin = altcanton_participant::packages::PackageAdmin::new(party_admins[id].clone(),
            store.clone(), packages.clone());
        let url = altcanton_participant::packages::serve_admin(party_admins[id].clone(), package_admin).await?;
        println!("{id}'s admin services: {url}");
        admin_urls.insert(id.to_string(), url);
    }
    let parties = order_topology(&admin, &map, &[&alice_topologies, &bob_topologies], &carol_key,
        &admin_urls, &party_admins).await?;

    let alice_orderer_tick = alice_orderer.clone();
    let alice_submission_addr = start_submission(
        "alice-node".to_string(),
        alice_topologies,
        MEDIATOR.to_string(),
        alice_submission_store,
        alice_packages,
        alice_orderer,
        signer("alice-node"),
        alice_submission_outcomes,
    )
    .await?;
    let bob_submission_addr = start_submission(
        "bob-node".to_string(),
        bob_topologies,
        MEDIATOR.to_string(),
        bob_submission_store,
        bob_packages,
        bob_orderer,
        signer("bob-node"),
        bob_submission_outcomes,
    )
    .await?;
    println!("alice's submission service: {alice_submission_addr}");
    println!("bob's submission service:   {bob_submission_addr}\n");

    // The scenario submits only as alice, exactly as before it moved onto the
    // service. Bob's submission service is up and serving his own store too,
    // symmetric with alice's, even though this scenario never drives it.
    let mut alice_submitter = SubmissionClient::connect(alice_submission_addr).await?;
    let carol = (&parties["carol"], &SigningKey::from_bytes(carol_key.secret_bytes()));
    let scenario = scenario(&mut alice_submitter, &alice_store, &parties["alice"].0, &parties["bob"].0,
        carol).await?;

    wait_for(&alice_store, "alice", scenario.last_seq).await?;
    wait_for(&bob_store, "bob", scenario.last_seq).await?;

    describe(&alice_store, "alice", &scenario.contracts).await?;
    describe(&bob_store, "bob", &scenario.contracts).await?;
    agree(&mut alice_submitter, &alice_store, &bob_store, &parties["alice"].0, &parties["bob"].0,
        alice_orderer_tick).await?;
    // **Back to the default interval while the demo parks.** Each commitment is itself a tick,
    // and on the chain one can land past the next 5 s grid point, which starts another round
    // that pays fees and logs for as long as the demo runs.
    let parameters = Mapping::DomainParameters {
        ledger_time_tolerance_micros: altcanton_model::topology::DEFAULT_LEDGER_TIME_TOLERANCE_MICROS,
        reconciliation_interval_secs: altcanton_model::topology::DEFAULT_RECONCILIATION_INTERVAL_SECS,
        signing_schemes: altcanton_model::topology::default_signing_schemes() };
    let (seq, _) = order_remote(&admin.url, None, None, Op::Replace, &parameters, &[]).await?;
    println!("seq {seq}: the reconciliation interval goes back to {} s while the demo waits.",
        altcanton_model::topology::DEFAULT_RECONCILIATION_INTERVAL_SECS);

    println!();
    println!("The two stores hold different graphs, and neither holds the whole ledger.");
    println!("The SurrealDB Explorer windows draw them: {}, namespace {}, database alice and bob.", alice_cfg.url, alice_cfg.namespace);
    println!("`just explorer alice` or `just explorer bob` reopens one. Paste the guide's queries into its query panel:");
    println!("{}", guide());
    println!("`just demo-stop` stops the demo, the explorers, SurrealDB and the Solana validator.");
    loop {
        tokio::time::sleep(Duration::from_secs(3600)).await;
    }
}
