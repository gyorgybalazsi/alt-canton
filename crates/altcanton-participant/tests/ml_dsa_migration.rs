//! #306 stage B, acceptance criterion 2 of the crypto agility design, end to end: a domain that
//! starts on Ed25519 moves a member that created a local party, an external party and the
//! topology key to ML-DSA-65, retires Ed25519, and still commits transactions. Every topology
//! transaction goes through the synchronizer's admin call and every node's fold, and every
//! request, response and verdict is signed and checked for real. One SurrealDB server, so run
//! with `-- --test-threads=1` like the rest of this crate.

use altcanton_model::topology::{default_signing_schemes, Mapping, Op, PartyKeys,
    DEFAULT_LEDGER_TIME_TOLERANCE_MICROS};
use altcanton_model::{DomainId, PartyId, PublicKey, SigningScheme, Topology};
use altcanton_participant::topology::{Topologies, LATEST};
use altcanton_participant::{client, run, wallet};
use altcanton_proto::participant::submission_client::SubmissionClient;
use altcanton_proto::participant::submission_server::SubmissionServer;
use altcanton_proto::participant::{command::Kind, Arguments, Command, CreateCommand, Outcome,
    SubmitCommandsRequest};
use altcanton_proto::topology_proto::topology_admin_server::TopologyAdminServer;
use altcanton_proto::transaction as tx;
use altcanton_proto::SequencerServer;
use altcanton_store::testing::{query, TestServer};
use altcanton_store::StoreConfig;
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::topology::{order_remote, TopologySigners};
use altcanton_sync::{SequencerHandle, SequencerService, SharedTopology, TopologyAdminService, TopologyKey};
use altcanton_validation::testing::{member_key, ml_dsa_member_key};
use altcanton_validation::topology::SigningKey;
use altcanton_view::ParticipantStore;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::{Channel, Server};

const NODE: &str = "p1";
const MEDIATOR: &str = "mediator";
const COUNTER_WASM: &str = "../altcanton-execution/tests/fixtures/counter.wasm";

fn dom() -> DomainId { DomainId::default_domain() }

/// A sequencer, its mediator and the admin call, from an empty topology. The synchronizer
/// starts on `genesis` and holds `next`, which a `DomainKey` may rotate to (A4a).
async fn start_domain(genesis: SigningKey, next: SigningKey) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = SequencerHandle::spawn(1024);
    let state = SharedTopology::new(Topology::genesis());
    let signers = TopologySigners::new(genesis.clone(), [next]);
    let cfg = MediatorConfig {
        mediator: MEDIATOR.to_string(),
        parties: state.clone(),
        confirmation_timeout_ms: 30_000,
        deadline_backstop_ms: 30_000,
        topology_key: Some(TopologyKey { domain: dom(), key: genesis.public_key().clone() }),
        domain: dom(),
        signers: signers.clone(),
        limits: altcanton_sync::MediatorLimits::default(),
    };
    let inbox = handle.subscribe(MEDIATOR.to_string()).await;
    tokio::spawn(altcanton_sync::mediator::run(handle.clone(), cfg, inbox));
    let svc = SequencerService::new(handle.clone());
    let admin = TopologyAdminService { orderer: handle, sender: "synchronizer".to_string(),
        signers, domain: dom(), state };
    tokio::spawn(Server::builder().add_service(SequencerServer::new(svc))
        .add_service(TopologyAdminServer::new(admin))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    format!("http://{addr}")
}

/// One run of p1: its apply loop and its submission service, signing with `signer`. A
/// restart drops it and starts another on the same store, as a node restarted with a new
/// `--signing-keypair` does.
struct Node {
    client: SubmissionClient<Channel>,
    topologies: Topologies,
    tasks: Vec<tokio::task::AbortHandle>,
}

impl Drop for Node {
    fn drop(&mut self) { self.tasks.iter().for_each(tokio::task::AbortHandle::abort); }
}

