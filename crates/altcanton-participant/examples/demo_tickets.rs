//! The ticket purchase demo: the `ticket` package's model on three participants, one per party,
//! each with its own database.
//!
//! 1. Start the server and its databases: `just surreal`
//! 2. Pack the guest's source bundle, which the demo uploads (issue #444): `just demo-bundles demo_tickets`
//!    (`DEMO_BUNDLES` names another folder)
//! 3. Run this demo: `cargo run -p altcanton-participant --example demo_tickets`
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
//!
//! **`--auth` runs the same story with authentication on** (issue #317's design, Q6;
//! `just demo-tickets-up auth`). Every listener takes TLS, under a CA the demo makes at start, and
//! every node verifies `unsafe-hmac256` tokens over a secret it draws at start; both are written
//! under `.demo/auth/`. The synchronizer's admin service admits only the user `operator` (D10).
//! Each participant creates, as `participant_admin`, one user for its party, `scroogebank`,
//! `ticketwizard` or `alice`, with `CanActAs` that party, and every command and read goes with that
//! user's token. Before the purchases the demo shows three refusals: an admin call without a
//! token, the bank's user acting as Alice through its own participant, and the bank's token at
//! Alice's participant, whose audience it does not name.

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
use tonic::service::interceptor::InterceptedService;
use tonic::transport::{Channel, Server};
use altcanton_auth::admin::{synchronizer_audience, AdminAuth};
use altcanton_auth::jwt::{mint_unsafe_hmac256, now_secs, participant_audience, AuthFlags, AuthKind};
use altcanton_auth::layer::{AuthLayer, Bearer};
use altcanton_auth::tls::{ClientCertificates, ClientTls, ServerTls};
use altcanton_participant::auth::Guard;
use altcanton_proto::user_management::{self as um, user_management_service_client::UserManagementServiceClient,
    user_management_service_server::UserManagementServiceServer};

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

/// The one user the synchronizer's admin service admits under `--auth` (D10).
const OPERATOR: &str = "operator";

/// `--auth`'s keys: a CA and a certificate for 127.0.0.1 it signed, and the HMAC secret every
/// node verifies tokens with. Written under `.demo/auth/`, so `just token .demo/auth/secret <user>
/// <audience>` mints a token the demo's nodes accept.
struct Security {
    server: ServerTls,
    client: ClientTls,
    secret_file: PathBuf,
    secret: Vec<u8>,
}

impl Security {
    fn create() -> Result<Security, BoxError> {
        use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair};
        let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../.demo/auth"));
        std::fs::create_dir_all(&dir)?;
        let mut ca = CertificateParams::new(Vec::<String>::new())?;
        ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let ca = CertifiedIssuer::self_signed(ca, KeyPair::generate()?)?;
        let key = KeyPair::generate()?;
        let cert = CertificateParams::new(vec!["127.0.0.1".to_string()])?.signed_by(&key, &ca)?;
        std::fs::write(dir.join("ca.pem"), ca.pem())?;
        std::fs::write(dir.join("server.pem"), cert.pem())?;
        private(&dir.join("server.key"), key.serialize_pem().as_bytes())?;
        // 32 random bytes, as hex, so the file is printable and has no newline to trim.
        let secret: Vec<u8> = (0..2).flat_map(|_| altcanton_participant::dedup::fresh_command_id().into_bytes())
            .filter(u8::is_ascii_hexdigit).take(64).collect();
        let secret_file = dir.join("secret");
        private(&secret_file, &secret)?;
        let server = ServerTls::load(&dir.join("server.pem"), &dir.join("server.key"), None, ClientCertificates::AdminOnly)?;
        let client = ClientTls::load(&dir.join("ca.pem"), None)?;
        println!("auth: TLS under a fresh CA, and unsafe-hmac256 tokens; keys in {}", dir.display());
        Ok(Security { server, client, secret_file, secret })
    }

    /// The verifier a node with `audience` loads, as `--auth unsafe-hmac256=<file>` would.
    async fn verifier(&self, audience: String) -> Result<Arc<altcanton_auth::jwt::Verifier>, BoxError> {
        let flags = AuthFlags { kind: AuthKind::UnsafeHmac256(self.secret_file.clone()), ..AuthFlags::default() };
        Ok(flags.load(audience).await?.expect("a verifier was named"))
    }

    /// `user`'s token for `audience`, valid for an hour.
    fn token(&self, user: &str, audience: &str) -> Result<Bearer, BoxError> {
        Ok(Bearer::new(&mint_unsafe_hmac256(&self.secret, user, audience, Some(now_secs() + 3600))?)?)
    }
}

