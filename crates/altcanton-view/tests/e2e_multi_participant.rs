//! End-to-end proof of the 3b claim: the ledger is the union of per-participant
//! projections. One real tonic sequencer orders four transactions; two
//! participants, each with its OWN Neo4j database, apply what their parties
//! witness. The two stores end up holding different graphs, neither holds the
//! whole ledger, and no contract is active in one store and archived in the
//! other.

use altcanton_model::fm;
use altcanton_model::transaction::{Action, Create, Exercise, Transaction};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId, Seed, Topology};
use altcanton_proto::{
    codec, Envelope, SequencedMessage, SequencerClient, SequencerServer, SubmitRequest,
    SubscribeRequest,
};
use altcanton_sync::{SequencerHandle, SequencerService};
use altcanton_view::{apply_sequenced, ApplyOutcome, ParticipantStore};
use testcontainers_modules::{neo4j::Neo4j, testcontainers::runners::AsyncRunner};
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::Server;

/// The domain a node runs when its configuration names none, which is every
/// node these tests start.
fn dom() -> altcanton_model::DomainId { altcanton_model::DomainId::default_domain() }

async fn start_sequencer() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = SequencerHandle::spawn(1024);
    let svc = SequencerService::new(handle, Topology::parse("alice=alice-node,bob=bob-node").unwrap());
    tokio::spawn(async move {
        Server::builder()
            .add_service(SequencerServer::new(svc))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    format!("http://{addr}")
}

/// One participant's own Neo4j database. The container handle is returned so the
/// caller keeps it alive for the length of the test.
async fn start_store(node: &str) -> (impl Sized, ParticipantStore) {
    let container = Neo4j::default().with_password("password").start().await.unwrap();
    let uri = format!("neo4j://127.0.0.1:{}", container.get_host_port_ipv4(7687).await.unwrap());
    let store = ParticipantStore::connect(node, &uri, "neo4j", "password").await.unwrap();
    store.bootstrap().await.unwrap();
    (container, store)
}

/// Drain `n` messages and apply each one, mirroring the participant's serial
/// worker (`altcanton-participant::run`).
async fn drain_and_apply(
    stream: &mut tonic::Streaming<SequencedMessage>,
    store: &ParticipantStore,
    parties: &[PartyId],
    n: usize,
) {
    for _ in 0..n {
        let msg = stream.message().await.unwrap().expect("stream ended early");
        let tx = codec::decode_bytes(&msg.envelopes[0].payload).unwrap();
        let outcome = apply_sequenced(store, &dom(), msg.sequence, &tx, parties).await.unwrap();
        assert!(
            matches!(outcome, ApplyOutcome::Applied | ApplyOutcome::Skipped),
            "seq {} was rejected in a conflict-free stream",
            msg.sequence
        );
    }
}

/// `Some(true)` when the participant holds `cid` and it is active, `Some(false)`
/// when it holds it archived, `None` when the participant never saw it.
async fn status(store: &ParticipantStore, cid: &str) -> Option<bool> {
    let mut r = store.inner.graph.execute(
        neo4rs::query("MATCH (c:Created {contract_id:$cid}) RETURN NOT EXISTS { (c)<-[:CONSUMES]-() } AS active")
            .param("cid", cid)).await.unwrap();
    match r.next().await.unwrap() {
        Some(row) => Some(row.get::<bool>("active").unwrap()),
        None => None,
    }
}

async fn count_label(store: &ParticipantStore, label: &str) -> i64 {
    let mut r = store.inner.graph
        .execute(neo4rs::query(&format!("MATCH (n:{label}) RETURN count(n) AS c")))
        .await.unwrap();
    r.next().await.unwrap().unwrap().get::<i64>("c").unwrap()
}

fn create_c0() -> Transaction {
    Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("c0".into()),
            code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())),
            observers: vec![PartyId("bob".into())],
            arguments: fm!{"amount" => 42i64},
        })],
    }
}

