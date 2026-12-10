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
//! Then a fourth ticket, bought under explicit disclosure (#316): TicketWizard publishes
//! `TicketRules`, standing terms nobody observes, so `buyer`'s participant never stores them.
//! TicketWizard reads the rules' blob from its own active contracts and hands it to Alice
//! off-ledger, and Alice buys a ticket on her own with `Purchase`, the blob attached to her
//! command. Her participant uses a contract it does not hold; `organizer`, the rules' signatory's
//! host, confirms it.
//!
//! Every id the demo needs comes back through the read API (#260): the cash and the offer from
//! the transactions their creators submitted and waited for, the buyer's view of them from its own
//! participant's active contracts, and the ticket from `Accept`'s exercise result.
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

use altcanton_contract::{Int, Template as _};
use altcanton_model::topology::{Mapping, Op};
use altcanton_model::{DomainId, PartyId, Topology};
use altcanton_participant::client;
use altcanton_participant::ledger_api::LedgerApi;
use altcanton_participant::ledger_client::{self as lc, ledger_effects_for, template_for};
use altcanton_participant::run;
use altcanton_participant::submission::SubmissionService;
use altcanton_participant::topology::{Topologies, LATEST};
use altcanton_proto::participant::submission_client::SubmissionClient;
use altcanton_proto::participant::submission_server::SubmissionServer;
use altcanton_proto::ledger::{self as pb, state_service_client::StateServiceClient,
    state_service_server::StateServiceServer, update_service_client::UpdateServiceClient,
    update_service_server::UpdateServiceServer};
use altcanton_proto::participant::{Command, Outcome, SubmitAndWaitForTransactionRequest, SubmitCommandsRequest,
    SubmitCommandsResponse};
use altcanton_proto::SequencerServer;
use altcanton_store::StoreConfig;
use altcanton_sync::config::MediatorConfig;
use altcanton_participant::admin::PartyAdmin;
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
use ticket_lib::{Accept, Cash, Decimal, Purchase, TicketAgreement, TicketOffer, TicketRules};
use tokio_stream::StreamExt as _;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::{Channel, Server};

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
        signers: SigningKey::from_bytes(signer.secret_bytes()).into(),
        limits: altcanton_sync::MediatorLimits::default(),
    };
    // Subscribe, then spawn: delivery is live-only.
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

