//! The ticket purchase demo: the `ticket` package's model on three participants, one per party,
//! each with its own database.
//!
//! 1. Start the server and its databases: `just surreal`
//! 2. Run this demo: `cargo run -p altcanton-participant --example demo_tickets`
//!    (or `just demo-tickets-up` for both steps at once, which also opens SurrealDB Explorer on
//!    each participant's database)
//!
//! ScroogeBank is hosted on `bank`, TicketWizard on `organizer` and Alice on `buyer`. The demo plays
//! three purchases, as canton-event-graph-demo's own demo does, each one the model's three
//! transactions, every one submitted through its party's own participant:
//!
//! 1. ScroogeBank issues Alice cash (`Cash`), through `bank`;
//! 2. TicketWizard offers Alice a ticket at the same price (`TicketOffer`), through `organizer`;
//! 3. Alice accepts, paying with the cash (`Accept`), through `buyer`. In one transaction the cash
//!    passes to TicketWizard and a `TicketAgreement` both sign is created.
//!
//! Each database then holds its own participant's projection of the same ledger. `buyer` and
//! `organizer` see every purchase whole. `bank` sees only what touches its cash: it is no stakeholder
//! of the offer, so it never sees `Accept`, only the fetch of its cash and the `Transfer` that
//! archives it through its `self_id`.
//!
//! gRPC only, and in one process, as `demo_multihost` runs: the sequencer and its mediator, three
//! apply loops and three submission services talk over real gRPC on localhost.
//!
//! Override the connection with env vars: SURREAL_URL, SURREAL_NAMESPACE, STORE_PASSWORD. Each
//! participant signs in as its own database's user, `bank`, `organizer` or `buyer`.

use altcanton_contract::{create_args, exercise_args, Int, Template as _};
use altcanton_model::topology::{Mapping, Op};
use altcanton_model::{DomainId, PartyId, Topology};
use altcanton_participant::client;
use altcanton_participant::run;
use altcanton_participant::submission::SubmissionService;
use altcanton_participant::topology::{Topologies, LATEST};
use altcanton_proto::participant::submission_client::SubmissionClient;
use altcanton_proto::participant::submission_server::SubmissionServer;
use altcanton_proto::participant::{command::Kind, Arguments, Command, CreateCommand, ExerciseCommand,
    Outcome, SubmitCommandsRequest, SubmitCommandsResponse};
use altcanton_proto::transaction as tx;
use altcanton_proto::{codec, SequencerServer};
use altcanton_store::StoreConfig;
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::topology::{describe as topology_line, order_remote};
use altcanton_sync::{SequencerHandle, SequencerService, SharedTopology, TopologyAdminService, TopologyKey};
use altcanton_proto::topology_proto::topology_admin_server::TopologyAdminServer;
use altcanton_validation::topology::SigningKey;
use altcanton_view::ParticipantStore;
use solana_keypair::Keypair;
use solana_signer::Signer as _;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use ticket_lib::{Accept, Cash, Decimal, TicketOffer};
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::{Channel, Server};
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::EnvFilter;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

const MEDIATOR: &str = "mediator";
/// Each participant, with a database of its own name, and the party it hosts.
const NODES: [(&str, &str); 3] = [("bank", "ScroogeBank"), ("organizer", "TicketWizard"), ("buyer", "Alice")];
/// The purchases' prices, as canton-event-graph-demo's demo plays them: 10, then 5 more each time.
const PRICES: [i64; 3] = [10, 15, 20];

/// The explorer's "Ticket purchase demo query", in alt-canton's shapes: a created record names its
/// template by `template_name` where the syncer writes `template.entity_name`. `just explorer`
/// saves this query in each demo window, as "Ticket purchase demo query (alt-canton)".
const TICKET_QUERY: &str = "SELECT offset, \
    array::first(->consequence->created[WHERE template_name = 'TicketAgreement'].create_arguments.owner) AS buyer, \
    array::first(->target->created.create_arguments.price) AS price \
    FROM exercised WHERE choice_name = 'Accept' ORDER BY offset";

fn wasm_path() -> String {
    format!("{}/../altcanton-execution/tests/fixtures/ticket.wasm", env!("CARGO_MANIFEST_DIR"))
}

