//! Piece 5-3, K4 and K5 end to end: an external party submits through `Prepare` and `Execute`,
//! its wallet holding the only copy of its key. Run with `-- --test-threads=1`.

use altcanton_chain::Delivery;
use altcanton_model::topology::{Mapping, Op, TopologyTransaction};
use altcanton_model::{DomainId, PartyId, Topology};
use altcanton_participant::run::{self, Route};
use altcanton_participant::submission::{SubmissionService, SubmitRoute};
use altcanton_participant::admin::PartyAdmin;
use altcanton_participant::topology::Topologies;
use altcanton_proto::admin::party_management_service_client::PartyManagementServiceClient;
use altcanton_proto::admin::party_management_service_server::PartyManagementServiceServer;
use altcanton_participant::{client, wallet};
use altcanton_proto::participant::submission_client::SubmissionClient;
use altcanton_proto::participant::submission_server::SubmissionServer;
use altcanton_proto::participant::{command::Kind, Arguments, Command, CreateCommand, Outcome,
    SubmitCommandsRequest};
use altcanton_proto::transaction as tx;
use altcanton_proto::SequencerServer;
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::{SequencerHandle, SequencerService};
use altcanton_validation::testing::{keyed, member_key, signer, topology_key, topology_public};
use altcanton_validation::topology::SigningKey;
use altcanton_view::ParticipantStore;
use std::collections::BTreeMap;
use altcanton_store::testing::{query, TestServer};
use altcanton_store::StoreConfig;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tokio_stream::StreamExt;
use tonic::transport::{Channel, Server};

const NODE: &str = "p1";
const COUNTER_WASM: &str = "../altcanton-execution/tests/fixtures/counter.wasm";

fn dom() -> DomainId { DomainId::default_domain() }

/// Carol's own key, which only her wallet holds.
fn carol_key() -> SigningKey { member_key("carol's wallet") }

/// Carol, `name::fingerprint` of her own key (K12).
fn carol() -> PartyId { PartyId::with_fingerprint("carol", &altcanton_validation::signature::public_key(&carol_key())) }

/// p1 hosts alice, local, and carol, whose key is on the domain. Carol's mappings are folded at
/// 0, so they take effect from 1 (T2): each test orders alice's request at 0 first.
fn topology() -> Topology {
    topology_with(altcanton_model::topology::PartyKeys::single(altcanton_validation::signature::public_key(&carol_key())))
}

/// Carol's second key, for the hybrid of #306 A4b.
fn carol_second_key() -> SigningKey { member_key("carol's second wallet") }

/// [`topology`], with carol holding `keys`.
fn topology_with(keys: altcanton_model::topology::PartyKeys) -> Topology {
    let mut t = altcanton_execution::testing::vet_fixtures(keyed(Topology::parse("alice=p1").unwrap()));
    for mapping in [Mapping::PartyKey { party: carol(), keys },
        Mapping::single_host(carol(), NODE)]
    {
        t.fold(0, TopologyTransaction { op: Op::Replace, serial: 1, mapping }).unwrap();
    }
    t
}

/// The default domain with its mediator, p1's apply loop, and p1's submission service, after
/// alice's request at 0, so carol is hosted.
async fn start(uri: &StoreConfig) -> (ParticipantStore, SubmissionClient<Channel>) {
    start_with(uri, topology()).await
}

/// [`start`] on `map`.
async fn start_with(uri: &StoreConfig, map: Topology) -> (ParticipantStore, SubmissionClient<Channel>) {
    let (store, mut client) = start_cold_with(uri, map).await;
    let r = client.submit_commands(create_counter(&PartyId("alice".into()), 0)).await.unwrap().into_inner();
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    (store, client)
}

/// [`start`], with nothing ordered yet.
async fn start_cold(uri: &StoreConfig) -> (ParticipantStore, SubmissionClient<Channel>) {
    start_cold_with(uri, topology()).await
}