/// Write `bytes` to `path`, readable by this user alone where the platform says so: the key and
/// the secret are only a demo's, but whoever reads the secret mints any token.
fn private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let _ = std::fs::remove_file(path);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    std::io::Write::write_all(&mut options.open(path)?, bytes)
}

/// A token on every call, or none.
#[derive(Clone)]
struct Token(Option<Bearer>);

impl tonic::service::Interceptor for Token {
    fn call(&mut self, mut request: tonic::Request<()>) -> Result<tonic::Request<()>, tonic::Status> {
        if let Some(b) = &self.0 { b.apply(&mut request); }
        Ok(request)
    }
}

type Authed = InterceptedService<Channel, Token>;

/// The sequencer and its mediator, starting from an empty topology, with the admin call beside
/// them. Returns the address and the topology key's public half. Under `--auth` the port takes
/// TLS, and the admin call only [`OPERATOR`]'s token.
async fn start_sequencer(security: Option<&Security>) -> Result<(String, altcanton_model::PublicKey), BoxError> {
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
    let admin_auth = match security {
        Some(s) => AdminAuth::users(s.verifier(synchronizer_audience(DomainId::DEFAULT)).await?, [OPERATOR.to_string()]),
        None => AdminAuth::open(),
    };
    let router = Server::builder()
        .add_service(SequencerServer::new(svc))
        .add_service(admin_auth.wrap(TopologyAdminServer::new(admin)));
    tokio::spawn(altcanton_auth::tls::serve(router, listener, security.map(|s| s.server.clone()), "synchronizer".into()));
    let scheme = if security.is_some() { "https" } else { "http" };
    Ok((format!("{scheme}://{addr}"), key))
}

