//! Piece 2a's demo: one participant reads two ordering authorities through one apply
//! worker, and routes each request to the domain its inputs sit on. Piece 2c's steps 6 and 7
//! move a contract from one domain to the other and exercise it where it arrived.
//!
//! 1. Start the databases: `cargo xtask neo4j-layer3` (this demo uses alice's)
//! 2. Run this demo: `cargo run -p altcanton-participant --example demo_multidomain`
//!    (or `cargo xtask demo-multidomain-up` for both steps at once)
//! 3. Browse the store at http://localhost:7574 (user `neo4j`, password `password`,
//!    connect URL `neo4j://localhost:7787`). Every `Transaction` and `Created` node
//!    carries the `domain` that ordered it, and `MATCH (c:Counter) RETURN c` shows one
//!    watermark per domain.
//!
//! Override the connection with ALICE_STORE_URI, STORE_USER and STORE_PASSWORD.
//!
//! **Two synchronizers, gRPC only.** Each is an in-process sequencer with its own mediator,
//! stamping its own domain on everything it delivers, and each numbers from 0. The chain
//! variant, two counters on one validator, is not built yet.
//!
//! The demo narrates on stdout, and the nodes' events go to stderr as JSON, as in the Layer 3
//! demo. `2>/dev/null` reads the story alone.

use altcanton_chain::Delivery;
use altcanton_model::topology::{Mapping, Op};
use altcanton_model::{DomainId, PartyId, Topology};
use altcanton_participant::client;
use altcanton_participant::run::{self, Route};
use altcanton_participant::submission::{SubmissionService, SubmitRoute};
use altcanton_participant::topology::{Topologies, LATEST};
use altcanton_proto::participant::submission_client::SubmissionClient;
use altcanton_proto::participant::submission_server::SubmissionServer;
use altcanton_proto::participant::{command::Kind, Arguments, Command, CreateCommand, ExerciseCommand,
    HalfOutcome, Outcome, ReassignRequest, SubmitCommandsRequest, SubmitCommandsResponse};
use altcanton_proto::transaction as tx;
use altcanton_proto::topology_proto::topology_admin_server::TopologyAdminServer;
use altcanton_proto::SequencerServer;
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::topology::{describe, order_remote};
use altcanton_sync::{SequencerHandle, SequencerService, SharedTopology, TopologyAdminService, TopologyKey};
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::sync::Arc;
use altcanton_validation::topology::SigningKey;
use altcanton_view::ParticipantStore;
use std::collections::BTreeMap;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tokio_stream::StreamExt;
use tonic::transport::{Channel, Server};

type BoxError = Box<dyn std::error::Error + Send + Sync>;

const NODE: &str = "alice-node";
const COUNTER_WASM: &str = concat!(env!("CARGO_MANIFEST_DIR"),
    "/../altcanton-execution/tests/fixtures/counter.wasm");

/// One domain: a sequencer stamping `domain`, a mediator named `mediator` behind it, and the
/// admin call that orders its topology. Returns the address and the topology key's public half.
async fn start_domain(domain: &str, mediator: &str) -> Result<(String, [u8; 32]), BoxError> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let domain = DomainId::new(domain)?;
    let handle = SequencerHandle::spawn_on(domain.clone(), mediator, 1024);
    // Piece 3: the domain starts empty. alice-node and its hosting arrive as topology
    // transactions, signed with a key this process makes for itself.
    let signer = Arc::new(Keypair::new());
    let key = signer.pubkey().to_bytes();
    let state = SharedTopology::new(Topology::genesis());
    // Subscribe, then spawn: delivery is live-only.
    let cfg = MediatorConfig {
        mediator: mediator.to_string(),
        parties: state.clone(),
        deadline_offset: 20,
        deadline_backstop_ms: 30_000,
        topology_key: Some(TopologyKey { domain: domain.clone(), key }),
        domain: domain.clone(),
        // K11: the topology key signs the mediator's verdicts.
        signer: SigningKey::from_bytes(signer.secret_bytes()),
    };
    let inbox = handle.subscribe(mediator.to_string()).await;
    tokio::spawn(altcanton_sync::mediator::run(handle.clone(), cfg, inbox));
    let svc = SequencerService::new(handle.clone());
    let admin = TopologyAdminService { orderer: handle, sender: "synchronizer".to_string(),
        signer, domain, state };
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