async fn start_cold_with(uri: &StoreConfig, map: Topology) -> (ParticipantStore, SubmissionClient<Channel>) {
    let (store, client, _) = start_node(uri, map, false).await;
    (store, client)
}

/// p1 and its domain on `map`. With `admin`, the mediator folds topology under the domain's key,
/// as a deployed one does, and p1 serves its party management service too (#315 P4).
async fn start_node(uri: &StoreConfig, map: Topology, admin: bool)
    -> (ParticipantStore, SubmissionClient<Channel>, Option<PartyManagementServiceClient<Channel>>)
{
    let handle = SequencerHandle::spawn_on(dom(), "mediator", 1024);
    let cfg = MediatorConfig {
        mediator: "mediator".into(),
        parties: map.clone().into(),
        confirmation_timeout_ms: 30_000,
        deadline_backstop_ms: 30_000,
        topology_key: admin.then(|| altcanton_sync::TopologyKey { domain: dom(), key: topology_public() }),
        domain: dom(),
        signers: topology_key().into(),
        limits: altcanton_sync::MediatorLimits::default(),
    };
    let inbox = handle.subscribe("mediator".into()).await;
    tokio::spawn(altcanton_sync::mediator::run(handle.clone(), cfg, inbox));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(Server::builder().add_service(SequencerServer::new(SequencerService::new(handle)))
        .serve_with_incoming(TcpListenerStream::new(listener)));

    let store = ParticipantStore::connect(NODE, uri).await.unwrap();
    store.bootstrap().await.unwrap();
    let reader = ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let mut c = client::connect(format!("http://{addr}")).await.unwrap();
    // Subscribe before anything submits: delivery is live-only.
    let stream = run::subscribe(&mut c, NODE).await.unwrap().map(|i| i.map(Delivery::from));
    let routes = BTreeMap::from([(dom(), Route { mediator: "mediator".into(), orderer: c.clone(),
        topology_key: topology_public(), signer: signer(NODE) })]);
    let admin_orderer = c.clone();
    let submit_routes = BTreeMap::from([(dom(), SubmitRoute { orderer: c, mediator: "mediator".into(),
        signer: signer(NODE) })]);
    let topologies = Topologies::from_genesis([(dom(), map)]);
    let party_admin = admin.then(|| PartyAdmin::new(NODE.to_string(),
        BTreeMap::from([(dom(), (admin_orderer, signer(NODE)))]), topologies.clone()));
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let (outcomes, _) = tokio::sync::broadcast::channel(run::QUEUE);
    let submission_outcomes = outcomes.subscribe();
    tokio::spawn(run::apply_stream(vec![(dom(), stream)], store, NODE.to_string(), routes,
        components.clone(), outcomes, altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT, topologies.clone()));
    let svc = SubmissionService::new(NODE.to_string(), submit_routes, reader.inner.clone(), components,
        submission_outcomes, topologies);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let svc_addr = listener.local_addr().unwrap();
    tokio::spawn(Server::builder().add_service(SubmissionServer::new(svc))
        .add_optional_service(party_admin.map(PartyManagementServiceServer::new))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    let url = format!("http://{svc_addr}");
    let admin_client = match admin {
        true => Some(PartyManagementServiceClient::connect(url.clone()).await.unwrap()),
        false => None,
    };
    (reader, SubmissionClient::connect(url).await.unwrap(), admin_client)
}

async fn surreal() -> (TestServer, StoreConfig) {
    let server = TestServer::start().await;
    let uri = server.database("store").await;
    (server, uri)
}

/// A counter owned by `owner`, submitted as `owner`.
fn create_counter(owner: &PartyId, seed: u8) -> SubmitCommandsRequest {
    let entry = |key: &str, v: altcanton_model::Value| tx::FieldEntry { key: key.into(), value: Some(altcanton_proto::codec::value_to_proto(&v)) };
    SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: altcanton_participant::dedup::fresh_command_id(),
        domain: None,
        act_as: vec![owner.0.clone()],
        seed: vec![seed; 32],
        commands: vec![Command { kind: Some(Kind::Create(CreateCommand {
            code_ref: Some(tx::CodeRef { module: "counter".into(), name: "Counter".into() }),
            arguments: Some(Arguments { fields: vec![entry("owner", altcanton_model::Value::Party(owner.0.clone())),
                entry("count", altcanton_model::Value::Int64(0))] }),
        })) }],
        user_id: String::new(),
    }
}

