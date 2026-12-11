//! Piece 2a's demo: one participant reads two ordering authorities through one apply
//! worker, and routes each request to the domain its inputs sit on. Piece 2c's steps 6 and 7
//! move a contract from one domain to the other and exercise it where it arrived.
//!
//! 1. Start the server and its databases: `just surreal` (this demo uses alice's)
//! 2. Run this demo: `cargo run -p altcanton-participant --example demo_multidomain`
//!    (or `just demo-multidomain-up` for both steps at once)
//! 3. Watch the store in SurrealDB Explorer: `just explorer alice` opens its Canton view
//!    (`just demo-multidomain-up` opens it itself) on `ws://localhost:8000`, namespace
//!    `altcanton`, database `alice`, user `alice`, password `password`. Every `transaction` and
//!    `created` record carries the `domain` that ordered it, and `SELECT * FROM counter WHERE name = 'applied_seq'`
//!    shows one watermark per domain.
//!
//! Override the connection with SURREAL_URL, SURREAL_NAMESPACE and STORE_PASSWORD.
//!
//! **Two orderings.** `--ordering grpc`, the default, runs two in-process sequencers, each with
//! its own mediator, stamping its own domain on everything it delivers. `--ordering solana` runs
//! the same scenario on two counters of one local validator: two relay keys, so two counters,
//! each with its own relay and mediator in this process. `just solana-validator` starts the
//! chain, `just demo-multidomain-up solana` does every step at once, and `--rpc-url`
//! points it elsewhere. Either way each domain numbers from 0.
//!
//! The demo narrates on stdout, and the nodes' events go as JSON to `.demo/log/demo-multidomain.log`,
//! with WARN and up on stderr too, as in the Layer 3 demo.

use altcanton_chain::config::Ordering;
use altcanton_chain::reader::{self, Start};
use altcanton_chain::{Delivery, Orderer};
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
use altcanton_proto::{SequencerAuthenticationServer, SequencerServer};
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::testing::ChainDomain;
use altcanton_sync::topology::{describe, order_remote};
use altcanton_sync::{MemberAuth, MemberAuthMode, MemberAuthService, SequencerHandle, SequencerService, SharedTopology,
    TopologyAdminService, TopologyKey};
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::sync::Arc;
use altcanton_validation::topology::SigningKey;
use altcanton_view::ParticipantStore;
use std::collections::BTreeMap;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tokio_stream::{Stream, StreamExt};
use tonic::transport::{Channel, Server};

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// One domain's deliveries, boxed so that either ordering's stream fits one `Vec`.
type Deliveries = std::pin::Pin<Box<dyn Stream<Item = Result<Delivery, BoxError>> + Send>>;

/// Where `--ordering solana` looks for the chain when `--rpc-url` is absent: `just solana-validator`'s
/// port.
const DEFAULT_RPC_URL: &str = "http://127.0.0.1:8899";