fn create_counter(owner: &PartyId, count: i64) -> Command {
    let entry = |key: &str, v| tx::FieldEntry { key: key.into(), value: Some(tx::Value { v: Some(v) }) };
    Command {
        kind: Some(Kind::Create(CreateCommand {
            code_ref: Some(tx::CodeRef { module: "counter".into(), name: "Counter".into() }),
            arguments: Some(Arguments { fields: vec![
                entry("owner", tx::value::V::Str(owner.0.clone())),
                entry("count", tx::value::V::Int(count)),
            ] }),
        })),
    }
}

fn increment(target: &str) -> Command {
    Command {
        kind: Some(Kind::Exercise(ExerciseCommand {
            target: target.into(),
            choice: "Increment".into(),
            argument: Some(Arguments { fields: vec![] }),
            code_ref: None,
        })),
    }
}

/// Every command acts as alice, `name::fingerprint` (K12).
async fn submit(client: &mut SubmissionClient<Channel>, alice: &PartyId, domain: Option<&str>, seed: u8,
    command: Command) -> Result<SubmitCommandsResponse, tonic::Status>
{
    client.submit_commands(SubmitCommandsRequest {
        domain: domain.map(String::from),
        act_as: vec![alice.0.clone()],
        seed: vec![seed; 32],
        commands: vec![command],
    }).await.map(|r| r.into_inner())
}

fn half(h: &Option<HalfOutcome>) -> String {
    let Some(h) = h else { return "not sent".into() };
    let o = Outcome::try_from(h.outcome).map(|o| o.as_str_name()).unwrap_or("?");
    format!("{o} on {} at sequence {}, verdict at {}", h.domain, h.sequence, h.verdict_sequence)
}

fn outcome(r: &SubmitCommandsResponse) -> String {
    let o = Outcome::try_from(r.outcome).map(|o| o.as_str_name()).unwrap_or("?");
    format!("{o} on {} at sequence {}, verdict at {}", r.domain, r.sequence, r.verdict_sequence)
}

/// The id of the active counter created on `domain`.
async fn counter_on(store: &ParticipantStore, domain: &str) -> Result<String, BoxError> {
    let mut rows = store.inner.graph.execute(neo4rs::query(
        "MATCH (c:Created {domain:$d}) WHERE NOT (c)<-[:CONSUMES]-() RETURN c.contract_id AS id")
        .param("d", domain)).await?;
    let row = rows.next().await?.ok_or(format!("no active counter on {domain}"))?;
    Ok(row.get::<String>("id")?)
}