/// **The wallet's signature is what commits carol's request, and the store keeps it** (K14).
#[tokio::test(flavor = "multi_thread")]
async fn an_external_party_submits_through_prepare_and_execute() {
    let (_c, uri) = surreal().await;
    let (store, mut client) = start(&uri).await;

    let (reviewed, r) = wallet::submit(&mut client, create_counter(&carol(), 1), &carol(), &[&carol_key()])
        .await.unwrap();
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    assert_eq!(r.root_hash, reviewed.root_hash.0.to_vec(), "the request committed is the one signed");
    assert_eq!(wallet::summary(&reviewed).len(), 1);
    assert!(wallet::summary(&reviewed)[0].starts_with("create counter:Counter as "));

    let stored = query(&store.inner, &format!(
        "SELECT party_signers, party_signatures FROM transaction WHERE offset = {}", r.verdict_sequence)).await;
    let rows = altcanton_store::script::rows(&stored).unwrap();
    assert_eq!(rows.len(), 1, "the transaction is stored");
    assert_eq!(rows[0].strs("party_signers").unwrap(), vec![carol().0]);
    let sigs: Vec<u8> = rows[0].bytes("party_signatures").unwrap();
    let [sig]: [altcanton_model::Signature; 1] = altcanton_model::Signature::read_all(&sigs)
        .expect("canonical signatures").try_into().expect("one signature");
    let hash = altcanton_validation::signature::party_hash(&dom(), &reviewed.root_hash);
    assert!(altcanton_validation::signature::verify(&altcanton_validation::signature::public_key(&carol_key()), &hash, &sig),
        "the stored signature is carol's over this request");
}

/// **#306 A4b: a hybrid carol, two keys at threshold 2, needs both to sign.** `Execute`
/// refuses either key alone, the rule check 0 applies at every recipient, and the request
/// commits with both, the store keeping both signatures.
#[tokio::test(flavor = "multi_thread")]
async fn a_hybrid_external_party_submits_with_both_of_its_keys() {
    let (_c, uri) = surreal().await;
    let keys = altcanton_model::topology::PartyKeys { threshold: 2, keys: [&carol_key(), &carol_second_key()]
        .map(altcanton_validation::signature::public_key).into() };
    let (store, mut client) = start_with(&uri, topology_with(keys)).await;
    let prepared = client.prepare(create_counter(&carol(), 1)).await.unwrap().into_inner();
    let reviewed = wallet::review(&prepared).unwrap();
    for one in [carol_key(), carol_second_key()] {
        let refused = client.execute(wallet::execute_request(&reviewed, &carol(), &[&one]).unwrap())
            .await.unwrap_err();
        assert_eq!(refused.code(), tonic::Code::InvalidArgument, "{}", refused.message());
        assert!(refused.message().contains("signed with 1 of its keys, and its threshold is 2"), "{}", refused.message());
    }
    let both = wallet::execute_request(&reviewed, &carol(), &[&carol_key(), &carol_second_key()]).unwrap();
    let r = client.execute(both).await.unwrap().into_inner();
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    let stored = query(&store.inner, &format!(
        "SELECT party_signatures FROM transaction WHERE offset = {}", r.verdict_sequence)).await;
    let rows = altcanton_store::script::rows(&stored).unwrap();
    let sigs = altcanton_model::Signature::read_all(&rows[0].bytes("party_signatures").unwrap()).unwrap();
    assert_eq!(sigs.len(), 2, "both of carol's signatures are kept");
}