/// The three members and their vettings of the `ticket` build through the synchronizer's admin
/// call, each co-signed by the member it names (K7); then each participant allocates its own party
/// through its party management (issue #315). Waits until every node has folded every hosting, and
/// returns each party's id, `name::fingerprint` under its host's key (K12), by node.
async fn order_topology(url: &str, members: &BTreeMap<&str, Arc<Keypair>>, nodes: &[&Topologies])
    -> Result<BTreeMap<&'static str, PartyId>, BoxError>
{
    println!("topology: three members, each vetting the ticket package, and one party on each.");
    let package = altcanton_model::PackageId::of_bytes(&std::fs::read(wasm_path())?);
    // The demo vets the committed fixture without rebuilding it, so it names a stand-in source
    // (the overflow guarantee design's O2).
    let source = altcanton_execution::testing::fixture_source(Cash::MODULE);
    let mut parties = BTreeMap::new();
    for (node, _) in NODES {
        let key = members[node].as_ref();
        for m in [
            Mapping::Member { id: node.to_string(), key: Some(altcanton_model::PublicKey::ed25519(key.pubkey().to_bytes())) },
            Mapping::VettedPackage { participant: node.to_string(), module: Cash::MODULE.to_string(), package,
                version: altcanton_execution::testing::fixture_version(Cash::MODULE), source },
        ] {
            let (seq, _) = order_remote(url, None, None, Op::Replace, &m, &[key]).await?;
            println!("  {} at sequence {seq}", topology_line(&m));
        }
    }
    // Issue #315: no synchronizer call. Each participant signs its party's hosting with its own
    // member key and orders it, and the call answers once that participant has folded it.
    for ((node, name), topologies) in NODES.iter().zip(nodes) {
        let admin = PartyAdmin::new(node.to_string(), BTreeMap::from([(DomainId::default_domain(),
            (altcanton_participant::client::connect(url.to_string()).await?,
             Arc::new(SigningKey::from_bytes(members[node].secret_bytes()))))]), (*topologies).clone());
        let allocated = admin.allocate_party(name, "").await.map_err(|e| format!("{node} allocating {name}: {e:?}"))?;
        println!("  {node} allocates {} at sequence {}", allocated.party.0, allocated.sequence);
        parties.insert(*node, allocated.party);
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

/// A participant's clients: its submission service and its read API, on one port.
#[derive(Clone)]
struct Api {
    submit: SubmissionClient<Channel>,
    state: StateServiceClient<Channel>,
    updates: UpdateServiceClient<Channel>,
}

/// One participant: its store, its apply loop, its submission service and its read API. Returns
/// the store and the clients.
async fn start_node(node: &str, addr: &str, store_cfg: &StoreConfig, topology_key: altcanton_model::PublicKey,
    signer: Arc<SigningKey>, components: Vec<(String, PathBuf)>)
    -> Result<(ParticipantStore, Api, Topologies), BoxError>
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
    let api = Arc::new(LedgerApi::new(ParticipantStore::connect(node, store_cfg).await?, outcomes.subscribe()));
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
        .add_service(StateServiceServer::from_arc(api.clone()))
        .add_service(UpdateServiceServer::from_arc(api))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    let channel = Channel::from_shared(format!("http://{svc_addr}"))?.connect().await?;
    let api = Api { submit: SubmissionClient::new(channel.clone()), state: StateServiceClient::new(channel.clone()),
        updates: UpdateServiceClient::new(channel) };
    Ok((store, api, t))
}

/// Submits `command` as `act_as` and waits for the transaction it applied, under
/// `LEDGER_EFFECTS`, so an exercise comes back with its result.
async fn submit(api: &mut Api, act_as: &PartyId, command: Command)
    -> Result<(SubmitCommandsResponse, pb::Transaction), BoxError>
{
    submit_disclosed(api, act_as, command, vec![]).await
}

/// [`submit`], with explicitly disclosed contracts attached (#316).
async fn submit_disclosed(api: &mut Api, act_as: &PartyId, command: Command,
    disclosed: Vec<altcanton_proto::participant::DisclosedContract>)
    -> Result<(SubmitCommandsResponse, pb::Transaction), BoxError>
{
    let resp = api.submit.submit_and_wait_for_transaction(SubmitAndWaitForTransactionRequest {
        commands: Some(SubmitCommandsRequest { disclosed_contracts: disclosed,
            command_id: altcanton_participant::dedup::fresh_command_id(),
            domain: None,
            act_as: vec![act_as.0.clone()],
            seed: rand_seed(),
            commands: vec![command],
            user_id: String::new(),
        }),
        transaction_format: Some(ledger_effects_for([act_as.0.as_str()])),
    }).await?.into_inner();
    let result = resp.result.ok_or("no submission result")?;
    if result.outcome != Outcome::Applied as i32 {
        return Err(format!("{}'s command was not applied: {}", act_as.name(), result.reason).into());
    }
    Ok((result, resp.transaction.ok_or("an applied command came back without its transaction")?))
}

/// The first characters of a contract id, enough to tell two apart on screen.
fn short(id: &str) -> &str { &id[..id.len().min(12)] }

/// A fresh seed per command, so two purchases at one price still create distinct contracts.
fn rand_seed() -> Vec<u8> {
    altcanton_participant::dedup::fresh_command_id().into_bytes().into_iter().cycle().take(32).collect()
}

/// Waits until `name`'s participant has applied `update_id`: an update id names one transaction
/// on every participant that holds it, so another participant's id finds this one's copy.
async fn wait_for(api: &mut Api, name: &str, update_id: &str) -> Result<(), BoxError> {
    let any = pb::UpdateFormat { include_transactions: Some(pb::TransactionFormat {
        event_format: Some(pb::EventFormat { filters_by_party: Default::default(),
            filters_for_any_party: Some(pb::Filters::default()), verbose: false }),
        transaction_shape: pb::TransactionShape::LedgerEffects as i32 }), include_reassignments: None };
    for _ in 0..100 {
        match api.updates.get_update_by_id(pb::GetUpdateByIdRequest { update_id: update_id.to_string(),
            update_format: Some(any.clone()) }).await
        {
            Ok(_) => return Ok(()),
            Err(s) if s.code() == tonic::Code::NotFound => tokio::time::sleep(Duration::from_millis(100)).await,
            Err(s) => return Err(s.into()),
        }
    }
    Err(format!("{name} never applied {update_id}; see the log for why").into())
}

/// `party`'s participant's active contracts of template `T`, read with their blobs when `blobs`.
async fn active_of<T: altcanton_contract::Template>(api: &mut Api, party: &PartyId, blobs: bool)
    -> Result<Vec<pb::ActiveContract>, BoxError>
{
    let end = api.state.get_ledger_end(pb::GetLedgerEndRequest {}).await?.into_inner().offset;
    let format = template_for::<T>([party.0.as_str()]);
    let mut s = api.state.get_active_contracts(pb::GetActiveContractsRequest { active_at_offset: end,
        event_format: Some(if blobs { lc::with_blobs(format) } else { format }),
        include_incomplete_reassignments: false }).await?.into_inner();
    let mut out = Vec::new();
    while let Some(m) = s.next().await {
        if let Some(pb::get_active_contracts_response::ContractEntry::ActiveContract(c)) = m?.contract_entry {
            out.push(c);
        }
    }
    Ok(out)
}

/// Whether `party`'s participant lists `id` among its active contracts of template `T`.
async fn is_active<T: altcanton_contract::Template>(api: &mut Api, party: &PartyId, id: &altcanton_contract::ContractId<T>)
    -> Result<bool, BoxError>
{
    let end = api.state.get_ledger_end(pb::GetLedgerEndRequest {}).await?.into_inner().offset;
    let mut s = api.state.get_active_contracts(pb::GetActiveContractsRequest { active_at_offset: end,
        event_format: Some(template_for::<T>([party.0.as_str()])), include_incomplete_reassignments: false })
        .await?.into_inner();
    while let Some(m) = s.next().await {
        let Some(pb::get_active_contracts_response::ContractEntry::ActiveContract(c)) = m?.contract_entry else { continue };
        if c.created_event.is_some_and(|e| e.contract_id == id.as_str()) { return Ok(true); }
    }
    Ok(false)
}

/// The `Accept` exercises `api`'s participant shows any of its parties, with each one's result.
async fn purchases(api: &mut Api) -> Result<Vec<(i64, altcanton_contract::ContractId<TicketAgreement>)>, BoxError> {
    exercises(api, "Accept").await
}

/// The exercises of `choice` `api`'s participant shows any of its parties, with each one's result.
async fn exercises(api: &mut Api, choice: &str)
    -> Result<Vec<(i64, altcanton_contract::ContractId<TicketAgreement>)>, BoxError>
{
    let end = api.state.get_ledger_end(pb::GetLedgerEndRequest {}).await?.into_inner().offset;
    let any = pb::UpdateFormat { include_transactions: Some(pb::TransactionFormat {
        event_format: Some(pb::EventFormat { filters_by_party: Default::default(),
            filters_for_any_party: Some(pb::Filters::default()), verbose: false }),
        transaction_shape: pb::TransactionShape::LedgerEffects as i32 }), include_reassignments: None };
    let mut s = api.updates.get_updates(pb::GetUpdatesRequest { begin_exclusive: 0, end_inclusive: Some(end),
        update_format: Some(any) }).await?.into_inner();
    let mut out = Vec::new();
    while let Some(m) = s.next().await {
        let Some(pb::get_updates_response::Update::Transaction(t)) = m?.update else { continue };
        for id in lc::exercise_results::<altcanton_contract::ContractId<TicketAgreement>>(&t, choice)? {
            out.push((t.offset, id));
        }
    }
    Ok(out)
}

/// The price of the ticket Alice buys under the disclosed rules.
const RULES_PRICE: i64 = 25;

/// #316: a fourth ticket, bought under rules `buyer`'s participant has never stored. TicketWizard
/// publishes the rules, reads their blob from its own active contracts, and hands it to Alice, who
/// attaches it to her `Purchase`. Checks that `buyer` holds no copy of the rules before or after,
/// and that `bank`, which sees the payment's cash, sees no `Purchase`.
async fn disclosed_purchase(apis: &mut BTreeMap<&str, Api>, bank: &PartyId, wizard: &PartyId, alice: &PartyId)
    -> Result<(), BoxError>
{
    let amount = Decimal::from_int(Int::new(RULES_PRICE));
    println!("ticket 4, price {amount}, bought under rules Alice's participant does not hold (#316)");
    let (published, t) = submit(apis.get_mut("organizer").expect("a node"), wizard,
        lc::create_command(&TicketRules { organizer: wizard.0.as_str().into(), bank: bank.0.as_str().into(),
            price: amount })).await?;
    let rules = lc::created::<TicketRules>(&t)?.pop().ok_or("no TicketRules created")?.0;
    println!("  {} TicketWizard publishes TicketRules at {amount}, through organizer; it names no observer",
        published.update_id);
    let (issued, t) = submit(apis.get_mut("bank").expect("a node"), bank,
        lc::create_command(&Cash { issuer: bank.0.as_str().into(), owner: alice.0.as_str().into(), amount })).await?;
    let cash = lc::created::<Cash>(&t)?.pop().ok_or("the issue created no Cash")?.0;
    println!("  {} ScroogeBank issues Alice {amount} in cash, through bank", issued.update_id);

    // The organizer reads the rules with their blob, and hands the disclosure to Alice off-ledger.
    let held = active_of::<TicketRules>(apis.get_mut("organizer").expect("a node"), wizard, true).await?;
    let entry = held.iter().find(|c| c.created_event.as_ref().is_some_and(|e| e.contract_id == rules.as_str()))
        .ok_or("organizer does not list its own rules")?;
    let disclosed = lc::disclose(entry)?;
    println!("  TicketWizard reads the rules' blob ({} bytes) from organizer's active contracts and gives it to Alice",
        disclosed.created_event_blob.len());

    let buyer = apis.get_mut("buyer").expect("a node");
    wait_for(buyer, "buyer", &issued.update_id).await?;
    if !active_of::<TicketRules>(buyer, alice, false).await?.is_empty() {
        return Err("buyer holds the rules, and this step is about a participant that does not".into());
    }
    let (bought, t) = submit_disclosed(buyer, alice,
        lc::exercise_command(&rules, &Purchase { buyer: alice.0.as_str().into(), cash_id: cash }),
        vec![disclosed]).await?;
    let ticket = lc::exercise_results::<altcanton_contract::ContractId<TicketAgreement>>(&t, "Purchase")?;
    let [ticket] = ticket.as_slice() else { return Err("Purchase came back without one result".into()) };
    println!("  {} Alice buys under the disclosed rules, through buyer, at its offset {}: the cash passes to \
              TicketWizard and ticket {} is created", bought.update_id, bought.ledger_offset, short(ticket.as_str()));
    if !active_of::<TicketRules>(buyer, alice, false).await?.is_empty() {
        return Err("buyer stored the disclosed rules".into());
    }
    println!("  buyer still holds no copy of the rules: disclosure lent it the contract for one command\n");
    for (node, api) in apis.iter_mut() {
        wait_for(api, node, &bought.update_id).await?;
    }
    for (node, n) in [("bank", 0), ("organizer", 1), ("buyer", 1)] {
        let seen = exercises(apis.get_mut(node).expect("a node"), "Purchase").await?.len();
        if seen != n {
            return Err(format!("{node} shows {seen} Purchase exercises, and this demo expects {n}").into());
        }
    }
    Ok(())
}

#[tokio::main]
async fn main() -> Result<(), BoxError> {
    // The same subscriber as the binaries; the story stays on stdout.
    // The full stream goes to `.demo/log/demo-tickets.log` (issue #363), at the repository
    // root whatever the working folder, and stderr carries WARN and above.
    let logging = altcanton_participant::logging::init(&altcanton_participant::logging::LogOptions::from_env()?,
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../.demo/log/demo-tickets.log"))?;
    logging.report_drops("demo-tickets");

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
    let mut apis = BTreeMap::new();
    let mut topologies = Vec::new();
    for (node, _) in NODES {
        let signer = Arc::new(SigningKey::from_bytes(members[node].secret_bytes()));
        let (store, api, t) = start_node(node, &addr, &store_cfg(node), topology_key.clone(), signer,
            components.clone()).await?;
        stores.insert(node, store);
        apis.insert(node, api);
        topologies.push(t);
    }
    println!();
    let parties = order_topology(&addr, &members, &topologies.iter().collect::<Vec<_>>()).await?;
    let (bank, wizard, alice) = (&parties["bank"], &parties["organizer"], &parties["buyer"]);

    for (i, price) in PRICES.into_iter().enumerate() {
        let amount = Decimal::from_int(Int::new(price));
        println!("ticket {} of {}, price {amount}", i + 1, PRICES.len());

        let (issued, t) = submit(apis.get_mut("bank").expect("a node"), bank,
            lc::create_command(&Cash { issuer: bank.0.as_str().into(), owner: alice.0.as_str().into(), amount })).await?;
        let cash = lc::created::<Cash>(&t)?.pop().ok_or("the issue created no Cash")?.0;
        println!("  {} ScroogeBank issues Alice {amount} in cash, through bank, at bank's offset {}",
            issued.update_id, issued.ledger_offset);

        let (offered, t) = submit(apis.get_mut("organizer").expect("a node"), wizard,
            lc::create_command(&TicketOffer { organizer: wizard.0.as_str().into(), buyer: alice.0.as_str().into(),
                price: amount })).await?;
        let offer = lc::created::<TicketOffer>(&t)?.pop().ok_or("the offer created no TicketOffer")?.0;
        println!("  {} TicketWizard offers Alice a ticket at {amount}, through organizer, at its offset {}",
            offered.update_id, offered.ledger_offset);

        // Alice observes both contracts, so her own participant lists them as active once it has
        // applied both transactions, which it finds by their update ids.
        let buyer = apis.get_mut("buyer").expect("a node");
        wait_for(buyer, "buyer", &issued.update_id).await?;
        wait_for(buyer, "buyer", &offered.update_id).await?;
        if !is_active(buyer, alice, &cash).await? || !is_active(buyer, alice, &offer).await? {
            return Err("buyer does not list Alice's cash and offer as active".into());
        }
        let (accepted, t) = submit(buyer, alice, lc::exercise_command(&offer, &Accept { cash_id: cash })).await?;
        let ticket = lc::exercise_results::<altcanton_contract::ContractId<TicketAgreement>>(&t, "Accept")?;
        let [ticket] = ticket.as_slice() else { return Err("Accept came back without one result".into()) };
        let (_, agreement) = lc::created::<TicketAgreement>(&t)?.into_iter().find(|(id, _)| id == ticket)
            .ok_or("Accept's result names no ticket it created")?;
        println!("  {} Alice accepts, through buyer, at its offset {}: the cash passes to TicketWizard and \
                  ticket {} is created, signed by {} and {}\n", accepted.update_id, accepted.ledger_offset, short(ticket.as_str()),
            PartyId(agreement.organizer.0.clone()).name(), PartyId(agreement.owner.0.clone()).name());
        for (node, api) in apis.iter_mut() {
            wait_for(api, node, &accepted.update_id).await?;
        }
    }

    disclosed_purchase(&mut apis, bank, wizard, alice).await?;

    // An update id names a transaction on every participant; an offset is one participant's own.
    println!("Each participant's purchases, read through its own read API, at its own offsets:");
    for (node, n) in [("bank", 0), ("organizer", PRICES.len()), ("buyer", PRICES.len())] {
        let seen = purchases(apis.get_mut(node).expect("a node")).await?;
        println!("  {node}: {} Accept exercises", seen.len());
        for (offset, ticket) in &seen {
            println!("    offset {offset:<3} ticket {}", short(ticket.as_str()));
        }
        if seen.len() != n {
            return Err(format!("{node}'s read API shows {} purchases, and this demo expects {n}", seen.len()).into());
        }
    }
    println!();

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