async fn start_node(url: &str, store: &StoreConfig, topology_key: &PublicKey, signer: SigningKey) -> Node {
    let signer = Arc::new(signer);
    let mut sequencer = client::connect(url.to_string()).await.unwrap();
    // Subscribe before anything is ordered: delivery is live-only.
    let stream = run::subscribe(&mut sequencer, NODE).await.unwrap();
    // An empty genesis: the apply loop rebuilds what an earlier run stored (T10).
    let topologies = Topologies::from_genesis([(dom(), Topology::genesis())]);
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let (outcomes, _) = tokio::sync::broadcast::channel(run::QUEUE);
    let reported = outcomes.subscribe();
    let apply = tokio::spawn(run::apply_stream(vec![(dom(), stream)],
        ParticipantStore::connect(NODE, store).await.unwrap(), NODE.to_string(),
        run::default_route(MEDIATOR.to_string(), sequencer.clone(), topology_key.clone(), signer.clone()),
        components.clone(), outcomes, altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT, topologies.clone()));
    let reader = ParticipantStore::connect(NODE, store).await.unwrap();
    let svc = altcanton_participant::submission::SubmissionService::new(NODE.to_string(),
        altcanton_participant::submission::one_route(dom(), MEDIATOR.to_string(), sequencer, signer),
        reader.inner.clone(), components, reported, topologies.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = Server::builder().add_service(SubmissionServer::new(svc))
            .serve_with_incoming(TcpListenerStream::new(listener)).await;
    });
    let client = SubmissionClient::connect(format!("http://{addr}")).await.unwrap();
    Node { client, topologies, tasks: vec![apply.abort_handle(), server.abort_handle()] }
}

/// Order `mapping` through the admin call, co-signed by `consent`, and wait until p1 has
/// folded it. Returns the sequence it took.
async fn order(url: &str, node: &Node, mapping: Mapping, consent: &[&SigningKey]) -> u64 {
    let consent: Vec<&dyn altcanton_sync::topology::CoSigner> = consent.iter().map(|k| *k as _).collect();
    let (seq, _) = order_remote(url, None, None, Op::Replace, &mapping, &consent).await
        .unwrap_or_else(|e| panic!("{mapping:?} was refused: {e}"));
    wait_until("p1 folds it", || node.topologies.seen(&dom()) >= Some(seq)).await;
    seq
}

async fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    for _ in 0..600 {
        if done() { return; }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out waiting until {what}");
}

fn create_counter(owner: &PartyId, seed: u8) -> SubmitCommandsRequest {
    let entry = |key: &str, v: altcanton_model::Value| tx::FieldEntry { key: key.into(),
        value: Some(altcanton_proto::codec::value_to_proto(&v)) };
    SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: altcanton_participant::dedup::fresh_command_id(),
        domain: None,
        act_as: vec![owner.0.clone()],
        seed: vec![seed; 32],
        user_id: String::new(),
        commands: vec![Command { kind: Some(Kind::Create(CreateCommand {
            code_ref: Some(tx::CodeRef { module: "counter".into(), name: "Counter".into() }),
            arguments: Some(Arguments { fields: vec![entry("owner", altcanton_model::Value::Party(owner.0.clone())),
                entry("count", altcanton_model::Value::Int64(0))] }),
        })) }],
    }
}

/// A local party's request, submitted by p1, applied.
async fn local_applies(node: &mut Node, party: &PartyId, seed: u8) -> u64 {
    let r = node.client.submit_commands(create_counter(party, seed)).await.unwrap().into_inner();
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    r.verdict_sequence
}

/// An external party's request, signed by its wallet's `keys`, applied.
async fn external_applies(node: &mut Node, party: &PartyId, keys: &[&SigningKey], seed: u8) -> u64 {
    let (_, r) = wallet::submit(&mut node.client, create_counter(party, seed), party, keys).await.unwrap();
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
    r.verdict_sequence
}

fn parameters(schemes: impl IntoIterator<Item = SigningScheme>) -> Mapping {
    Mapping::DomainParameters { ledger_time_tolerance_micros: DEFAULT_LEDGER_TIME_TOLERANCE_MICROS,
        reconciliation_interval_secs: altcanton_model::topology::DEFAULT_RECONCILIATION_INTERVAL_SECS,
        signing_schemes: schemes.into_iter().collect() }
}