/// **A participant cannot submit for an external party on its own** (K5), and a local party's
/// path is unchanged.
#[tokio::test(flavor = "multi_thread")]
async fn submit_commands_refuses_an_external_submitter() {
    let (_c, uri) = surreal().await;
    let (_store, mut client) = start(&uri).await;

    let refused = client.submit_commands(create_counter(&carol(), 1)).await.unwrap_err();
    assert_eq!(refused.code(), tonic::Code::FailedPrecondition, "{}", refused.message());
    assert!(refused.message().contains("submit through Prepare and Execute"), "{}", refused.message());

    let alice = PartyId("alice".into());
    let r = client.submit_commands(create_counter(&alice, 2)).await.unwrap().into_inner();
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
}

/// **`Execute` orders nothing until carol's own key signs** (K10), and a refused attempt leaves
/// the request prepared for the wallet to sign again.
#[tokio::test(flavor = "multi_thread")]
async fn execute_refuses_any_signature_but_the_external_submitters_own() {
    let (_c, uri) = surreal().await;
    let (_store, mut client) = start(&uri).await;
    let prepared = client.prepare(create_counter(&carol(), 1)).await.unwrap().into_inner();
    let reviewed = wallet::review(&prepared).unwrap();

    let mut unsigned = wallet::execute_request(&reviewed, &carol(), &[&carol_key()]).unwrap();
    unsigned.party_signatures.clear();
    let forged = wallet::execute_request(&reviewed, &carol(), &[&member_key("p1")]).unwrap();
    let mut doubled = wallet::execute_request(&reviewed, &carol(), &[&carol_key()]).unwrap();
    doubled.party_signatures.push(doubled.party_signatures[0].clone());
    for (what, request) in [("no signature", unsigned), ("p1's key", forged), ("signed twice", doubled)] {
        let refused = client.execute(request).await.unwrap_err();
        assert_eq!(refused.code(), tonic::Code::InvalidArgument, "{what}: {}", refused.message());
    }

    let honest = wallet::execute_request(&reviewed, &carol(), &[&carol_key()]).unwrap();
    let r = client.execute(honest.clone()).await.unwrap().into_inner();
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    let again = client.execute(honest).await.unwrap_err();
    assert_eq!(again.code(), tonic::Code::NotFound, "a prepared request is executed at most once");
}

/// **A repeated `Prepare` of one change answers with what was prepared**, so it takes no
/// second slot and the wallet signs the same root hash; once that change is executed, a
/// further `Prepare` of it is a duplicate.
#[tokio::test(flavor = "multi_thread")]
async fn a_repeated_prepare_of_one_change_is_answered_from_the_table() {
    let (_c, uri) = surreal().await;
    let (_store, mut client) = start(&uri).await;
    let request = create_counter(&carol(), 1);
    let first = client.prepare(request.clone()).await.unwrap().into_inner();
    let second = client.prepare(request.clone()).await.unwrap().into_inner();
    assert_eq!(first.root_hash, second.root_hash, "the second Prepare answers with the first");
    // The same change asking for something else is refused, not answered with
    // what the first one prepared.
    let mut other = request.clone();
    other.seed = vec![99; 32];
    let refused = client.prepare(other).await.unwrap_err();
    assert_eq!(refused.code(), tonic::Code::AlreadyExists, "{}", refused.message());
    assert!(refused.message().contains("already prepared with another request"), "{}", refused.message());

    let reviewed = wallet::review(&second).unwrap();
    let r = client.execute(wallet::execute_request(&reviewed, &carol(), &[&carol_key()]).unwrap())
        .await.unwrap().into_inner();
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    let again = client.prepare(request).await.unwrap_err();
    assert_eq!(again.code(), tonic::Code::AlreadyExists, "{}", again.message());
}