/// `--ordering grpc|solana` and `--rpc-url`, nothing else: the demo generates every key itself.
fn args() -> Result<(Ordering, String), BoxError> {
    let mut ordering = Ordering::Grpc;
    let mut rpc_url = DEFAULT_RPC_URL.to_string();
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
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

/// One domain as the participant sees it: its mediator, the address of its admin call, its
/// topology key, and the genesis it starts from.
struct Domain {
    name: DomainId,
    mediator: &'static str,
    admin: String,
    topology_key: altcanton_model::PublicKey,
    genesis: Topology,
}

const NODE: &str = "alice-node";
const COUNTER_WASM: &str = concat!(env!("CARGO_MANIFEST_DIR"),
    "/../altcanton-execution/tests/fixtures/counter.wasm");

/// One domain: a sequencer stamping `domain`, a mediator named `mediator` behind it, and the
/// admin call that orders its topology. Returns the address and the topology key's public half.
async fn start_domain(domain: &str, mediator: &str) -> Result<(String, altcanton_model::PublicKey), BoxError> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let domain = DomainId::new(domain)?;
    let handle = SequencerHandle::spawn_on(domain.clone(), mediator, 1024);
    // Piece 3: the domain starts empty. alice-node and its hosting arrive as topology
    // transactions, signed with a key this process makes for itself.
    let signer = Arc::new(Keypair::new());
    let key = altcanton_model::PublicKey::ed25519(signer.pubkey().to_bytes());
    let state = SharedTopology::new(Topology::genesis());
    // Subscribe, then spawn: delivery is live-only.
    let cfg = MediatorConfig {
        mediator: mediator.to_string(),
        parties: state.clone(),
        confirmation_timeout_ms: 30_000,
        deadline_backstop_ms: 30_000,
        topology_key: Some(TopologyKey { domain: domain.clone(), key: key.clone() }),
        domain: domain.clone(),
        // K11: the topology key signs the mediator's verdicts.
        signers: SigningKey::from_bytes(signer.secret_bytes()).into(),
        limits: altcanton_sync::MediatorLimits::default(),
    };
    let inbox = handle.subscribe(mediator.to_string()).await;
    tokio::spawn(altcanton_sync::mediator::run(handle.clone(), cfg, inbox));
    // Issue #387: the sequencer authenticates each participant with its member key, a candidate
    // until its member transaction folds.
    let member_auth = MemberAuth::new(MemberAuthMode::On, domain.clone(), mediator, state.clone(),
        altcanton_sync::member_auth::Limits::default());
    let svc = SequencerService::with_member_auth(handle.clone(), member_auth.clone());
    let admin = TopologyAdminService { orderer: handle, sender: "synchronizer".to_string(),
        signers: signer.into(), domain, state };
    tokio::spawn(async move {
        Server::builder()
            .add_service(SequencerServer::new(svc))
            .add_service(SequencerAuthenticationServer::new(MemberAuthService::new(member_auth)))
            .add_service(TopologyAdminServer::new(admin))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    Ok((format!("http://{addr}"), key))
}

fn create_counter(owner: &PartyId, count: i64) -> Command {
    let entry = |key: &str, v: altcanton_model::Value| tx::FieldEntry { key: key.into(), value: Some(altcanton_proto::codec::value_to_proto(&v)) };
    Command {
        kind: Some(Kind::Create(CreateCommand {
            code_ref: Some(tx::CodeRef { module: "counter".into(), name: "Counter".into() }),
            arguments: Some(Arguments { fields: vec![
                entry("owner", altcanton_model::Value::Party(owner.0.clone())),
                entry("count", altcanton_model::Value::Int64(count)),
            ] }),
        })),
    }
}

/// `IncrementOther` on `on`: a nested `Increment` of `other`, so the command
/// reads both contracts.
fn increment_other(on: &str, other: &str) -> Command {
    Command {
        kind: Some(Kind::Exercise(ExerciseCommand {
            target: on.into(),
            choice: "IncrementOther".into(),
            argument: Some(Arguments { fields: vec![tx::FieldEntry { key: "other".into(),
                value: Some(altcanton_proto::codec::value_to_proto(&altcanton_model::Value::ContractId(other.into()))) }] }),
            code_ref: None,
            interface: None,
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
            interface: None,
        })),
    }
}

/// Every command acts as alice, `name::fingerprint` (K12).
async fn submit(client: &mut SubmissionClient<Channel>, alice: &PartyId, domain: Option<&str>, seed: u8,
    command: Command) -> Result<SubmitCommandsResponse, tonic::Status>
{
    client.submit_commands(SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: altcanton_participant::dedup::fresh_command_id(),
        domain: domain.map(String::from),
        act_as: vec![alice.0.clone()],
        seed: vec![seed; 32],
        commands: vec![command],
        user_id: String::new(),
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
    let mut r = store.inner.db.query(
        "SELECT VALUE contract_id FROM created WHERE domain = $d AND array::len(<-consumes) = 0")
        .bind(("d", domain.to_string())).await?;
    let ids: Vec<String> = r.take(0)?;
    Ok(ids.into_iter().next().ok_or(format!("no active counter on {domain}"))?)
}

#[tokio::main]
async fn main() -> Result<(), BoxError> {
    // The same subscriber as the binaries; the story stays on stdout.
    // The full stream goes to `.demo/log/demo-multidomain.log` (issue #363), at the repository
    // root whatever the working folder, and stderr carries WARN and above.
    let logging = altcanton_participant::logging::init(&altcanton_participant::logging::LogOptions::from_env()?,
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../.demo/log/demo-multidomain.log"))?;
    logging.report_drops("demo-multidomain");

    let (ordering, rpc_url) = args()?;
    let store_cfg = altcanton_store::StoreConfig {
        url: std::env::var("SURREAL_URL").unwrap_or_else(|_| "ws://127.0.0.1:8000".into()),
        namespace: std::env::var("SURREAL_NAMESPACE").unwrap_or_else(|_| "altcanton".into()),
        database: "alice".into(),
        username: "alice".into(),
        password: std::env::var("STORE_PASSWORD").unwrap_or_else(|_| "password".into()),
    };
    let store = ParticipantStore::connect(NODE, &store_cfg).await?;
    store.bootstrap().await?;

    // alice-node's member key: it co-signs its admission on each domain (piece 5-1) and signs
    // every request and response it sends there (piece 5-2). On the chain it is also the key
    // alice-node orders under, so the member transaction names the key the reader attributes by.
    let node_key = Keypair::new();
    let names = [("domain-a", "med-a"), ("domain-b", "med-b")];

    // **The two orderings differ in where deliveries come from and what orders**, so each arm
    // builds those two and hands them to `run_demo`, which is written once.
    match ordering {
        Ordering::Grpc => {
            println!("Two synchronizers: domain-a (mediator med-a) and domain-b (mediator med-b).");
            let mut domains = Vec::new();
            for (name, mediator) in names {
                let (admin, topology_key) = start_domain(name, mediator).await?;
                domains.push(Domain { name: DomainId::new(name)?, mediator, admin, topology_key,
                    genesis: Topology::genesis() });
            }
            let mut opened = Vec::new();
            for d in &domains {
                // Issue #387: as alice-node, with its member key on this domain.
                let mut c = client::MemberClient::connect(&d.admin, None, NODE.to_string(), d.name.clone(),
                    Arc::new(SigningKey::from_bytes(node_key.secret_bytes()))).await?;
                // Subscribe before anything submits: delivery is live-only.
                let stream: Deliveries = Box::pin(c.subscribe().await?
                    .map(|i| i.map(Delivery::from).map_err(BoxError::from)));
                opened.push((stream, c));
            }
            let topologies = Topologies::from_genesis(domains.iter().map(|d| (d.name.clone(), d.genesis.clone())));
            println!("Each domain starts with no members.");
            run_demo(store, &store_cfg, domains, opened, node_key, topologies).await
        }
        Ordering::Solana => {
            println!("Two counters on one validator at {rpc_url}: domain-a (mediator med-a) and");
            println!("domain-b (mediator med-b), each with its own relay key, relay and mediator.");
            // Issue #200: both domains start, and the node's key is funded, at once.
            let node = node_key.pubkey();
            let (a, b, ()) = tokio::try_join!(
                ChainDomain::start(&rpc_url, DomainId::new(names[0].0)?, names[0].1),
                ChainDomain::start(&rpc_url, DomainId::new(names[1].0)?, names[1].1),
                altcanton_sync::testing::fund(&rpc_url, &node))?;
            let chains = vec![a, b];
            for chain in &chains {
                println!("   {}: relay {}, counter {}", chain.domain, chain.relay_url,
                    altcanton_chain::solana::counter_address(&chain.relay_key));
            }
            let domains: Vec<Domain> = chains.iter().zip(names).map(|(c, (_, mediator))| Domain {
                name: c.domain.clone(), mediator, admin: c.relay_url.clone(),
                topology_key: c.topology_key.clone(), genesis: c.genesis() }).collect();
            // Each reader reads its members off the topology the apply worker folds, so the
            // topologies are built here and handed on.
            let topologies = Topologies::from_genesis(domains.iter().map(|d| (d.name.clone(), d.genesis.clone())));
            let mut opened = Vec::new();
            for (d, chain) in domains.iter().zip(&chains) {
                let config = chain.config(node_key.insecure_clone());
                let members = topologies.members(&d.name);
                let orderer = config.orderer(NODE, &members)?;
                // The store is fresh every run, so the reader starts from genesis (T9).
                let stream = reader::read(config.reader(NODE, d.name.as_str(), &members), Start::Genesis).await?;
                let stream: Deliveries = Box::pin(stream.map(|i| i.map_err(BoxError::from)));
                opened.push((stream, orderer));
            }
            println!("Each domain starts with its mediator as its only member, admitted at genesis (T6).");
            // **The demo never returns on its own**: it ends on Ctrl-C or `pkill`. Waiting for
            // either here lets `chains` drop, which removes each relay's batch directory.
            let result = tokio::select! {
                result = run_demo(store, &store_cfg, domains, opened, node_key, topologies) => result,
                stopped = stop_signal() => stopped,
            };
            drop(chains);
            result
        }
    }
}

/// SIGINT or SIGTERM, whichever arrives first: Ctrl-C, or the `pkill` CLAUDE.md stops the demo with.
async fn stop_signal() -> Result<(), BoxError> {
    use tokio::signal::unix::{signal, SignalKind};
    let mut term = signal(SignalKind::terminate())?;
    tokio::select! {
        r = tokio::signal::ctrl_c() => r?,
        _ = term.recv() => {}
    }
    Ok(())
}

/// The apply worker, the submission service and the scenario: everything that is the same on
/// either ordering.
async fn run_demo<O>(store: ParticipantStore, store_cfg: &altcanton_store::StoreConfig,
    domains: Vec<Domain>, opened: Vec<(Deliveries, O)>,
    node_key: Keypair, topologies: Topologies) -> Result<(), BoxError>
where
    O: Orderer + Clone + Send + Sync + 'static,
{
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let signer = Arc::new(SigningKey::from_bytes(node_key.secret_bytes()));
    let mut streams = Vec::new();
    let mut routes = BTreeMap::new();
    let mut submit_routes = BTreeMap::new();
    let mut admin_routes = BTreeMap::new();
    for (d, (stream, orderer)) in domains.iter().zip(opened) {
        streams.push((d.name.clone(), stream));
        routes.insert(d.name.clone(), Route { mediator: d.mediator.to_string(), orderer: orderer.clone(),
            topology_key: d.topology_key.clone(), signer: signer.clone() });
        admin_routes.insert(d.name.clone(), (orderer.clone(), signer.clone()));
        submit_routes.insert(d.name.clone(), SubmitRoute {
            orderer, mediator: d.mediator.to_string(), signer: signer.clone() });
    }
    // Issue #315: the node's own party management, ordering on each domain itself.
    let party_admin = altcanton_participant::admin::PartyAdmin::new(NODE.to_string(), admin_routes, topologies.clone());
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
    println!("Order {NODE} as a member of both domains and its vetting of the counter, through each");
    println!("domain's admin call, co-signed by {NODE}'s own key, its consent to each. Then {NODE}");
    println!("allocates alice on each domain itself, through its own party management (issue #315).");
    // K12: alice's id names the key of the node that creates her.
    let alice = PartyId::with_fingerprint("alice", &altcanton_model::PublicKey::ed25519(node_key.pubkey().to_bytes()));
    // Piece 5: one key per participant process, registered on every domain (K2).
    for d in &domains {
        let member = Mapping::Member { id: NODE.to_string(), key: Some(altcanton_model::PublicKey::ed25519(node_key.pubkey().to_bytes())) };
        // Code identity C5: the node creates only under a build it vetted on the domain. The
        // demo vets the committed fixture without rebuilding it, so it names a stand-in source;
        // `altcanton-topology ... vet <participant> counter <bundle>` vets from a real one.
        let vetting = Mapping::VettedPackage { participant: NODE.to_string(), module: "counter".into(),
            package: altcanton_model::PackageId::of_bytes(&std::fs::read(COUNTER_WASM)?),
            version: altcanton_execution::testing::fixture_version("counter"),
            source: altcanton_execution::testing::fixture_source("counter") };
        for mapping in [member, vetting] {
            let (seq, serial) = order_remote(&d.admin, None, None, Op::Replace, &mapping, &[&node_key]).await?;
            println!("   {}: {} at sequence {seq}, serial {serial}", d.name, describe(&mapping));
        }
        // The admin call returns once the mediator has folded it; the node folds on its own, and
        // orders under its admission only once it has: on the chain its reader attributes an
        // order by the members as of its sequence.
        while !topologies.read()[&d.name].members(LATEST).contains_key(NODE) {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        // The call answers once the node has folded the hosting it ordered.
        let allocated = party_admin.allocate_party("alice", d.name.as_str()).await
            .map_err(|e| format!("allocating alice on {}: {e:?}", d.name))?;
        println!("   {}: {NODE} allocated {} at sequence {}", d.name, allocated.party.0, allocated.sequence);
    }
    println!("{NODE} hosts alice on both, and applies both through one worker.\n");

    println!("1. Create a counter on domain-a. A create has no inputs, so it names its domain.");
    println!("   {}", outcome(&submit(&mut client, &alice, Some("domain-a"), 1, create_counter(&alice, 0)).await?));
    println!("2. Create a counter on domain-b. Each domain numbers from 0.");
    println!("   {}", outcome(&submit(&mut client, &alice, Some("domain-b"), 2, create_counter(&alice, 10)).await?));

    let on_a = counter_on(&reader, "domain-a").await?;
    let on_b = counter_on(&reader, "domain-b").await?;
    println!("3. Increment domain-a's counter, naming no domain. It routes to domain-a, where its input sits.");
    println!("   {}", outcome(&submit(&mut client, &alice, None, 3, increment(&on_a)).await?));

    let moving = counter_on(&reader, "domain-a").await?;
    println!("4. Reassign domain-a's counter to domain-b by hand: an unassignment ordered on domain-a,");
    println!("   then an assignment ordered on domain-b.");
    let r = client.reassign(ReassignRequest { submitter: alice.0.clone(),
        contract_id: moving.clone(), target: "domain-b".into(), seed: vec![6; 32], user_id: String::new() }).await?.into_inner();
    println!("   unassign: {}", half(&r.unassign));
    println!("   assign:   {} ({} attempt(s))", half(&r.assign), r.assign_attempts);
    println!("5. Increment the reassigned counter, naming no domain. It now sits on domain-b,");
    println!("   so it routes there.");
    println!("   {}", outcome(&submit(&mut client, &alice, None, 5, increment(&moving)).await?));

    println!("6. A create naming no domain. This node orders on two, and both host alice at");
    println!("   priority 0, so the router picks by domain id: domain-a.");
    println!("   {}", outcome(&submit(&mut client, &alice, None, 6, create_counter(&alice, 20)).await?));
    let fresh = counter_on(&reader, "domain-a").await?;
    println!("7. One command whose inputs sit on both domains: increment domain-a's new counter,");
    println!("   which increments domain-b's first counter inside it. The router moves domain-b's");
    println!("   counter to domain-a first, as its own reassignment, then orders the command on");
    println!("   domain-a. The move is a separate, earlier commit; only the command is atomic.");
    println!("   {}", outcome(&submit(&mut client, &alice, None, 7, increment_other(&fresh, &on_b)).await?));

    println!("\nEach domain keeps its own watermark:");
    for d in &domains {
        println!("   {}: applied through sequence {}", d.name, reader.applied_seq(&d.name).await?);
    }
    println!("\nThe SurrealDB Explorer window draws the store: {}, database {}/alice.",
        store_cfg.url, store_cfg.namespace);
    println!("`just explorer alice` reopens it, and `just demo-stop` stops everything.");
    apply.await??;
    Ok(())
}