#[tokio::main]
async fn main() -> Result<(), BoxError> {
    // The same block as the participant binary; see its comment in src/main.rs.
    let filter = tracing_subscriber::EnvFilter::builder()
        .with_default_directive(tracing_subscriber::filter::LevelFilter::INFO.into())
        .from_env_lossy();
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

    let uri = std::env::var("ALICE_STORE_URI").unwrap_or_else(|_| "neo4j://127.0.0.1:7787".into());
    let user = std::env::var("STORE_USER").unwrap_or_else(|_| "neo4j".into());
    let pass = std::env::var("STORE_PASSWORD").unwrap_or_else(|_| "password".into());
    let store = ParticipantStore::connect(NODE, &uri, &user, &pass).await?;
    store.bootstrap().await?;
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };

    println!("Two synchronizers: domain-a (mediator med-a) and domain-b (mediator med-b).");
    let (a_addr, a_key) = start_domain("domain-a", "med-a").await?;
    let (b_addr, b_key) = start_domain("domain-b", "med-b").await?;
    let mut streams = Vec::new();
    let mut routes = BTreeMap::new();
    let mut submit_routes = BTreeMap::new();
    let mut genesis = Vec::new();
    let domains = [("domain-a", a_addr, a_key, "med-a"), ("domain-b", b_addr, b_key, "med-b")];
    // alice-node's member key: it co-signs its admission on each domain (piece 5-1) and signs
    // every request and response it sends there (piece 5-2).
    let node_key = Keypair::new();
    let signer = Arc::new(SigningKey::from_bytes(node_key.secret_bytes()));
    for (name, addr, key, mediator) in domains.clone() {
        let addr = addr.clone();
        let domain = DomainId::new(name)?;
        let mut c = client::connect(addr).await?;
        // Subscribe before anything submits: delivery is live-only.
        let stream = run::subscribe(&mut c, NODE).await?.map(|i| i.map(Delivery::from));
        streams.push((domain.clone(), stream));
        routes.insert(domain.clone(), Route { mediator: mediator.to_string(), orderer: c.clone(),
            topology_key: key, signer: signer.clone() });
        genesis.push((domain.clone(), Topology::genesis()));
        submit_routes.insert(domain, SubmitRoute {
            orderer: c, mediator: mediator.to_string(), signer: signer.clone() });
    }
    let topologies = Topologies::from_genesis(genesis);
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let (outcomes, _) = tokio::sync::broadcast::channel(run::QUEUE);
    let submission_outcomes = outcomes.subscribe();
    let apply = tokio::spawn(run::apply_stream(streams, store, NODE.to_string(), routes, components.clone(), outcomes,
        altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT,
        topologies.clone()));
    let svc = SubmissionService::new(NODE.to_string(), submit_routes,
        reader.inner.clone(), components, submission_outcomes,
        topologies.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let svc_addr = listener.local_addr()?;
    tokio::spawn(Server::builder().add_service(SubmissionServer::new(svc))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    let mut client = SubmissionClient::connect(format!("http://{svc_addr}")).await?;
    println!("Each domain starts with no members. Order {NODE} as a member of both, then alice");
    println!("on {NODE}: four topology transactions, each signed with its domain's topology key");
    println!("and co-signed by {NODE}'s own key, its consent to each.");
    // K12: alice's id names the key of the node that creates her.
    let alice = PartyId::with_fingerprint("alice", &node_key.pubkey().to_bytes());
    // Piece 5: one key per participant process, registered on every domain (K2).
    for (name, addr, _, _) in &domains {
        let member = Mapping::Member { id: NODE.to_string(), key: Some(node_key.pubkey().to_bytes()) };
        let hosting = Mapping::Hosting { party: alice.clone(), participant: NODE.to_string() };
        for mapping in [member, hosting] {
            let (seq, serial) = order_remote(addr, Op::Replace, &mapping, &[&node_key]).await?;
            println!("   {name}: {} at sequence {seq}, serial {serial}", describe(&mapping));
        }
        // The admin call returns once the mediator has folded it; the node folds on its own.
        let domain = DomainId::new(*name)?;
        while topologies.hosts(&domain, &alice, LATEST).is_none() {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }
    println!("{NODE} hosts alice on both, and applies both through one worker.\n");

    println!("1. Create a counter on domain-a. A create has no inputs, so it names its domain.");
    println!("   {}", outcome(&submit(&mut client, &alice, Some("domain-a"), 1, create_counter(&alice, 0)).await?));
    println!("2. Create a counter on domain-b. Each domain numbers from 0.");
    println!("   {}", outcome(&submit(&mut client, &alice, Some("domain-b"), 2, create_counter(&alice, 10)).await?));

    let on_a = counter_on(&reader, "domain-a").await?;
    println!("3. Increment domain-a's counter, naming domain-b. Its input sits on domain-a,");
    println!("   so the participant refuses it before anything is ordered.");
    match submit(&mut client, &alice, Some("domain-b"), 3, increment(&on_a)).await {
        Ok(r) => return Err(format!("expected a refusal, got {}", outcome(&r)).into()),
        Err(status) => println!("   refused: {:?}: {}", status.code(), status.message()),
    }
    println!("4. The same increment, naming no domain. It routes to domain-a, where its input sits.");
    println!("   {}", outcome(&submit(&mut client, &alice, None, 4, increment(&on_a)).await?));
    println!("5. A create naming no domain has nothing to route by, and this node orders on two.");
    match submit(&mut client, &alice, None, 5, create_counter(&alice, 1)).await {
        Ok(r) => return Err(format!("expected a refusal, got {}", outcome(&r)).into()),
        Err(status) => println!("   refused: {:?}: {}", status.code(), status.message()),
    }

    let moving = counter_on(&reader, "domain-a").await?;
    println!("6. Reassign domain-a's counter to domain-b: an unassignment ordered on domain-a,");
    println!("   then an assignment ordered on domain-b.");
    let r = client.reassign(ReassignRequest { submitter: alice.0.clone(),
        contract_id: moving.clone(), target: "domain-b".into(), seed: vec![6; 32] }).await?.into_inner();
    println!("   unassign: {}", half(&r.unassign));
    println!("   assign:   {} ({} attempt(s))", half(&r.assign), r.assign_attempts);
    println!("7. Increment the reassigned counter, naming no domain. It now sits on domain-b,");
    println!("   so it routes there.");
    println!("   {}", outcome(&submit(&mut client, &alice, None, 7, increment(&moving)).await?));

    println!("\nEach domain keeps its own watermark:");
    for name in ["domain-a", "domain-b"] {
        println!("   {name}: applied through sequence {}", reader.applied_seq(&DomainId::new(name)?).await?);
    }
    println!("\nBrowse the store at http://localhost:7574. Ctrl-C stops the demo.");
    apply.await??;
    Ok(())
}