/// **A wallet signs nothing whose root hash its views do not produce.**
#[tokio::test(flavor = "multi_thread")]
async fn a_wallet_refuses_a_root_hash_its_views_do_not_produce() {
    let (_c, uri) = surreal().await;
    let (_store, mut client) = start(&uri).await;
    let mut prepared = client.prepare(create_counter(&carol(), 1)).await.unwrap().into_inner();
    assert!(wallet::review(&prepared).is_ok());

    let honest = prepared.submitters.clone();
    prepared.submitters.push("alice".into());
    assert!(matches!(wallet::review(&prepared), Err(wallet::WalletError::RootMismatch { .. })),
        "the submitters are under the root hash");
    prepared.submitters = honest;
    let honest = prepared.root_hash.clone();
    prepared.root_hash[0] ^= 1;
    assert!(matches!(wallet::review(&prepared), Err(wallet::WalletError::RootMismatch { .. })));
    prepared.root_hash = honest;

    // The ledger time is under the root hash too (the ledger time design, L2), so a
    // node cannot show its wallet one time and order another; and with none the
    // wallet has nothing to recompute the root from.
    let lt = prepared.ledger_time.expect("a transaction's prepare carries its ledger time");
    prepared.ledger_time = Some(lt + 1);
    assert!(matches!(wallet::review(&prepared), Err(wallet::WalletError::RootMismatch { .. })),
        "the ledger time is under the root hash");
    prepared.ledger_time = None;
    assert!(matches!(wallet::review(&prepared), Err(wallet::WalletError::Malformed(_))));
}

/// **A request its own node refuses at check 0 is reported to its client, not left waiting.**
/// At 0 carol is not yet hosted, so p1 refuses its own request: it records no Pending, and no
/// verdict would ever report it.
#[tokio::test(flavor = "multi_thread")]
async fn a_request_its_own_node_refuses_is_reported_to_its_client() {
    let (_c, uri) = surreal().await;
    let (_store, mut client) = start_cold(&uri).await;
    let (_, r) = tokio::time::timeout(std::time::Duration::from_secs(60),
        wallet::submit(&mut client, create_counter(&carol(), 1), &carol(), &[&carol_key()]))
        .await.expect("the client hears an outcome").unwrap();
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Rejected);
    assert!(r.reason.contains("is not hosted by the sender p1 with permission to submit at sequence 0"), "{}", r.reason);
}

/// **#315 P4 (R14): a wallet onboards carol through p1's party management service, and she
/// submits at once.** No synchronizer admin call and no participant key file take part: p1
/// generates the key set and the hosting, the wallet checks and signs them, p1 co-signs and
/// orders them, and the mediator folds them too, so carol's request is confirmed and committed.
#[tokio::test(flavor = "multi_thread")]
async fn a_wallet_allocates_its_party_through_the_participant_and_submits_as_it() {
    let (_c, uri) = surreal().await;
    let map = altcanton_execution::testing::vet_fixtures(keyed(Topology::parse("alice=p1").unwrap()));
    let (_store, mut client, admin) = start_node(&uri, map, true).await;
    let mut admin = admin.unwrap();
    let (reviewed, allocated) = wallet::allocate(&mut admin, "", "carol", &carol_key(), None).await.unwrap();
    assert_eq!(allocated.party_id, carol().0);
    assert_eq!(reviewed.host, NODE);

    let (_, r) = wallet::submit(&mut client, create_counter(&carol(), 1), &carol(), &[&carol_key()])
        .await.unwrap();
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    assert!(r.sequence > allocated.sequence);

    // The same onboarding again: carol is hosted now, so it is refused before anything is ordered.
    let e = wallet::allocate(&mut admin, "", "carol", &carol_key(), None).await.unwrap_err();
    assert!(matches!(&e, wallet::WalletError::Refused(s) if s.code() == tonic::Code::AlreadyExists), "{e}");
}