fn create_c1_private() -> Transaction {
    Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId("c1".into()),
            code_ref: CodeRef::new("m", "Private"),
            signatories: NonEmpty::one(PartyId("alice".into())),
            observers: vec![],
            arguments: fm!{"amount" => 7i64},
        })],
    }
}

fn archive(cid: &str) -> Transaction {
    Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Exercise(Exercise {
            target: ContractId(cid.into()),
            choice: "Archive".into(),
            actors: NonEmpty::one(PartyId("alice".into())),
            choice_observers: vec![],
            argument: fm!{},
            consuming: true,
            consequences: vec![],
        })],
    }
}

#[tokio::test]
async fn two_participants_build_different_views_of_one_ordered_stream() {
    let addr = start_sequencer().await;
    let (_alice_container, alice_store) = start_store("alice-node").await;
    let (_bob_container, bob_store) = start_store("bob-node").await;

    // Both subscribe before anything is submitted. Delivery is live-only, and
    // registration completes before Subscribe returns, so neither misses a message.
    let mut ca = SequencerClient::connect(addr.clone()).await.unwrap();
    let mut cb = SequencerClient::connect(addr.clone()).await.unwrap();
    let mut alice_stream = ca
        .subscribe(SubscribeRequest { subscriber: "alice-node".into(), parties: vec!["alice".into()] })
        .await.unwrap().into_inner();
    let mut bob_stream = cb
        .subscribe(SubscribeRequest { subscriber: "bob-node".into(), parties: vec!["bob".into()] })
        .await.unwrap().into_inner();

    // A third client submits four transactions. c0 is shared: alice signs it and
    // bob observes it. c1 is alice's alone. Both are then archived.
    let mut submitter = SequencerClient::connect(addr).await.unwrap();
    for (expected, tx) in [
        (0u64, create_c0()),
        (1u64, create_c1_private()),
        (2u64, archive("c0")),
        (3u64, archive("c1")),
    ] {
        let resp = submitter.submit(SubmitRequest {
            sender: "submitter".into(),
            envelopes: vec![Envelope::broadcast(codec::encode_bytes(&tx))],
        }).await.unwrap().into_inner();
        assert_eq!(resp.sequence, expected);
    }

    drain_and_apply(&mut alice_stream, &alice_store, &[PartyId("alice".into())], 4).await;
    drain_and_apply(&mut bob_stream, &bob_store, &[PartyId("bob".into())], 4).await;

    // Stakeholder-completeness. Alice signs both contracts and sees the whole
    // history of each, so both of her copies are archived.
    assert_eq!(status(&alice_store, "c0").await, Some(false));
    assert_eq!(status(&alice_store, "c1").await, Some(false));

    // Bob observes c0, and a consuming exercise informs the target's
    // stakeholders — signatories and observers alike. So bob sees c0's create
    // and its archival, and his copy agrees with alice's. Without that rule he
    // would hold c0 active for ever and the union below would contain one
    // contract in two states.
    assert_eq!(status(&bob_store, "c0").await, Some(false));
    assert_eq!(count_label(&bob_store, "Exercised").await, 1);

    // Privacy. Bob is not a stakeholder of c1, so he sees neither its creation
    // nor its archival, and the two stores genuinely differ.
    assert_eq!(status(&bob_store, "c1").await, None);
    assert_eq!(count_label(&alice_store, "Created").await, 2);
    assert_eq!(count_label(&alice_store, "Exercised").await, 2);
    assert_eq!(count_label(&bob_store, "Created").await, 1);

    // Union = the virtual ledger. Every action is witnessed by someone, so the
    // two stores together reconstruct all four transactions, and neither holds
    // them alone. No contract is active in one store and archived in the other.
    assert_eq!(count_label(&alice_store, "Transaction").await, 4);
    assert_eq!(count_label(&bob_store, "Transaction").await, 2);

    // Both participants processed the same ordered stream to the same point.
    assert_eq!(alice_store.applied_seq(&dom()).await.unwrap(), 3);
    assert_eq!(bob_store.applied_seq(&dom()).await.unwrap(), 3);
}
