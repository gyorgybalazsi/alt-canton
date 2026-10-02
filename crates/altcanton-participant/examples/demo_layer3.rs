//! Layer 3 (3b) demo: two participants build different views of one ordered
//! stream, each in its own Neo4j database.
//!
//! 1. Start the two databases: `cargo xtask neo4j-layer3`
//! 2. Run this demo: `cargo run -p altcanton-participant --example demo_layer3`
//!    (or `cargo xtask demo-layer3-up` for both steps at once)
//! 3. Browse alice's store at http://localhost:7574 and bob's at
//!    http://localhost:7575 (user `neo4j`, password `password`). Set the connect
//!    URL in both browsers — alice is `neo4j://localhost:7787` and bob is
//!    `neo4j://localhost:7788`, because the browser defaults to 7687, which this
//!    demo deliberately leaves to any Neo4j you already run.
//!
//! Each browser applies this demo's stylesheet and plays its own guide as soon
//! as it connects, so nodes carry readable captions instead of being grey
//! circles, and the queries arrive ready to click.
//!
//! Override the connections with env vars: ALICE_STORE_URI, BOB_STORE_URI,
//! STORE_USER, STORE_PASSWORD.
//!
//! `--ordering solana` runs the same scenario on a local Solana validator instead
//! of the in-process sequencer: `cargo xtask validator` starts the chain and
//! `cargo xtask demo-layer3-up solana` does both steps at once. The demo then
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
//! coordinator between them.
//! Each participant groups its own slice under a Transaction node of its own,
//! so bob witnesses fewer transactions than alice and the graph says so.
//!
//! The demo submits every command to alice's own 3c submission service, which runs the
//! `disclosure` example contracts in WASM through the Layer 2 interpreter, so the party
//! sets, the consuming flags and the content-addressed ids are all the contracts' own
//! work rather than this file's. Run `cargo xtask build-contracts` first, or use
//! `cargo xtask demo-layer3-up`, which does it for you.
//!
//! It builds its commands with `altcanton_contract::create_args` and `exercise_args`, from the very
//! types `disclosure-lib` defines and the `disclosure` component compiles. Nothing below writes the
//! package name or a choice name as a string — including the interpreter registration, which reads
//! `Shared::MODULE`. That is what those helpers are for.

use altcanton_chain::config::{ChainConfig, Ordering};
use altcanton_chain::reader::{self, Start};
use altcanton_chain::relay::MemberView;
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
use altcanton_proto::relay_proto::relay_server::RelayServer;
use altcanton_proto::topology_proto::topology_admin_server::TopologyAdminServer;
use altcanton_proto::transaction as tx;
use altcanton_proto::{codec, SequencerServer};
use altcanton_store::Neo4jStore;
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::topology::{describe as topology_line, order_remote};
use altcanton_sync::{RelayService, SequencerHandle, SequencerService, SharedTopology, TopologyAdminService,
    TopologyKey};
use altcanton_validation::topology::SigningKey;
use altcanton_view::ParticipantStore;
use altcanton_contract::Template as _;
use disclosure_lib::{Archive, Private, Reveal, Revealed, Shared};
use solana_keypair::Keypair;
use solana_signer::Signer as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_stream::wrappers::TcpListenerStream;
use tokio_stream::Stream;
use tonic::transport::{Channel, Server};
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::EnvFilter;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// §13's party map, and the name the informee tree is addressed to. The
/// synchronizer and both participants read these same two constants. A
/// submitter that spells the mediator differently from the synchronizer
/// addresses every tree to nobody, and every transaction then times out.
const PARTY_MAP: &str = "alice=alice-node,bob=bob-node";
const MEDIATOR: &str = "mediator";

/// Where `--ordering solana` looks for the chain when `--rpc-url` is absent. It is the port
/// `cargo xtask validator` binds.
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

