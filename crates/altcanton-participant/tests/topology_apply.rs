//! Piece 3 through the apply loop: a topology transaction arrives on the stream, the node folds
//! it, stores it beside the watermark, and a restarted node rebuilds it from the store (T10).
//! One SurrealDB server per test, so run with `-- --test-threads=1` like the rest of this crate.

use altcanton_chain::Delivery;
use altcanton_model::topology::{Mapping, Op, TopologyTransaction};
use altcanton_model::{DomainId, PartyId, Topology};
use altcanton_participant::run;
use altcanton_participant::topology::{Awaited, Topologies, TopologyOutcome, LATEST};
use altcanton_proto::topology::encode_topology_transaction_bytes;
use altcanton_proto::{Envelope, SequencedMessage};
use altcanton_sync::SequencerHandle;
use altcanton_validation::topology::{signing_hash, SignedTopologyTransaction};
use altcanton_view::{stored_topology, ParticipantStore};
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::time::Duration;
use altcanton_store::testing::TestServer;
use altcanton_store::StoreConfig;
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;

fn dom() -> DomainId { DomainId::default_domain() }

/// p1's own key, fixed so a party id can name it.
fn p1_key() -> Keypair { Keypair::new_from_array([21; 32]) }

/// A local party created on p1, `name::fingerprint` (K12).
fn party(name: &str) -> PartyId { PartyId::with_fingerprint(name, &altcanton_model::PublicKey::ed25519(p1_key().pubkey().to_bytes())) }

fn alice() -> PartyId { party("alice") }

async fn start_store() -> (TestServer, StoreConfig) {
    let server = TestServer::start().await;
    let uri = server.database("p1").await;
    let store = ParticipantStore::connect("p1", &uri).await.unwrap();
    store.bootstrap().await.unwrap();
    (server, uri)
}

/// One topology transaction, signed for the default domain by `key` and co-signed by `co`.
fn signed(key: &Keypair, co: &[&Keypair], op: Op, serial: u32, mapping: Mapping) -> Vec<u8> {
    let tx = TopologyTransaction { op, serial, mapping };
    let hash = signing_hash(&dom(), &tx);
    let signature = altcanton_validation::signature::sign(&altcanton_validation::topology::SigningKey::from_bytes(key.secret_bytes()), &hash);
    let co_signatures = co.iter().map(|k| altcanton_validation::signature::sign(&altcanton_validation::topology::SigningKey::from_bytes(k.secret_bytes()), &hash)).collect();
    encode_topology_transaction_bytes(&SignedTopologyTransaction { tx, signature: Some(signature), co_signatures })
}

fn delivery(sequence: u64, envelope: Envelope) -> Result<Delivery, tonic::Status> {
    Ok(Delivery {
        message: SequencedMessage { sequence, sender: "synchronizer".into(), envelopes: vec![envelope],
            domain: "default".into(), nullifiers: vec![], release: None,
            record_time: 0 },
        cursor: None, root: None,
    })
}

/// An apply loop over a channel the test feeds, checking topology against `key`. The sender
/// comes back so the test decides when the stream ends.
async fn start_loop(uri: &StoreConfig, key: altcanton_model::PublicKey, topologies: Topologies)
    -> mpsc::Sender<Result<Delivery, tonic::Status>>
{
    let store = ParticipantStore::connect("p1", uri).await.unwrap();
    let (tx, rx) = mpsc::channel(16);
    let mut routes = run::default_route("mediator".to_string(), SequencerHandle::spawn(16), altcanton_validation::testing::topology_public(), altcanton_validation::testing::signer("p1"));
    routes.values_mut().for_each(|r| r.topology_key = key.clone());
    let (outcomes, _) = tokio::sync::broadcast::channel(16);
    tokio::spawn(run::apply_stream(vec![(dom(), ReceiverStream::new(rx))], store, "p1".to_string(),
        routes, vec![], outcomes, Duration::from_secs(30), topologies));
    tx
}

async fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    for _ in 0..600 {
        if done() { return; }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("timed out waiting until {what}");
}