/// The sequencer and its mediator, starting from an empty topology, with the admin call beside
/// them. Returns the address and the topology key's public half.
async fn start_sequencer() -> Result<(String, altcanton_model::PublicKey), BoxError> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let handle = SequencerHandle::spawn(1024);
    let signer = Arc::new(Keypair::new());
    let key = altcanton_model::PublicKey::ed25519(signer.pubkey().to_bytes());
    let state = SharedTopology::new(Topology::genesis());
    let cfg = MediatorConfig {
        mediator: MEDIATOR.to_string(),
        parties: state.clone(),
        confirmation_timeout_ms: 30_000,
        deadline_backstop_ms: 30_000,
        topology_key: Some(TopologyKey { domain: DomainId::default_domain(), key: key.clone() }),
        domain: DomainId::default_domain(),
        signer: SigningKey::from_bytes(signer.secret_bytes()),
        limits: altcanton_sync::MediatorLimits::default(),
    };
    // Subscribe, then spawn: delivery is live-only.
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

/// The three members, their vettings of the `ticket` build, and each party on its own
/// participant, each co-signed by the member it names (K7). Waits until every node has folded every
/// hosting, and returns each party's id, `name::fingerprint` under its host's key (K12), by node.
async fn order_topology(url: &str, members: &BTreeMap<&str, Arc<Keypair>>, nodes: &[&Topologies])
    -> Result<BTreeMap<&'static str, PartyId>, BoxError>
{
    println!("topology: three members, each vetting the ticket package, and one party on each.");
    let package = altcanton_model::PackageId::of_bytes(&std::fs::read(wasm_path())?);
    // The demo vets the committed fixture without rebuilding it, so it names a stand-in source
    // (the overflow guarantee design's O2).
    let source = altcanton_execution::testing::fixture_source(Cash::MODULE);
    let mut parties = BTreeMap::new();
    for (node, name) in NODES {
        let key = members[node].as_ref();
        let party = PartyId::with_fingerprint(name, &altcanton_model::PublicKey::ed25519(key.pubkey().to_bytes()));
        for m in [
            Mapping::Member { id: node.to_string(), key: Some(altcanton_model::PublicKey::ed25519(key.pubkey().to_bytes())) },
            Mapping::VettedPackage { participant: node.to_string(), module: Cash::MODULE.to_string(), package,
                version: altcanton_execution::testing::fixture_version(Cash::MODULE), source },
            Mapping::single_host(party.clone(), node),
        ] {
            let (seq, _) = order_remote(url, Op::Replace, &m, &[key]).await?;
            println!("  {} at sequence {seq}", topology_line(&m));
        }
        parties.insert(node, party);
    }
    println!();
    for node in nodes {
        for party in parties.values() {
            while node.hosts_of(&DomainId::default_domain(), party, LATEST).is_none() {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
    }
    Ok(parties)
}

/// One participant: its store, its apply loop and its submission service. Returns the store and
/// a client of the service.
async fn start_node(node: &str, addr: &str, store_cfg: &StoreConfig, topology_key: altcanton_model::PublicKey,
    signer: Arc<SigningKey>, components: Vec<(String, PathBuf)>)
    -> Result<(ParticipantStore, SubmissionClient<Channel>, Topologies), BoxError>
{
    let store = ParticipantStore::connect(node, store_cfg).await?;
    store.bootstrap().await?;
    println!("{node}'s store: {}, database {}/{}", store_cfg.url, store_cfg.namespace, store_cfg.database);
    let mut sequencer = client::connect(addr.to_string()).await?;
    // Subscribe before anything is ordered, since delivery is live-only.
    let stream = run::subscribe(&mut sequencer, node).await?;
    let t = Topologies::from_genesis([(DomainId::default_domain(), Topology::genesis())]);
    let (outcomes, _) = tokio::sync::broadcast::channel(run::QUEUE);
    let reported = outcomes.subscribe();
    tokio::spawn(run::apply_stream(vec![(DomainId::default_domain(), stream)],
        ParticipantStore::connect(node, store_cfg).await?, node.to_string(),
        run::default_route(MEDIATOR.to_string(), sequencer.clone(), topology_key, signer.clone()),
        components.clone(), outcomes, altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT, t.clone()));

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let svc_addr = listener.local_addr()?;
    let svc = SubmissionService::new(node.to_string(),
        altcanton_participant::submission::one_route(DomainId::default_domain(), MEDIATOR.to_string(),
            sequencer, signer),
        store.inner.clone(), components, reported, t.clone());
    tokio::spawn(Server::builder().add_service(SubmissionServer::new(svc))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    let client = SubmissionClient::connect(format!("http://{svc_addr}")).await?;
    Ok((store, client, t))
}

async fn submit(client: &mut SubmissionClient<Channel>, act_as: &PartyId, command: Command)
    -> Result<SubmitCommandsResponse, BoxError>
{
    let resp = client.submit_commands(SubmitCommandsRequest {
        command_id: altcanton_participant::dedup::fresh_command_id(),
        domain: None,
        act_as: vec![act_as.0.clone()],
        seed: rand_seed(),
        commands: vec![command],
    }).await?.into_inner();
    if resp.outcome != Outcome::Applied as i32 {
        return Err(format!("{}'s command was not applied: {}", act_as.name(), resp.reason).into());
    }
    Ok(resp)
}

/// A fresh seed per command, so two purchases at one price still create distinct contracts.
fn rand_seed() -> Vec<u8> {
    altcanton_participant::dedup::fresh_command_id().into_bytes().into_iter().cycle().take(32).collect()
}

fn create<T: altcanton_contract::Template>(tpl: &T) -> Command {
    create_args(tpl, |module, name, fields| Command { kind: Some(Kind::Create(CreateCommand {
        code_ref: Some(tx::CodeRef { module: module.into(), name: name.into() }),
        arguments: Some(Arguments { fields: codec::args_to_proto(&altcanton_model::FieldMap::from_guest(fields).expect("a guest type writes valid values")) }),
    })) })
}

/// Wait until `store` has applied through `target`.
async fn wait_for(store: &ParticipantStore, name: &str, target: i64) -> Result<(), BoxError> {
    for _ in 0..100 {
        if store.applied_seq(&DomainId::default_domain()).await? >= target {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err(format!("{name} stopped at seq {} instead of {target}; see the log for why",
        store.applied_seq(&DomainId::default_domain()).await?).into())
}

/// The one active contract of a template in `store` whose `field` names `party`. The response to
/// a submission carries only the outcome, so the demo reads the id from the buyer's own graph,
/// as a client reads its active contracts.
async fn active_for(store: &ParticipantStore, template: &str, field: &str, party: &PartyId)
    -> Result<String, BoxError>
{
    let mut r = store.inner.db.query(format!(
        "SELECT VALUE contract_id FROM created WHERE template_name = $t \
         AND create_arguments.{field} = $p AND array::len(<-consumes) = 0"))
        .bind(("t", template.to_string())).bind(("p", party.0.clone())).await?;
    let ids: Vec<String> = r.take(0)?;
    match ids.as_slice() {
        [one] => Ok(one.clone()),
        other => Err(format!("expected one active {template} for {}, found {}", party.name(), other.len()).into()),
    }
}

#[tokio::main]
async fn main() -> Result<(), BoxError> {
    // The same subscriber as the binaries: JSON events on stderr, the story on stdout.
    let filter = EnvFilter::builder().with_default_directive(LevelFilter::INFO.into()).from_env_lossy();
    let filter = match std::env::var("RUST_LOG") {
        Ok(directives) if !directives.trim().is_empty() => filter,
        _ => filter.add_directive("surrealdb=warn".parse().expect("a literal directive")),
    };
    tracing_subscriber::fmt().json().with_current_span(true).with_span_list(true)
        .with_writer(std::io::stderr).with_env_filter(filter).init();

    let url = std::env::var("SURREAL_URL").unwrap_or_else(|_| "ws://127.0.0.1:8000".into());
    let namespace = std::env::var("SURREAL_NAMESPACE").unwrap_or_else(|_| "altcanton".into());
    let pass = std::env::var("STORE_PASSWORD").unwrap_or_else(|_| "password".into());
    let store_cfg = |db: &str| StoreConfig { url: url.clone(), namespace: namespace.clone(),
        database: db.to_string(), username: db.to_string(), password: pass.clone() };

    let (addr, topology_key) = start_sequencer().await?;
    println!("sequencer: {addr}");
    let members: BTreeMap<&str, Arc<Keypair>> = NODES.iter().map(|(n, _)| (*n, Arc::new(Keypair::new()))).collect();
    let components = vec![(Cash::MODULE.to_string(), PathBuf::from(wasm_path()))];

    let mut stores = BTreeMap::new();
    let mut clients = BTreeMap::new();
    let mut topologies = Vec::new();
    for (node, _) in NODES {
        let signer = Arc::new(SigningKey::from_bytes(members[node].secret_bytes()));
        let (store, client, t) = start_node(node, &addr, &store_cfg(node), topology_key.clone(), signer,
            components.clone()).await?;
        stores.insert(node, store);
        clients.insert(node, client);
        topologies.push(t);
    }
    println!();
    let parties = order_topology(&addr, &members, &topologies.iter().collect::<Vec<_>>()).await?;
    let (bank, wizard, alice) = (&parties["bank"], &parties["organizer"], &parties["buyer"]);

    for (i, price) in PRICES.into_iter().enumerate() {
        let amount = Decimal::from_int(Int::new(price));
        println!("ticket {} of {}, price {amount}", i + 1, PRICES.len());

        let issued = submit(clients.get_mut("bank").expect("a node"), bank,
            create(&Cash { issuer: bank.0.as_str().into(), owner: alice.0.as_str().into(), amount })).await?;
        println!("  seq {:<3} ScroogeBank issues Alice {amount} in cash, through bank", issued.sequence);

        let offered = submit(clients.get_mut("organizer").expect("a node"), wizard,
            create(&TicketOffer { organizer: wizard.0.as_str().into(), buyer: alice.0.as_str().into(), price: amount })).await?;
        println!("  seq {:<3} TicketWizard offers Alice a ticket at {amount}, through organizer", offered.sequence);

        // Alice observes both contracts, so her own participant holds them once it has applied
        // both verdicts.
        let buyer = &stores["buyer"];
        wait_for(buyer, "buyer", issued.verdict_sequence.max(offered.verdict_sequence) as i64).await?;
        let cash = active_for(buyer, Cash::NAME, "owner", alice).await?;
        let offer = active_for(buyer, TicketOffer::NAME, "buyer", alice).await?;
        let accept = exercise_args(&Accept { cash_id: altcanton_contract::ContractId::new(cash) },
            |module, name, choice, fields| Command { kind: Some(Kind::Exercise(ExerciseCommand {
                target: offer.clone(),
                choice: choice.into(),
                argument: Some(Arguments { fields: codec::args_to_proto(&altcanton_model::FieldMap::from_guest(fields).expect("a guest type writes valid values")) }),
                code_ref: Some(tx::CodeRef { module: module.into(), name: name.into() }),
            })) });
        let accepted = submit(clients.get_mut("buyer").expect("a node"), alice, accept).await?;
        println!("  seq {:<3} Alice accepts, through buyer: the cash passes to TicketWizard and a \
                  ticket both sign is created\n", accepted.sequence);
        for (node, store) in &stores {
            wait_for(store, node, accepted.verdict_sequence as i64).await?;
        }
    }

    // Each participant's projection, read rather than assumed.
    println!("Each participant's projection, by the explorer's ticket query:");
    for (node, _) in NODES {
        let mut r = stores[node].inner.db.query(TICKET_QUERY).await?;
        let rows: Vec<serde_json::Value> = r.take(0)?;
        let held: usize = {
            let mut r = stores[node].inner.db.query("SELECT VALUE count() FROM created GROUP ALL").await?;
            let n: Option<usize> = r.take(0)?;
            n.unwrap_or(0)
        };
        println!("  {node}: {held} contracts created, {} purchases seen", rows.len());
        for row in &rows {
            let buyer = row["buyer"].as_str().map(|p| PartyId(p.to_string()));
            let price = row["price"].as_str().map_or_else(|| row["price"].to_string(), str::to_owned);
            println!("    offset {:<3} {} paid {price}", row["offset"], buyer.as_ref().map_or("?", |p| p.name()));
        }
    }
    for (node, n) in [("bank", 0), ("organizer", PRICES.len()), ("buyer", PRICES.len())] {
        let mut r = stores[node].inner.db.query(TICKET_QUERY).await?;
        let rows: Vec<serde_json::Value> = r.take(0)?;
        if rows.len() != n {
            return Err(format!("{node} sees {} purchases, and this demo expects {n}", rows.len()).into());
        }
    }
    println!("\nbank sees no purchase: it is no stakeholder of an offer, so it sees only the fetch of");
    println!("its cash and the Transfer that archives it. `just explorer bank`, `organizer` or `buyer` opens a store's graph.");
    println!("`just demo-stop` stops everything.");
    loop {
        tokio::time::sleep(Duration::from_secs(3600)).await;
    }
}