/// **Acceptance criteria 2 and 3's last clause.** In order: p1, a member on Ed25519, creates
/// the local party alice; carol and dave are external parties on Ed25519; all three commit. The
/// domain accepts ML-DSA-65 and p1 rotates to it, restarting with its new key; carol rotates;
/// dave does not; the topology key rotates; p1, under its new key, still replaces alice's
/// hosting, which needs alice's owner when it changes nothing. Ed25519 is retired, and alice's
/// and carol's requests still commit, each request, confirmation and verdict now signed with
/// ML-DSA-65, also after p1 restarts again. Carol's old key no longer signs for her, and dave,
/// left on the retired scheme, can no longer submit.
///
/// The ML-DSA-65 keys here sign deterministically (`ml_dsa_member_key`), so a failure
/// reproduces; a node's hedged signing verifies the same way, which `signature.rs` tests.
#[tokio::test(flavor = "multi_thread")]
async fn a_domain_moves_from_ed25519_to_ml_dsa_65_and_keeps_committing() {
    let server = TestServer::start().await;
    let store = server.database(NODE).await;
    ParticipantStore::connect(NODE, &store).await.unwrap().bootstrap().await.unwrap();

    let (topology_old, topology_new) = (member_key("topology"), ml_dsa_member_key("topology"));
    let (p1_old, p1_new) = (member_key(NODE), ml_dsa_member_key(NODE));
    let (carol_old, carol_new) = (member_key("carol's wallet"), ml_dsa_member_key("carol's wallet"));
    let dave_key = member_key("dave's wallet");
    assert_eq!((topology_new.scheme(), p1_new.scheme(), carol_new.scheme()),
        (SigningScheme::MlDsa65, SigningScheme::MlDsa65, SigningScheme::MlDsa65));
    let genesis_key = topology_old.public_key().clone();
    let url = start_domain(topology_old, topology_new.clone()).await;
    let mut node = start_node(&url, &store, &genesis_key, p1_old.clone()).await;

    // On Ed25519: p1, its vetting, alice created by p1, and carol, external.
    let alice = PartyId::with_fingerprint("alice", p1_old.public_key());
    let carol = PartyId::with_fingerprint("carol", carol_old.public_key());
    let dave = PartyId::with_fingerprint("dave", dave_key.public_key());
    order(&url, &node, Mapping::Member { id: NODE.into(), key: Some(p1_old.public_key().clone()) }, &[&p1_old]).await;
    order(&url, &node, Mapping::VettedPackage { participant: NODE.into(), module: "counter".into(),
        package: altcanton_execution::testing::fixture_package("counter"),
        version: altcanton_execution::testing::fixture_version("counter"),
        source: altcanton_execution::testing::fixture_source("counter") }, &[&p1_old]).await;
    order(&url, &node, Mapping::single_host(alice.clone(), NODE), &[&p1_old]).await;
    order(&url, &node, Mapping::PartyKey { party: carol.clone(),
        keys: PartyKeys::single(carol_old.public_key().clone()) }, &[&carol_old]).await;
    order(&url, &node, Mapping::single_host(carol.clone(), NODE), &[&carol_old, &p1_old]).await;
    order(&url, &node, Mapping::PartyKey { party: dave.clone(),
        keys: PartyKeys::single(dave_key.public_key().clone()) }, &[&dave_key]).await;
    order(&url, &node, Mapping::single_host(dave.clone(), NODE), &[&dave_key, &p1_old]).await;
    local_applies(&mut node, &alice, 1).await;
    external_applies(&mut node, &carol, &[&carol_old], 2).await;
    external_applies(&mut node, &dave, &[&dave_key], 6).await;

    // The domain accepts ML-DSA-65 beside Ed25519.
    let mut both = default_signing_schemes();
    both.insert(SigningScheme::MlDsa65);
    order(&url, &node, parameters(both), &[]).await;

    // p1 rotates, with its old key's and its new key's consent, and restarts on the new key.
    order(&url, &node, Mapping::Member { id: NODE.into(), key: Some(p1_new.public_key().clone()) },
        &[&p1_old, &p1_new]).await;
    drop(node);
    let mut node = start_node(&url, &store, &genesis_key, p1_new.clone()).await;
    wait_until("the restarted p1 rebuilds its rotation", || node.topologies.read()[&dom()]
        .members(LATEST).get(NODE).cloned().flatten().as_ref() == Some(p1_new.public_key())).await;

    // Carol rotates: her current key's threshold and every new key consent.
    order(&url, &node, Mapping::PartyKey { party: carol.clone(),
        keys: PartyKeys::single(carol_new.public_key().clone()) }, &[&carol_old, &carol_new]).await;

    // The topology key rotates to the ML-DSA-65 key the synchronizer holds.
    order(&url, &node, Mapping::DomainKey { key: topology_new.public_key().clone() }, &[]).await;

    // p1 still owns alice under its new key: a replace that changes nothing needs her owner,
    // which is p1's current key, so the old one is refused and the new one accepted.
    let refused = order_remote(&url, None, None, Op::Replace, &Mapping::single_host(alice.clone(), NODE), &[&p1_old]).await
        .expect_err("p1's old key no longer consents for alice's owner");
    assert!(refused.to_string().contains(&format!("key {} co-signed, and this transaction does not ask it to",
        p1_old.public_key().fingerprint().to_hex())), "{refused}");
    order(&url, &node, Mapping::single_host(alice.clone(), NODE), &[&p1_new]).await;

    // Ed25519 is retired: no member key and no topology key uses it any more.
    order(&url, &node, parameters([SigningScheme::MlDsa65]), &[]).await;
    {
        let t = &node.topologies.read()[&dom()];
        assert_eq!(t.signing_schemes_latest(), BTreeSet::from([SigningScheme::MlDsa65]));
        assert_eq!(t.topology_key_latest(&genesis_key), *topology_new.public_key());
    }

    // And the ledger goes on: alice's request is p1's ML-DSA-65 signature, and its verdict the
    // new topology key's, or it does not apply.
    let at = local_applies(&mut node, &alice, 3).await;
    // A transaction's offset on this domain is the sequence its verdict settled at.
    let stored = query(&ParticipantStore::connect(NODE, &store).await.unwrap().inner, &format!(
        "SELECT offset FROM transaction WHERE offset = {at}")).await;
    assert_eq!(altcanton_store::script::rows(&stored).unwrap().len(), 1, "alice's transaction is stored");
    external_applies(&mut node, &carol, &[&carol_new], 4).await;

    // Dave, left on the retired scheme, can no longer submit: his key is refused for its scheme.
    let prepared = node.client.prepare(create_counter(&dave, 7)).await.unwrap().into_inner();
    let reviewed = wallet::review(&prepared).unwrap();
    let refused = node.client.execute(wallet::execute_request(&reviewed, &dave, &[&dave_key]).unwrap())
        .await.unwrap_err();
    assert_eq!(refused.code(), tonic::Code::InvalidArgument, "{}", refused.message());
    assert!(refused.message().contains(&format!("external submitter {}'s key is ed25519, which the domain does not accept", dave.0)),
        "{}", refused.message());

    // A restart after the retirement rebuilds the whole history, Ed25519 signatures from
    // before it included, and the node goes on committing.
    drop(node);
    let mut node = start_node(&url, &store, &genesis_key, p1_new.clone()).await;
    wait_until("the restarted p1 rebuilds the retirement", || node.topologies.read()[&dom()]
        .signing_schemes_latest() == BTreeSet::from([SigningScheme::MlDsa65])).await;
    local_applies(&mut node, &alice, 8).await;

    // Carol's retired key signs for her no more.
    let prepared = node.client.prepare(create_counter(&carol, 5)).await.unwrap().into_inner();
    let reviewed = wallet::review(&prepared).unwrap();
    let refused = node.client.execute(wallet::execute_request(&reviewed, &carol, &[&carol_old]).unwrap())
        .await.unwrap_err();
    assert_eq!(refused.code(), tonic::Code::InvalidArgument, "{}", refused.message());
    assert!(refused.message().contains(&format!("external submitter {} signed with a key that is not its own", carol.0)),
        "{}", refused.message());
}