/// The three members through the synchronizer's admin call, each co-signed by the member it names
/// (K7); then each participant uploads the `ticket` guest, which vets it (issue #444), and allocates
/// its own party through its party management (issue #315). Waits until every node has folded every hosting, and
/// returns each party's id, `name::fingerprint` under its host's key (K12), by node.
async fn order_topology(url: &str, security: Option<&Security>, members: &BTreeMap<&str, Arc<Keypair>>,
    nodes: &[&Topologies], admins: &BTreeMap<&str, NodeAdmin>) -> Result<BTreeMap<&'static str, PartyId>, BoxError>
{
    let tls = security.map(|s| &s.client);
    let operator = security.map(|s| s.token(OPERATOR, &synchronizer_audience(DomainId::DEFAULT))).transpose()?;
    println!("topology: three members, each vetting the ticket package, and one party on each.");
    let mut parties = BTreeMap::new();
    for (node, _) in NODES {
        let key = members[node].as_ref();
        let m = Mapping::Member { id: node.to_string(), key: Some(altcanton_model::PublicKey::ed25519(key.pubkey().to_bytes())) };
        let (seq, _) = order_remote(url, tls, operator.as_ref(), Op::Replace, &m, &[key]).await?;
        println!("  {} at sequence {seq}", topology_line(&m));
    }
    // Issue #444: no participant started with a `--component`. Each takes the ticket package by
    // upload, as `just packages upload <admin-url> <bundle-dir>` does: the client rebuilds the
    // source bundle, the participant checks, stores and loads it, and only then orders its vetting
    // under its own key. Under `--auth` the call carries a `ParticipantAdmin`'s token (issue #415).
    let (bundle_dir, bundle) = altcanton_participant::packages::client::rebuild_for_demo("ticket-guest")?;
    for ((node, _), topologies) in NODES.iter().zip(nodes) {
        // The node orders under its admission, so it uploads once it has folded its own membership.
        while !topologies.read()[&DomainId::default_domain()].members(LATEST).contains_key(*node) {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let a = &admins[node];
        altcanton_participant::packages::client::upload_for_demo(node, &a.url, &bundle_dir, &bundle, "",
            a.token.as_ref()).await?;
    }
    for topologies in nodes {
        for (node, _) in NODES {
            while !topologies.read()[&DomainId::default_domain()].vets(node, Cash::MODULE, &bundle.package, LATEST) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
    }
    // Issue #315: no synchronizer call. Each participant signs its party's hosting with its own
    // member key and orders it, and the call answers once that participant has folded it.
    for (node, name) in NODES {
        let admin = &admins[node].party;
        let allocated = admin.allocate_party(name, "").await.map_err(|e| format!("{node} allocating {name}: {e:?}"))?;
        println!("  {node} allocates {} at sequence {}", allocated.party.0, allocated.sequence);
        parties.insert(node, allocated.party);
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

/// A participant's clients: its submission service and its read API, on one port, each call with
/// `token`, and the one party this participant hosts, which every read names.
#[derive(Clone)]
struct Api {
    submit: SubmissionClient<Authed>,
    state: StateServiceClient<Authed>,
    updates: UpdateServiceClient<Authed>,
    users: UserManagementServiceClient<Authed>,
    channel: Channel,
    party: String,
}

impl Api {
    fn new(channel: Channel, token: Option<Bearer>, party: String) -> Api {
        let t = Token(token);
        Api { submit: SubmissionClient::with_interceptor(channel.clone(), t.clone()),
            state: StateServiceClient::with_interceptor(channel.clone(), t.clone()),
            updates: UpdateServiceClient::with_interceptor(channel.clone(), t.clone()),
            users: UserManagementServiceClient::with_interceptor(channel.clone(), t), channel, party }
    }

    /// The same participant, as another user, reading for `party`.
    fn with(&self, token: Option<Bearer>, party: &PartyId) -> Api { Api::new(self.channel.clone(), token, party.0.clone()) }
}

/// A participant's admin services: the address they serve (issue #444), the token of a
/// `ParticipantAdmin` under `--auth`, and the party service the demo allocates through.
struct NodeAdmin {
    url: String,
    token: Option<Bearer>,
    party: PartyAdmin,
}

/// One participant: its store, its apply loop, its submission service, its read API and its admin
/// services. It starts with no `--component`: the guest arrives by upload. Returns the store, the
/// clients and the admin services.
async fn start_node(node: &str, addr: &str, security: Option<&Security>, store_cfg: &StoreConfig,
    topology_key: altcanton_model::PublicKey, signer: Arc<SigningKey>)
    -> Result<(ParticipantStore, Api, Topologies, NodeAdmin), BoxError>
{
    let store = ParticipantStore::connect(node, store_cfg).await?;
    store.bootstrap().await?;
    println!("{node}'s store: {}, database {}/{}", store_cfg.url, store_cfg.namespace, store_cfg.database);
    let tls = security.map(|s| &s.client);
    let mut sequencer = client::connect_with(addr, tls).await?;
    // Subscribe before anything is ordered, since delivery is live-only.
    let stream = run::subscribe(&mut sequencer, node).await?;
    let t = Topologies::from_genesis([(DomainId::default_domain(), Topology::genesis())]);
    let (outcomes, _) = tokio::sync::broadcast::channel(run::QUEUE);
    let reported = outcomes.subscribe();
    // Issue #317: under `--auth` the participant verifies tokens for its own audience, and keeps
    // its users in its store, `participant_admin` among them, as the binary does under `--auth`.
    let verifier = match security {
        Some(s) => Some(s.verifier(participant_audience(node)).await?),
        None => None,
    };
    let guard = Arc::new(match &verifier {
        Some(v) => {
            altcanton_view::users::ensure_admin(&store.inner, altcanton_auth::rights::PARTICIPANT_ADMIN).await
                .map_err(|e| format!("{node}: {e:?}"))?;
            Guard::users(store.inner.clone(), v.leeway())
        }
        None => Guard::wildcard(),
    });
    let components = altcanton_participant::packages::client::empty_registry();
    // The admin services below take their own copies of what the others consume.
    let (admin_orderer, admin_signer, admin_guard, admin_verifier) =
        (sequencer.clone(), signer.clone(), guard.clone(), verifier.clone());
    let api = Arc::new(LedgerApi::new(ParticipantStore::connect(node, store_cfg).await?, outcomes.subscribe())
        .with_guard(guard.clone()));
    tokio::spawn(run::apply_stream(vec![(DomainId::default_domain(), stream)],
        ParticipantStore::connect(node, store_cfg).await?, node.to_string(),
        run::default_route(MEDIATOR.to_string(), sequencer.clone(), topology_key, signer.clone()),
        components.clone(), outcomes, altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT, t.clone()));

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let svc_addr = listener.local_addr()?;
    let svc = SubmissionService::new(node.to_string(),
        altcanton_participant::submission::one_route(DomainId::default_domain(), MEDIATOR.to_string(),
            sequencer, signer),
        store.inner.clone(), components.clone(), reported, t.clone()).with_guard(guard.clone());
    let users = verifier.is_some().then(|| UserManagementServiceServer::new(
        altcanton_participant::users::UserManagement::new(store.inner.clone(), guard)));
    // The layer verifies every call's token before a service sees it; with no verifier it reads
    // none, as `--auth none` does.
    let router = Server::builder().layer(AuthLayer::new(verifier))
        .add_optional_service(users)
        .add_service(SubmissionServer::new(svc))
        .add_service(StateServiceServer::from_arc(api.clone()))
        .add_service(UpdateServiceServer::from_arc(api));
    tokio::spawn(altcanton_auth::tls::serve(router, listener, security.map(|s| s.server.clone()), node.to_string()));
    let scheme = if security.is_some() { "https" } else { "http" };
    let channel = altcanton_auth::tls::endpoint(&format!("{scheme}://{svc_addr}"), tls)?.connect().await?;
    let admin = security.map(|s| s.token(altcanton_auth::rights::PARTICIPANT_ADMIN, &participant_audience(node))).transpose()?;
    // Issue #444: the admin services on an address of their own, behind the same token check, as
    // `--admin-listen` serves them.
    let party = PartyAdmin::new(node.to_string(), BTreeMap::from([(DomainId::default_domain(), (admin_orderer, admin_signer))]),
        t.clone()).with_guard(admin_guard);
    let package_admin = altcanton_participant::packages::PackageAdmin::new(party.clone(), store.inner.clone(), components.clone());
    let admin_listener = TcpListener::bind("127.0.0.1:0").await?;
    let admin_url = format!("http://{}", admin_listener.local_addr()?);
    let admin_router = Server::builder().layer(AuthLayer::new(admin_verifier))
        .add_service(altcanton_proto::admin::party_management_service_server::PartyManagementServiceServer::new(party.clone()))
        .add_service(altcanton_proto::admin::package_management_service_server::PackageManagementServiceServer::new(package_admin));
    tokio::spawn(altcanton_auth::tls::serve(admin_router, admin_listener, None, node.to_string()));
    println!("{node}'s admin services: {admin_url}");
    Ok((store, Api::new(channel, admin.clone(), String::new()), t, NodeAdmin { url: admin_url, token: admin, party }))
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

/// Every transaction `api`'s party sees, under `LEDGER_EFFECTS`. Each participant hosts one party,
/// so this is everything it holds; naming the party rather than any party is what lets a user with
/// only `CanActAs` that party read it under `--auth`.
fn own_party(api: &Api) -> pb::UpdateFormat {
    pb::UpdateFormat { include_transactions: Some(pb::TransactionFormat {
        event_format: Some(pb::EventFormat {
            filters_by_party: [(api.party.clone(), pb::Filters::default())].into_iter().collect(),
            filters_for_any_party: None, verbose: false }),
        transaction_shape: pb::TransactionShape::LedgerEffects as i32 }), include_reassignments: None }
}

/// Waits until `name`'s participant has applied `update_id`: an update id names one transaction
/// on every participant that holds it, so another participant's id finds this one's copy.
async fn wait_for(api: &mut Api, name: &str, update_id: &str) -> Result<(), BoxError> {
    let any = own_party(api);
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

/// The `Accept` exercises `api`'s participant shows its party, with each one's result.
async fn purchases(api: &mut Api) -> Result<Vec<(i64, altcanton_contract::ContractId<TicketAgreement>)>, BoxError> {
    exercises(api, "Accept").await
}

/// The exercises of `choice` `api`'s participant shows its party, with each one's result.
async fn exercises(api: &mut Api, choice: &str)
    -> Result<Vec<(i64, altcanton_contract::ContractId<TicketAgreement>)>, BoxError>
{
    let end = api.state.get_ledger_end(pb::GetLedgerEndRequest {}).await?.into_inner().offset;
    let any = own_party(api);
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

/// The user `participant_admin` creates on each participant for its party (issue #317, Q6).
fn user_of(party: &PartyId) -> String { party.name().to_lowercase() }

/// On each participant, `participant_admin` creates a user with `CanActAs` its party, and the
/// demo talks to that participant as that user from here on.
async fn users(s: &Security, apis: &mut BTreeMap<&str, Api>, parties: &BTreeMap<&'static str, PartyId>)
    -> Result<(), BoxError>
{
    println!("users: participant_admin on each participant creates one user, with CanActAs its party.");
    for (node, api) in apis.iter_mut() {
        let party = &parties[node];
        let user = user_of(party);
        let act_as = um::Right { kind: Some(um::right::Kind::CanActAs(um::right::CanActAs { party: party.0.clone() })) };
        api.users.create_user(um::CreateUserRequest {
            user: Some(um::User { id: user.clone(), primary_party: party.0.clone(), is_deactivated: false }),
            rights: vec![act_as] }).await?;
        println!("  {node}: user {user}, CanActAs {}", party.name());
        *api = api.with(Some(s.token(&user, &participant_audience(node))?), party);
    }
    println!();
    Ok(())
}

/// The three refusals `--auth` adds, each checked: an admin call without a token, the bank's user
/// acting as Alice through its own participant, and the bank's token at Alice's participant: a
/// token names the one participant it is for.
async fn refusals(s: &Security, url: &str, apis: &BTreeMap<&str, Api>, alice: &PartyId) -> Result<(), BoxError> {
    println!("refusals:");
    let anyone = Mapping::Member { id: "intruder".into(),
        key: Some(altcanton_model::PublicKey::ed25519(Keypair::new().pubkey().to_bytes())) };
    let refused = order_remote(url, Some(&s.client), None, Op::Replace, &anyone, &[]).await
        .err().and_then(|e| e.downcast::<tonic::Status>().ok())
        .ok_or("the synchronizer ordered a topology transaction without a token")?;
    expect(&refused, tonic::Code::Unauthenticated)?;
    println!("  the synchronizer's admin call without a token: {:?}", refused.code());

    let mut bank = apis["bank"].clone();
    let refused = bank.submit.submit_commands(SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: altcanton_participant::dedup::fresh_command_id(), domain: None, act_as: vec![alice.0.clone()],
        seed: rand_seed(), commands: vec![lc::create_command(&Cash { issuer: alice.0.as_str().into(),
            owner: alice.0.as_str().into(), amount: Decimal::from_int(Int::new(1_000_000)) })],
        user_id: String::new() }).await.err().ok_or("the bank's user submitted as Alice")?;
    expect(&refused, tonic::Code::PermissionDenied)?;
    println!("  scroogebank acting as Alice through bank: {:?}, {}", refused.code(), refused.message());

    let bank_token = s.token(&user_of(&PartyId(apis["bank"].party.clone())), &participant_audience("bank"))?;
    let mut at_buyer = apis["buyer"].with(Some(bank_token), alice);
    let refused = at_buyer.state.get_ledger_end(pb::GetLedgerEndRequest {}).await.err()
        .ok_or("buyer answered the bank's token")?;
    expect(&refused, tonic::Code::Unauthenticated)?;
    println!("  scroogebank's token at buyer: {:?}, {}\n", refused.code(), refused.message());
    Ok(())
}

fn expect(status: &tonic::Status, code: tonic::Code) -> Result<(), BoxError> {
    if status.code() != code {
        return Err(format!("expected {code:?}, and the answer was {status}").into());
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

    // Issue #317, Q6: `--auth` runs the same story with TLS and tokens.
    let security = if std::env::args().skip(1).any(|a| a == "--auth") { Some(Security::create()?) } else { None };
    let security = security.as_ref();
    let (addr, topology_key) = start_sequencer(security).await?;
    println!("sequencer: {addr}");
    let members: BTreeMap<&str, Arc<Keypair>> = NODES.iter().map(|(n, _)| (*n, Arc::new(Keypair::new()))).collect();

    let mut stores = BTreeMap::new();
    let mut apis = BTreeMap::new();
    let mut topologies = Vec::new();
    let mut admins = BTreeMap::new();
    for (node, _) in NODES {
        let signer = Arc::new(SigningKey::from_bytes(members[node].secret_bytes()));
        let (store, api, t, admin) = start_node(node, &addr, security, &store_cfg(node), topology_key.clone(), signer)
            .await?;
        admins.insert(node, admin);
        stores.insert(node, store);
        apis.insert(node, api);
        topologies.push(t);
    }
    println!();
    let parties = order_topology(&addr, security, &members, &topologies.iter().collect::<Vec<_>>(), &admins).await?;
    let (bank, wizard, alice) = (&parties["bank"], &parties["organizer"], &parties["buyer"]);
    match security {
        Some(s) => {
            users(s, &mut apis, &parties).await?;
            refusals(s, &addr, &apis, alice).await?;
        }
        None => for (node, api) in apis.iter_mut() { *api = api.with(None, &parties[node]) },
    }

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