fn wasm_path() -> String {
    format!(
        "{}/../altcanton-execution/tests/fixtures/disclosure.wasm",
        env!("CARGO_MANIFEST_DIR")
    )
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
        .submit_commands(SubmitCommandsRequest {
            domain: None,
            act_as: vec![act_as.to_string()],
            seed: vec![seed; 32],
            commands,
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
    let mut rows = store
        .inner
        .graph
        .execute(
            neo4rs::query(
                "MATCH (c:Created {template_module:$m, template_name:$n}) \
                 WHERE NOT (c)<-[:CONSUMES]-() RETURN c.contract_id AS id",
            )
            .param("m", module)
            .param("n", name),
        )
        .await?;
    let row = rows.next().await?.ok_or("no active contract of that template")?;
    Ok(row.get::<String>("id")?)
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
/// `Execute`, as `cargo xtask party submit` does.
async fn scenario(client: &mut SubmissionClient<Channel>, store: &ParticipantStore, alice: &str, bob: &str,
    carol: (&PartyId, &SigningKey)) -> Result<Scenario, BoxError>
{
    // Every part of the command comes from one `Shared` value, in one call. A client
    // never holds a code ref and an argument set separately, so it cannot pair one
    // template's ref with another's values.
    let create_shared = create_args(
        &Shared { owner: alice.into(), watcher: bob.into(), amount: 100 },
        |module, name, leaves| Command {
            kind: Some(Kind::Create(CreateCommand {
                code_ref: Some(tx::CodeRef { module: module.into(), name: name.into() }),
                arguments: Some(Arguments { fields: codec::args_to_proto(&leaves.into()) }),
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
        &Private { owner: alice.into(), amount: 7 },
        |module, name, leaves| Command {
            kind: Some(Kind::Create(CreateCommand {
                code_ref: Some(tx::CodeRef { module: module.into(), name: name.into() }),
                arguments: Some(Arguments { fields: codec::args_to_proto(&leaves.into()) }),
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
        |module, name, choice, leaves| Command {
            kind: Some(Kind::Exercise(ExerciseCommand {
                target: private.clone(),
                choice: choice.into(),
                argument: Some(Arguments { fields: codec::args_to_proto(&leaves.into()) }),
                code_ref: Some(tx::CodeRef { module: module.into(), name: name.into() }),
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

    // One builder serves both archivals below. `Archive`'s template is `Shared`, and
    // both archivals aim at the same `Shared` contract, so the claim is the same too.
    let archive = |target: String| {
        exercise_args(&Archive, |module, name, choice, leaves| Command {
            kind: Some(Kind::Exercise(ExerciseCommand {
                target,
                choice: choice.into(),
                argument: Some(Arguments { fields: codec::args_to_proto(&leaves.into()) }),
                code_ref: Some(tx::CodeRef { module: module.into(), name: name.into() }),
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
        &Private { owner: carol.0.as_str().into(), amount: 3 },
        |module, name, leaves| Command {
            kind: Some(Kind::Create(CreateCommand {
                code_ref: Some(tx::CodeRef { module: module.into(), name: name.into() }),
                arguments: Some(Arguments { fields: codec::args_to_proto(&leaves.into()) }),
            })),
        },
    );
    let refused = submit(client, &carol.0, 6, vec![create_carols()]).await
        .expect_err("a participant cannot submit for an external party");
    println!("carol is external: alice's participant refuses to submit for her alone: {}",
        refused.downcast::<tonic::Status>().map_err(|e| format!("not a status: {e}"))?.message());
    let request = SubmitCommandsRequest { domain: None, act_as: vec![carol.0.clone()], seed: vec![6; 32],
        commands: vec![create_carols()] };
    let (reviewed, resp) = altcanton_participant::wallet::submit(client, request, carol, carol_key).await?;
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

/// One slide of a Neo4j Browser guide. A `runnable` block is clickable in the
/// guide pane, which is how the queries reach the browser: favourites live in
/// the browser's own localStorage and no server can write them.
fn slide(title: &str, text: &str, cypher: &str) -> String {
    format!(
        "<slide class=\"row-fluid\"><div class=\"col-sm-12\">\
         <h3>{title}</h3><p>{text}</p>\
         <pre class=\"pre-scrollable code runnable\">{cypher}</pre>\
         </div></slide>"
    )
}

/// A Neo4j Browser stylesheet (GraSS), applied automatically alongside the
/// guide. Without it every node is an unlabelled grey circle and you have to
/// click one to learn what it is. GraSS selects on labels and properties only,
/// so an archived contract cannot be styled apart from an active one — archival
/// is an incoming CONSUMES edge here, not a property.
fn stylesheet() -> &'static str {
    r#"node {
  diameter: 50px;
  color: #A5ABB6;
  border-color: #9AA1AC;
  border-width: 2px;
  text-color-internal: #FFFFFF;
  font-size: 10px;
}
relationship {
  color: #A5ABB6;
  shaft-width: 1px;
  font-size: 8px;
  padding: 3px;
  text-color-external: #000000;
  text-color-internal: #FFFFFF;
  caption: "<type>";
}
node.Created {
  color: #68BDF6;
  border-color: #5CA8DB;
  diameter: 65px;
  /* Ids are content-addressed, so 64 hex characters — the code ref says more
     at a glance, and clicking the node shows the id. Two properties now, so the
     caption keeps naming the package as well as the template. */
  caption: "{template_module}#{template_name}";
}
node.Exercised {
  color: #FFC454;
  border-color: #D7A013;
  diameter: 55px;
  caption: "{choice_name}";
}
node.Fetched {
  color: #6DCE9E;
  border-color: #60B58B;
  diameter: 55px;
  caption: "fetch";
}
node.Party {
  color: #C990C0;
  border-color: #B261A5;
  diameter: 50px;
  caption: "{party_id}";
}
node.Transaction {
  color: #F79767;
  border-color: #F36924;
  diameter: 60px;
  caption: "tx @{offset}";
}
node.Counter {
  color: #D9D9D9;
  border-color: #BDBDBD;
  diameter: 30px;
  caption: "{name}";
}
"#
}

/// The guide's six queries live beside this file as `.cypher`, and `docs/demo-cypher.md` shows the
/// same text. The files are the source, and the doc quotes them. `tests/guide_queries.rs` fails when
/// the two drift, which is what issue #23 item 3 asked for. Each file ends with a newline, so every
/// use trims it.
const Q_LEDGER: &str = include_str!("guide/ledger.cypher");
const Q_CONTRACTS_HELD: &str = include_str!("guide/contracts_held.cypher");
const Q_DIVULGED_EVENTS: &str = include_str!("guide/divulged_events.cypher");
const Q_TRANSACTION_STRUCTURE: &str = include_str!("guide/transaction_structure.cypher");
const Q_WHO_SEES_WHAT: &str = include_str!("guide/who_sees_what.cypher");
const Q_PROGRESS: &str = include_str!("guide/progress.cypher");

/// The guide Neo4j Browser plays when it connects to this participant's store.
fn guide_html(who: &str) -> String {
    let other = if who == "alice" { "bob" } else { "alice" };
    let slides = [
        slide(
            &format!("{who}'s ledger"),
            &format!(
                "This database holds only what {who}'s parties witness. {other} has a different \
                 database with a different graph. Neither holds the whole ledger — the ledger is \
                 the two of them added together. Click a query to run it, and star it to keep it \
                 in Favourites."
            ),
            Q_LEDGER.trim_end(),
        ),
        slide(
            "Contracts held",
            "Every contract this participant stores, and whether it is still active. Compare the \
             answer with the other participant's. Both agree the Shared contract is archived: \
             bob watches it, and a consuming exercise informs the target's stakeholders. They \
             differ on the Private contract, which bob never saw at all. Both hold the Revealed \
             one, which the Reveal exercise created — bob only through divulgence. The ids are \
             content-addressed, so they are SHA-256 of what the contract holds.",
            Q_CONTRACTS_HELD.trim_end(),
        ),
        slide(
            "Divulged events",
            "An event that points at no contract is correct, not corruption. The participant \
             witnessed an action on a contract it is not a stakeholder of, so it keeps the event \
             and stores no contract it was never told about. Empty for alice, one row for bob: \
             the Reveal exercise, whose target — the Private contract — bob never saw.",
            Q_DIVULGED_EVENTS.trim_end(),
        ),
        slide(
            "Transaction structure",
            "Each Transaction node groups one participant's slice of one transaction, and holds \
             nothing else. An ACTION edge points at a root of that slice, and its index says where \
             the action sat in the original transaction, so pruning never renumbers it. A \
             CONSEQUENCE edge joins two events the participant witnessed. Here it joins the Reveal \
             exercise to the contract it created. Bob has that edge too: he witnessed the \
             exercise, so divulgence gave him its consequence, a contract he is not a stakeholder \
             of.",
            Q_TRANSACTION_STRUCTURE.trim_end(),
        ),
        slide(
            "Who sees what",
            "The party roles this participant recorded. A participant only ever stores roles on \
             events it witnessed.",
            Q_WHO_SEES_WHAT.trim_end(),
        ),
        slide(
            "Progress through the stream",
            "The counter holds the next expected sequence, so subtract one. Both participants \
             reach 4. Bob applied every message but witnessed nothing in three of them.",
            Q_PROGRESS.trim_end(),
        ),
    ]
    .concat();
    format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\"><title>{who}'s ledger</title></head>\
         <body><article class=\"guide\"><carousel class=\"deck container-fluid\">{slides}</carousel>\
         </article></body></html>"
    )
}

/// Serve the guides to the browser. The page lives on a different origin from
/// Neo4j Browser, so every response carries CORS headers, for OPTIONS as well
/// as GET.
async fn serve_guides(port: u16) -> Result<(), BoxError> {
    let listener = TcpListener::bind(("127.0.0.1", port)).await?;
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let Ok(n) = sock.read(&mut buf).await else { return };
                let req = String::from_utf8_lossy(&buf[..n]);
                let mut parts = req.split_whitespace();
                let method = parts.next().unwrap_or("GET");
                let path = parts.next().unwrap_or("/");
                let (body, content_type) = match path {
                    "/alice.html" => (guide_html("alice"), "text/html; charset=utf-8"),
                    "/bob.html" => (guide_html("bob"), "text/html; charset=utf-8"),
                    "/demo.grass" => (stylesheet().to_string(), "text/plain; charset=utf-8"),
                    _ => (
                        "<p>Try /alice.html, /bob.html or /demo.grass</p>".to_string(),
                        "text/html; charset=utf-8",
                    ),
                };
                let body = if method == "OPTIONS" { String::new() } else { body };
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\n\
                     Content-Length: {}\r\nAccess-Control-Allow-Origin: *\r\n\
                     Access-Control-Allow-Methods: GET, OPTIONS\r\n\
                     Access-Control-Allow-Headers: *\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            });
        }
    });
    Ok(())
}

/// The sequencer, with §10's mediator running beside it.
///
/// **Without the mediator the demo commits nothing.** Under B2 a submitter
/// addresses an informee tree to `MEDIATOR` and then waits for the verdict that
/// tree draws. Nothing else produces one, so every one of the five transactions
/// below would wait for ever.
///
/// **It starts with an empty topology** (piece 3). It serves the admin call beside the
/// sequencer, and returns the topology key's public half with the address, so the participants
/// can check what the admin call orders.
async fn start_sequencer() -> Result<(String, [u8; 32]), BoxError> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let handle = SequencerHandle::spawn(1024);
    let signer = Arc::new(Keypair::new());
    let key = signer.pubkey().to_bytes();
    let state = SharedTopology::new(Topology::genesis());
    // Subscribe, then spawn. Delivery is live-only, so a mediator that
    // subscribed inside its own spawned future could miss a tree submitted
    // meanwhile. `altcanton-sync/src/main.rs` states the rule and this follows
    // it.
    let cfg = MediatorConfig {
        mediator: MEDIATOR.to_string(),
        parties: state.clone(),
        deadline_offset: 20,
        deadline_backstop_ms: 30_000,
        topology_key: Some(TopologyKey { domain: DomainId::default_domain(), key }),
        domain: DomainId::default_domain(),
        // K11: the topology key signs the mediator's verdicts.
        signer: SigningKey::from_bytes(signer.secret_bytes()),
    };
    let inbox = handle.subscribe(MEDIATOR.to_string()).await;
    tokio::spawn(altcanton_sync::mediator::run(handle.clone(), cfg, inbox));
    let svc = SequencerService::new(handle.clone());
    let admin = TopologyAdminService { orderer: handle, sender: "synchronizer".to_string(),
        signer, domain: DomainId::default_domain(), state };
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
    key: [u8; 32],
    member_keys: std::collections::BTreeMap<String, Arc<Keypair>>,
}

/// A chain domain's genesis: the mediator, admitted under the topology key (T6), which is what
/// lets every reader attribute the first topology transaction.
fn chain_genesis(key: [u8; 32]) -> Topology {
    Topology::genesis_with_members( [(MEDIATOR.to_string(), Some(key))])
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
    let topology_key = mediator_key.pubkey().to_bytes();
    // K11: the same key signs the mediator's verdicts.
    let verdict_key = SigningKey::from_bytes(mediator_key.secret_bytes());
    let member_keys = [("alice-node".to_string(), Arc::new(alice_key.insecure_clone())),
        ("bob-node".to_string(), Arc::new(bob_key.insecure_clone()))].into();
    let topology = SharedTopology::new(chain_genesis(topology_key));
    let members = MemberView::new(topology.clone());
    let funded = [relay_key, alice_key.pubkey(), bob_key.pubkey(), mediator_key.pubkey()];

    // The relay, on an ephemeral port, following `start_sequencer`'s bind-then-serve pattern
    // above. It talks to no chain, so it can start before the validator has finalized anything.
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let relay_uri = format!("http://{}", listener.local_addr()?);
    // One directory per run, so two demos never read each other's batches. The relay writes one
    // file per root into it and needs it to exist.
    let batch_dir =
        std::env::temp_dir().join(format!("altcanton-demo-batches-{}", std::process::id()));
    std::fs::create_dir_all(&batch_dir)?;
    let relay = RelayService::new(relay_keypair.clone(), members.clone(), batch_dir.clone());

    // One configuration per node, differing only in the keypair. `ChainConfig` builds both the
    // submitter and the reader, so neither this demo nor either binary names `solana-client` or
    // decides a commitment level for itself.
    let config = |keypair: Keypair| ChainConfig {
        rpc_url: rpc_url.to_string(),
        relay: relay_uri.clone(),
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
    // **Before anything else touches the RPC endpoint.** `cargo xtask validator` returns as soon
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
    // Piece 4: the mediator's key alone may release locks, at the synchronizer's default `D`.
    let created = solana::initialize_if_absent(&rpc, &relay_keypair, &mediator.keypair.pubkey(),
        altcanton_sync::order_locks::DEFAULT_LOCK_TTL).await?;
    println!("relay:         {relay_uri}");
    println!("batches:       {}", batch_dir.display());
    println!(
        "counter:       {} ({})",
        solana::counter_address(&relay_key),
        if created { "created by this run" } else { "already on the chain" }
    );

    // The relay and the admin call on one port, as `altcanton-sync`'s `on_chain` serves them.
    let admin = TopologyAdminService { orderer: mediator.orderer(MEDIATOR, &members)?,
        sender: MEDIATOR.to_string(), signer: Arc::new(mediator.keypair.insecure_clone()),
        domain: DomainId::default_domain(), state: topology.clone() };
    tokio::spawn(async move {
        Server::builder()
            .add_service(RelayServer::new(relay))
            .add_service(TopologyAdminServer::new(admin))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .unwrap();
    });

    // The mediator's own submitter and its own view of the chain, exactly as
    // `altcanton-sync`'s `on_chain` builds them: from genesis, settling only from the live
    // head (T9). Started before this returns, so that it is already reading when the first
    // request is ordered.
    let orderer = mediator.orderer(MEDIATOR, &members)?;
    let reading = mediator.reader(MEDIATOR, altcanton_model::DomainId::DEFAULT, &members);
    let below = reader::live_head(&reading).await?;
    let stream = reader::read(reading, Start::Genesis).await?;
    // The depth `altcanton-sync`'s binary gives the same inbox. The pump waits on a full inbox
    // rather than dropping, which holds the reader rather than losing a sequence.
    let (tx, inbox) = mpsc::channel(1024);
    let key = TopologyKey { domain: DomainId::default_domain(), key: topology_key };
    tokio::spawn(altcanton_sync::pump(stream, tx, Some(altcanton_sync::CatchUp { below,
        topology: topology.clone(), key: key.clone(), node: MEDIATOR.to_string() })));
    let cfg = MediatorConfig {
        mediator: MEDIATOR.to_string(),
        parties: topology,
        deadline_offset: 20,
        deadline_backstop_ms: 30_000,
        topology_key: Some(key),
        domain: DomainId::default_domain(),
        signer: verdict_key,
    };
    tokio::spawn(altcanton_sync::mediator::run(orderer, cfg, inbox));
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
            return Err("the validator did not finalize a slot within 60 s; is `cargo xtask validator` running?".into());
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
    store: Neo4jStore,
    components: Vec<(String, PathBuf)>,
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

/// Order every member and hosting `map` holds through the admin call at `url`, then wait until
/// every node in `nodes` has folded the last of them. The admin call returns once the mediator
/// has folded a transaction; each participant folds on its own stream, in its own time.
///
/// **The map names each party plainly, and this derives its id** (K12): `name::fingerprint`, under
/// the member key of the participant that first hosts it. The ids come back, keyed by name.
///
/// Piece 5-3: `carol` is external. Her own key, which only her wallet holds, names her and
/// consents to her key and to her hosting on alice's participant.
async fn order_topology(admin: &Admin, map: &Topology, nodes: &[&Topologies], carol: &Keypair)
    -> Result<std::collections::BTreeMap<String, PartyId>, BoxError>
{
    let url = &admin.url;
    let domain = DomainId::default_domain();
    let members: Vec<String> = map.members(0).into_keys().collect();
    println!("topology: the domain starts empty, so order its members and hostings. Each is signed");
    println!("by the topology key and co-signed by the participant it names, its consent.");
    // Piece 5: every member has a key (K2), and it signs that member's requests and responses.
    // On the chain it is the participant's Solana key.
    let keys: std::collections::BTreeMap<String, Arc<Keypair>> = members.iter()
        .map(|id| (id.clone(), admin.member_keys.get(id).cloned().unwrap_or_else(|| Arc::new(Keypair::new()))))
        .collect();
    let mut mappings: Vec<(Mapping, &Keypair)> = members.iter()
        .map(|id| (Mapping::Member { id: id.clone(), key: Some(keys[id].pubkey().to_bytes()) },
            keys[id].as_ref()))
        .collect();
    let mut parties = std::collections::BTreeMap::new();
    for id in &members {
        for named in map.parties_of(id, 0) {
            let party = PartyId::with_fingerprint(&named.0, &keys[id].pubkey().to_bytes());
            parties.insert(named.0, party.clone());
            mappings.push((Mapping::Hosting { party, participant: id.clone() }, keys[id].as_ref()));
        }
    }
    for (mapping, consent) in &mappings {
        let (seq, serial) = order_remote(url, Op::Replace, mapping, &[*consent]).await?;
        println!("  {} at sequence {seq}, serial {serial}", topology_line(mapping));
    }
    println!("and carol, an external party: her own key names her, and co-signs her key and her hosting.");
    let carol_id = PartyId::with_fingerprint("carol", &carol.pubkey().to_bytes());
    parties.insert("carol".to_string(), carol_id.clone());
    for (mapping, consent) in [
        (Mapping::PartyKey { party: carol_id.clone(), key: carol.pubkey().to_bytes() }, vec![carol]),
        (Mapping::Hosting { party: carol_id, participant: "alice-node".into() },
            vec![keys["alice-node"].as_ref(), carol]),
    ] {
        let (seq, serial) = order_remote(url, Op::Replace, &mapping, &consent).await?;
        println!("  {} at sequence {seq}, serial {serial}", topology_line(&mapping));
    }
    for node in nodes {
        for party in parties.values() {
            while node.hosts(&domain, party, LATEST).is_none() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
    }
    println!();
    Ok(parties)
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

async fn count(store: &ParticipantStore, cypher: &str) -> Result<i64, BoxError> {
    let mut rows = store.inner.graph.execute(neo4rs::query(cypher)).await?;
    Ok(rows.next().await?.ok_or("query returned no row")?.get::<i64>("c")?)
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
                // `FieldMap` has no `Display`; `Debug` prints the leaves readably.
                row.arguments.0,
            ),
            None => println!("  {label:<9} {short}…  not held — {name} never witnessed its creation"),
        }
    }
    let events = count(store, "MATCH (n:Exercised) RETURN count(n) AS c").await?;
    let dangling = count(
        store,
        "MATCH (n:Exercised) WHERE NOT EXISTS { (n)-[:TARGET]->() } RETURN count(n) AS c",
    )
    .await?;
    let tree = count(store, "MATCH ()-[r:CONSEQUENCE]->() RETURN count(r) AS c").await?;
    println!("  exercise events: {events}, of which {dangling} point at no contract");
    println!("  consequence edges: {tree}");
    let txs = count(store, "MATCH (t:Transaction) RETURN count(t) AS c").await?;
    println!("  transactions witnessed: {txs} of 5");
    println!("  applied through seq {}", store.applied_seq(&altcanton_model::DomainId::default_domain()).await?);
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), BoxError> {
    // The demo's own narration stays on stdout as `println!`. This stream is
    // separate and goes to stderr, so `cargo xtask demo-layer3-up 2>/dev/null` reads as a
    // story on its own. Left together in a terminal the two interleave, which is
    // the price of the INFO default.
    //
    // The same block as both binaries. See crates/altcanton-sync/src/main.rs for
    // why there is no shared helper.
    let filter = EnvFilter::builder()
        .with_default_directive(LevelFilter::INFO.into())
        .from_env_lossy();
    // neo4rs talks at INFO about its connection pool — eight lines per demo run
    // about pool sizes and new connections, none of them about the ledger. This
    // cuts that target to WARN, which keeps every warning it raises: the
    // client-side-routing notice, and the two that matter, telling an operator that
    // a store URI's embedded credentials and its path are being ignored. An earlier
    // revision used `neo4rs=error` here and lost those two.
    //
    // Applied only when RUST_LOG carries directives, so the variable stays
    // authoritative. Tested for a non-empty value rather than for presence:
    // `RUST_LOG=` is set but supplies nothing, and `from_env_lossy` then yields the
    // same filter as an unset one. Matching on presence alone would drop this cut
    // for a shell wrapper or a compose file that exports the name empty.
    let filter = match std::env::var("RUST_LOG") {
        Ok(directives) if !directives.trim().is_empty() => filter,
        _ => filter.add_directive("neo4rs=warn".parse().expect("a literal directive")),
    };
    tracing_subscriber::fmt()
        .json()
        .with_current_span(true)
        .with_span_list(true)
        .with_writer(std::io::stderr)
        .with_env_filter(filter)
        .init();

    let alice_uri = std::env::var("ALICE_STORE_URI").unwrap_or_else(|_| "neo4j://127.0.0.1:7787".into());
    let bob_uri = std::env::var("BOB_STORE_URI").unwrap_or_else(|_| "neo4j://127.0.0.1:7788".into());
    let user = std::env::var("STORE_USER").unwrap_or_else(|_| "neo4j".into());
    let pass = std::env::var("STORE_PASSWORD").unwrap_or_else(|_| "password".into());

    let (ordering, rpc_url) = args()?;

    let guide_port: u16 = std::env::var("GUIDE_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(8474);
    serve_guides(guide_port).await?;

    println!("guides:        http://localhost:{guide_port}/alice.html and /bob.html");
    println!("stylesheet:    http://localhost:{guide_port}/demo.grass");
    println!("alice's store: {alice_uri}");
    println!("bob's store:   {bob_uri}");
    let alice_store = ParticipantStore::connect("alice-node", &alice_uri, &user, &pass).await?;
    let bob_store = ParticipantStore::connect("bob-node", &bob_uri, &user, &pass).await?;
    alice_store.bootstrap().await?;
    bob_store.bootstrap().await?;

    // §13: the map is one source of truth: on either path it is what the demo orders as
    // topology transactions.
    let map = Topology::parse(PARTY_MAP)?;
    let demo = Demo {
        alice_uri,
        bob_uri,
        user,
        pass,
        guide_port,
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
                chain_genesis(chain.admin.key))]);
            let (alice_topologies, bob_topologies) = (genesis(), genesis());
            let alice_members = alice_topologies.members(&DomainId::default_domain());
            let bob_members = bob_topologies.members(&DomainId::default_domain());
            // The same order as the gRPC arm: fix each reader's start position before the
            // scenario submits anything. `reader::read` returns once it is fixed, so an order
            // placed afterwards is delivered.
            let alice_orderer = chain.alice.orderer("alice-node", &alice_members)?;
            let bob_orderer = chain.bob.orderer("bob-node", &bob_members)?;
            let fetch_timeout = chain.alice.fetch_timeout;
            // Both stores are fresh every run — `cargo xtask neo4j-layer3` recreates the two
            // containers — so both readers start from genesis, as a fresh store in the binary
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
    alice_uri: String,
    bob_uri: String,
    user: String,
    pass: String,
    guide_port: u16,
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
        alice_uri,
        bob_uri,
        user,
        pass,
        guide_port,
        map,
        alice_store,
        bob_store,
    } = demo;
    // Piece 5-2: each node signs with its member key, and checks verdicts against the topology key.
    let signer = |id: &str| Arc::new(SigningKey::from_bytes(admin.member_keys[id].secret_bytes()));
    let route = |orderer: O, id: &str| run::default_route(MEDIATOR.to_string(), orderer, admin.key, signer(id));
    let (alice_outcomes, _) = tokio::sync::broadcast::channel(run::QUEUE);
    let (bob_outcomes, _) = tokio::sync::broadcast::channel(run::QUEUE);

    // Each apply loop takes its sender itself, not a clone, so it holds the last
    // one. A broadcast channel closes only when every sender drops, and a sender
    // kept here would leave a request waiting on a loop that has stopped.
    let alice_submission_outcomes = alice_outcomes.subscribe();
    let bob_submission_outcomes = bob_outcomes.subscribe();

    // Taken before `store` moves into the apply loop below. `Neo4jStore` clones
    // as a handle onto one pool, so the submission services open no third
    // connection to either database.
    let alice_submission_store = alice_store.inner.clone();
    let bob_submission_store = bob_store.inner.clone();

    // The handles are dropped rather than kept: `tokio::spawn` runs a task to
    // completion regardless, and this demo advertises both submission addresses
    // below and leaves them live while it parks, so it never aborts these.
    // One list, read by both the apply loops and the submission services. §9's
    // check 3 re-interprets every view a recipient receives, so a recipient
    // holding no component would reject everything it is sent.
    let components = vec![(Shared::MODULE.to_string(), PathBuf::from(wasm_path()))];
    let _alice_loop = tokio::spawn(run::apply_stream(
        vec![(altcanton_model::DomainId::default_domain(), alice_stream)],
        ParticipantStore::connect("alice-node", &alice_uri, &user, &pass).await?,
        "alice-node".to_string(),
        route(alice_orderer.clone(), "alice-node"),
        components.clone(),
        alice_outcomes,
        fetch_timeout,
        alice_topologies.clone()));
    let _bob_loop = tokio::spawn(run::apply_stream(
        vec![(altcanton_model::DomainId::default_domain(), bob_stream)],
        ParticipantStore::connect("bob-node", &bob_uri, &user, &pass).await?,
        "bob-node".to_string(),
        route(bob_orderer.clone(), "bob-node"),
        components.clone(),
        bob_outcomes,
        fetch_timeout,
        bob_topologies.clone()));

    // Carol's wallet key. The demo plays her wallet too, and no participant is given it.
    let carol_key = Keypair::new();
    let parties = order_topology(&admin, &map, &[&alice_topologies, &bob_topologies], &carol_key).await?;

    let alice_submission_addr = start_submission(
        "alice-node".to_string(),
        alice_topologies,
        MEDIATOR.to_string(),
        alice_submission_store,
        components.clone(),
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
        components,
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

    println!();
    println!("The two stores hold different graphs, and neither holds the whole ledger.");
    println!("Browse alice at http://localhost:7574 and bob at http://localhost:7575");
    println!("(neo4j/password; connect alice to neo4j://localhost:7787 and bob to :7788).");
    println!("Each browser plays its own guide on connect, with the queries ready to click.");
    println!("The guides are served from http://localhost:{guide_port}, so leave this running.");
    println!("Press Ctrl-C to stop. The databases outlive it; `cargo xtask neo4j-layer3-stop` clears them.");
    loop {
        tokio::time::sleep(Duration::from_secs(3600)).await;
    }
}