/// **A hosting takes effect from the sequence after its own (T2), a refused transaction moves
/// nothing and is stored nowhere (T11), and a restarted node rebuilds the rest (T10).**
///
/// Five topology deliveries, then one with nothing in it. Two are accepted: p1 as a member at 0, and alice on p1 at 1. Three are
/// refused, each by a different rule: bob's hosting is signed by another key, carol's is
/// addressed rather than broadcast, and removing p1 would orphan alice.
#[tokio::test(flavor = "multi_thread")]
async fn a_node_folds_stores_and_rebuilds_its_topology() {
    let (_container, uri) = start_store().await;
    let key = Keypair::new();
    let stranger = Keypair::new();
    // Piece 5: p1's own key consents to its admission and to every hosting on it.
    let p1_key = p1_key();
    let p1 = || Mapping::Member { id: "p1".into(), key: Some(altcanton_model::PublicKey::ed25519(p1_key.pubkey().to_bytes())) };
    let hosting = |name: &str| Mapping::single_host(party(name), "p1");

    let topologies = Topologies::from_genesis([(dom(), Topology::genesis())]);
    let feed = start_loop(&uri, altcanton_model::PublicKey::ed25519(key.pubkey().to_bytes()), topologies.clone()).await;
    for d in [
        delivery(0, Envelope::broadcast(signed(&key, &[&p1_key], Op::Replace, 1, p1()))),
        delivery(1, Envelope::broadcast(signed(&key, &[&p1_key], Op::Replace, 1, hosting("alice")))),
        delivery(2, Envelope::broadcast(signed(&stranger, &[&p1_key], Op::Replace, 1, hosting("bob")))),
        delivery(3, Envelope::to(vec!["p1".into()], signed(&key, &[&p1_key], Op::Replace, 1, hosting("carol")))),
        delivery(4, Envelope::broadcast(signed(&key, &[], Op::Remove, 2, p1()))),
    ] {
        feed.send(d).await.unwrap();
    }
    // And one delivery with no topology in it, which still moves `seen` below.
    for d in [Ok(Delivery { message: SequencedMessage { sequence: 5, sender: "synchronizer".into(),
        envelopes: vec![], domain: "default".into(), nullifiers: vec![], release: None,
            record_time: 0 },
        cursor: None, root: None })]
    {
        feed.send(d).await.unwrap();
    }
    let reader = ParticipantStore::connect("p1", &uri).await.unwrap();
    for _ in 0..600 {
        if reader.applied_seq(&dom()).await.unwrap() >= 5 { break; }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(reader.applied_seq(&dom()).await.unwrap(), 5, "every refusal still moves the watermark");

    assert_eq!(topologies.hosts(&dom(), &alice(), 1), None, "ordered at 1, so not yet at 1");
    assert_eq!(topologies.hosts(&dom(), &alice(), 2).as_deref(), Some("p1"));
    assert_eq!(topologies.hosts(&dom(), &party("bob"), LATEST), None, "another key signed it");
    assert_eq!(topologies.hosts(&dom(), &party("carol"), LATEST), None, "it was not broadcast");
    assert!(topologies.read()[&dom()].members(LATEST).contains_key("p1"), "p1 hosts alice, so it stays");

    // Piece 3's chain half waits on this: every delivery moves it, topology or not, refused or
    // not, so the state at 6 is final and the state at 7 is not yet.
    assert_eq!(topologies.seen(&dom()), Some(5));
    let members = topologies.members(&dom());
    assert!(members.ready(6) && !members.ready(7));

    let stored = stored_topology(&reader, &dom()).await.unwrap();
    assert_eq!(stored.len(), 2, "only the two accepted transactions are stored: {stored:?}");

    // A second loop on the same store, from an empty genesis: everything it hosts it reads back.
    drop(feed);
    let restarted = Topologies::from_genesis([(dom(), Topology::genesis())]);
    let _feed = start_loop(&uri, altcanton_model::PublicKey::ed25519(key.pubkey().to_bytes()), restarted.clone()).await;
    wait_until("the restarted node rebuilds alice's hosting",
        || restarted.hosts(&dom(), &alice(), LATEST).is_some()).await;
    assert_eq!(restarted.hosts(&dom(), &alice(), 1), None, "the rebuild keeps the sequence it took effect");
    assert_eq!(restarted.hosts(&dom(), &alice(), 2).as_deref(), Some("p1"));
    // The rebuild resumes the watermark, so a resumed reader waits for nothing.
    wait_until("the restarted node resumes its watermark", || restarted.seen(&dom()) == Some(5)).await;
}

/// One topology transaction for the default domain, co-signed by `co` and not signed by the
/// topology key: an owner's mapping its owners order themselves (#315 R1).
fn owners_only(co: &[&Keypair], op: Op, serial: u32, mapping: Mapping) -> Vec<u8> {
    let tx = TopologyTransaction { op, serial, mapping };
    let hash = signing_hash(&dom(), &tx);
    let co_signatures = co.iter().map(|k| altcanton_validation::signature::sign(&altcanton_validation::topology::SigningKey::from_bytes(k.secret_bytes()), &hash)).collect();
    encode_topology_transaction_bytes(&SignedTopologyTransaction { tx, signature: None, co_signatures })
}

fn delivery_of(sequence: u64, envelopes: Vec<Envelope>) -> Result<Delivery, tonic::Status> {
    Ok(Delivery {
        message: SequencedMessage { sequence, sender: "p1".into(), envelopes, domain: "default".into(),
            nullifiers: vec![], release: None, record_time: 0 },
        cursor: None, root: None,
    })
}

/// **#315 R1 through the apply loop.** A hosting with no topology signature folds on its owner's
/// consent, is stored without one and rebuilt after a restart; a member without one is refused;
/// and a topology transaction broadcast beside anything else is refused (it must travel alone),
/// while one beside an envelope addressed elsewhere still folds, because only broadcast
/// envelopes reach every node alike.
#[tokio::test(flavor = "multi_thread")]
async fn an_owners_hosting_folds_unsigned_and_topology_travels_alone() {
    let (_container, uri) = start_store().await;
    let key = Keypair::new();
    let p1_key = p1_key();
    let p2_key = Keypair::new();
    let member = |id: &str, k: &Keypair| Mapping::Member { id: id.into(),
        key: Some(altcanton_model::PublicKey::ed25519(k.pubkey().to_bytes())) };
    let hosting = |name: &str| Mapping::single_host(party(name), "p1");
    let topologies = Topologies::from_genesis([(dom(), Topology::genesis())]);
    let feed = start_loop(&uri, altcanton_model::PublicKey::ed25519(key.pubkey().to_bytes()), topologies.clone()).await;
    for d in [
        delivery(0, Envelope::broadcast(signed(&key, &[&p1_key], Op::Replace, 1, member("p1", &p1_key)))),
        delivery_of(1, vec![Envelope::broadcast(owners_only(&[&p1_key], Op::Replace, 1, hosting("dave")))]),
        delivery_of(2, vec![Envelope::broadcast(owners_only(&[&p1_key], Op::Replace, 1, hosting("erin"))),
            Envelope::broadcast(b"not topology".to_vec())]),
        delivery_of(3, vec![Envelope::broadcast(owners_only(&[&p1_key], Op::Replace, 1, hosting("frank"))),
            Envelope::to(vec!["p1".into()], b"not topology either".to_vec())]),
        delivery_of(4, vec![Envelope::broadcast(owners_only(&[&p2_key], Op::Replace, 1, member("p2", &p2_key)))]),
    ] {
        feed.send(d).await.unwrap();
    }
    wait_until("the node reads sequence 4", || topologies.seen(&dom()) == Some(4)).await;
    assert_eq!(topologies.hosts(&dom(), &party("dave"), LATEST).as_deref(), Some("p1"), "its owner's consent is enough");
    assert_eq!(topologies.hosts(&dom(), &party("erin"), LATEST), None, "broadcast beside another envelope");
    assert_eq!(topologies.hosts(&dom(), &party("frank"), LATEST).as_deref(), Some("p1"),
        "an addressed envelope does not count");
    assert!(!topologies.read()[&dom()].members(LATEST).contains_key("p2"), "a member needs the topology key");

    let reader = ParticipantStore::connect("p1", &uri).await.unwrap();
    let stored = stored_topology(&reader, &dom()).await.unwrap();
    assert_eq!(stored.len(), 3, "p1, dave and frank: {stored:?}");
    assert!(stored[0].1.signature.is_some() && stored[1].1.signature.is_none());

    drop(feed);
    let restarted = Topologies::from_genesis([(dom(), Topology::genesis())]);
    let _feed = start_loop(&uri, altcanton_model::PublicKey::ed25519(key.pubkey().to_bytes()), restarted.clone()).await;
    wait_until("the restarted node rebuilds dave's hosting",
        || restarted.hosts(&dom(), &party("dave"), LATEST).is_some()).await;
    assert_eq!(restarted.hosts(&dom(), &party("frank"), LATEST).as_deref(), Some("p1"));
}

/// **#430: a topology transaction in an addressed envelope is discarded, and the rest of its
/// message is read.** p2 orders one message: a hosting addressed to p1 alone, beside a broadcast
/// commitment for p1 (which every node receives, and which carries no topology). Before the fix,
/// p1 alone read only the hosting and dropped the commitment the other nodes read. Now p1 folds
/// nothing and stores the commitment, as a node the hosting never reached would. Then a broadcast
/// hosting beside an addressed one: only the broadcast one folds, and both report an outcome.
/// Last, a message refused for mixing, with an addressed hosting too: both report their refusal.
#[tokio::test(flavor = "multi_thread")]
async fn an_addressed_topology_envelope_never_hides_a_broadcast() {
    use altcanton_validation::commitment::AcsCommitment;
    let (_container, uri) = start_store().await;
    let key = Keypair::new();
    let p1_key = p1_key();
    let p2_key = Keypair::new();
    let member = |id: &str, k: &Keypair| Mapping::Member { id: id.into(),
        key: Some(altcanton_model::PublicKey::ed25519(k.pubkey().to_bytes())) };
    let hosting = |name: &str| Mapping::single_host(party(name), "p1");
    let topologies = Topologies::from_genesis([(dom(), Topology::genesis())]);
    let feed = start_loop(&uri, altcanton_model::PublicKey::ed25519(key.pubkey().to_bytes()), topologies.clone()).await;

    let mut commitment = AcsCommitment { domain: dom(), sender: "p2".into(), counter_participant: "p1".into(),
        from_exclusive: 0, to_inclusive: 5_000_000, digest: altcanton_validation::Hash([7; 32]),
        signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([0; 32]), [0; 64]) };
    altcanton_validation::signature::sign_commitment(
        &altcanton_validation::topology::SigningKey::from_bytes(p2_key.secret_bytes()), &mut commitment);
    let mixed = Ok(Delivery {
        message: SequencedMessage { sequence: 2, sender: "p2".into(), domain: "default".into(),
            envelopes: vec![
                Envelope::to(vec!["p1".into()],
                    signed(&key, &[&p1_key], Op::Replace, 1, hosting("grace"))),
                Envelope::broadcast(altcanton_proto::commitment::encode_acs_commitment_bytes(&commitment)),
            ],
            nullifiers: vec![], release: None, record_time: 10_000_000 },
        cursor: None, root: None,
    });
    // Sequence 3: a broadcast hosting beside an addressed one. The broadcast one folds; the
    // addressed one is refused, and a caller waiting on either hears its outcome (#315 R3).
    let both = Ok(Delivery {
        message: SequencedMessage { sequence: 3, sender: "p2".into(), domain: "default".into(),
            envelopes: vec![
                Envelope::broadcast(signed(&key, &[&p1_key], Op::Replace, 1, hosting("henry"))),
                Envelope::to(vec!["p1".into()], signed(&key, &[&p1_key], Op::Replace, 1, hosting("ivy"))),
            ],
            nullifiers: vec![], release: None, record_time: 10_000_001 },
        cursor: None, root: None,
    });
    // Sequence 4: a broadcast hosting beside a broadcast that is not topology, refused for
    // mixing, and an addressed hosting, refused as not a broadcast. Both report their outcome.
    let refused = Ok(Delivery {
        message: SequencedMessage { sequence: 4, sender: "p2".into(), domain: "default".into(),
            envelopes: vec![
                Envelope::broadcast(signed(&key, &[&p1_key], Op::Replace, 1, hosting("jack"))),
                Envelope::broadcast(b"not topology".to_vec()),
                Envelope::to(vec!["p1".into()], signed(&key, &[&p1_key], Op::Replace, 1, hosting("kate"))),
            ],
            nullifiers: vec![], release: None, record_time: 10_000_002 },
        cursor: None, root: None,
    });
    for d in [
        delivery(0, Envelope::broadcast(signed(&key, &[&p1_key], Op::Replace, 1, member("p1", &p1_key)))),
        delivery(1, Envelope::broadcast(signed(&key, &[&p2_key], Op::Replace, 1, member("p2", &p2_key)))),
        mixed,
        both,
        refused,
    ] {
        feed.send(d).await.unwrap();
    }
    let reader = ParticipantStore::connect("p1", &uri).await.unwrap();
    wait_until("the node reads sequence 4", || topologies.seen(&dom()) == Some(4)).await;
    for _ in 0..600 {
        if reader.applied_seq(&dom()).await.unwrap() >= 4 { break; }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(reader.applied_seq(&dom()).await.unwrap(), 4);
    assert!(topologies.read()[&dom()].members(LATEST).contains_key("p2"), "the control: p2 is a member");
    assert_eq!(topologies.hosts(&dom(), &party("grace"), LATEST), None, "an addressed topology transaction never folds");
    assert_eq!(topologies.hosts(&dom(), &party("henry"), LATEST).as_deref(), Some("p1"), "a broadcast one beside it does");
    assert_eq!(topologies.hosts(&dom(), &party("ivy"), LATEST), None);
    let stored = stored_topology(&reader, &dom()).await.unwrap();
    assert_eq!(stored.len(), 3, "p1, p2 and henry only: {stored:?}");
    let received = altcanton_view::commitment::received(&reader.inner, &dom()).await.unwrap();
    assert_eq!(received.len(), 1, "p1 reads the broadcast every other node reads: {received:?}");

    let outcome = |seq: u64, name: &str| {
        let tx = TopologyTransaction { op: Op::Replace, serial: 1, mapping: hosting(name) };
        let topologies = topologies.clone();
        async move { topologies.await_outcome(&dom(), seq, &tx, Duration::from_secs(5)).await }
    };
    let not_broadcast = Awaited::Outcome(TopologyOutcome::Refused("a topology transaction must be a broadcast".into()));
    assert_eq!(outcome(2, "grace").await, not_broadcast);
    assert_eq!(outcome(3, "henry").await, Awaited::Outcome(TopologyOutcome::Folded));
    assert_eq!(outcome(3, "ivy").await, not_broadcast);
    assert_eq!(outcome(4, "jack").await,
        Awaited::Outcome(TopologyOutcome::Refused("a topology transaction must travel alone".into())));
    assert_eq!(outcome(4, "kate").await, not_broadcast);
    assert_eq!(topologies.hosts(&dom(), &party("jack"), LATEST), None);
}

/// **#315 R16 at the confirmer.** p2 vets the counter package at a version it is not, and sends a
/// request: p1 re-runs it with p2's choice of build but at p1's own version of it, so p2's wrong
/// claim binds only p2, and a third member's claim reaches nobody. The interpreter is the one the
/// apply loop builds (`run::confirmer_interpreter`), so a create through it shows which version won.
#[tokio::test]
async fn a_confirmer_runs_each_package_at_its_own_vettings_version() {
    use altcanton_execution::testing::{fixture_package, fixture_source, fixture_version};
    let v = |s: &str| altcanton_model::schema::Version::parse(s).unwrap();
    let package = fixture_package("counter");
    let t = altcanton_validation::testing::keyed(Topology::parse("alice=p1,bob=p2,carol=p3").unwrap())
        .with_vetting("p1", "counter", package, fixture_version("counter"), fixture_source("counter"))
        .with_vetting("p2", "counter", package, v("9.0.0"), fixture_source("counter"))
        .with_vetting("p3", "counter", package, v("7.0.0"), fixture_source("counter"));
    let components = altcanton_execution::host::Packages::from(vec![("counter".to_string(), std::path::PathBuf::from(
        concat!(env!("CARGO_MANIFEST_DIR"), "/../altcanton-execution/tests/fixtures/counter.wasm")))]);
    let create = |node: &'static str, t: Topology| {
        let components = components.clone();
        async move {
            run::confirmer_interpreter(&components, &t, node, "p2", 1, 0)
                .run_create_command(vec![PartyId("bob".into())], altcanton_model::Seed([7; 32]),
                    &altcanton_model::CodeRef::new("counter", "Counter"),
                    altcanton_model::fm!{"owner" => altcanton_model::Value::Party("bob".into()), "count" => 0i64})
                .await
        }
    };
    create("p1", t.clone()).await.expect("p1 runs p2's build at p1's own version");
    // The control: the same request at p2's own claim fails, so the line above measures the pin.
    assert!(create("p2", t.clone()).await.is_err(), "p2's wrong version binds p2");
    assert!(create("p3", t).await.is_err(), "and p3's binds p3");
}
