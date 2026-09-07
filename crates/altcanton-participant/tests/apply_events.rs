//! What the apply loop says about each sequence it handles.
//!
//! This is the correlation machinery sub-project 3d needs. A verdict is
//! aggregated from several participants, so reconstructing a wrong one means
//! knowing which node said what about which sequence. The `participant` span
//! carries the node and every event carries the sequence.
//!
//! Needs Docker. One test in this file on purpose: `set_global_default` takes
//! effect once per process, and a second test here would share this buffer.

use altcanton_model::fm;
use altcanton_model::transaction::{Action, Create, Transaction};
use altcanton_model::{CodeRef, ContractId, NonEmpty, PartyId, Seed, Topology};
use altcanton_participant::{client, run};
use altcanton_proto::{codec, Envelope, SequencerServer};
use altcanton_sync::{SequencerHandle, SequencerService};
use altcanton_view::ParticipantStore;
use std::io::Write;
use std::sync::{Arc, Mutex};
use testcontainers_modules::neo4j::{Neo4j, Neo4jImage};
use testcontainers_modules::testcontainers::{runners::AsyncRunner, ContainerAsync};
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::Server;

/// A writer the test can read back. `tracing_subscriber` accepts any
/// `Fn() -> impl Write` as its writer factory, so a clone per event is enough.
#[derive(Clone)]
struct Buffer(Arc<Mutex<Vec<u8>>>);

impl Write for Buffer {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().write(bytes)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn events(buffer: &Buffer) -> Vec<serde_json::Value> {
    let captured = String::from_utf8(buffer.0.lock().unwrap().clone()).unwrap();
    captured
        .lines()
        .map(|line| serde_json::from_str(line).expect("every line is one JSON object"))
        .collect()
}

fn with_message<'a>(events: &'a [serde_json::Value], message: &str) -> Vec<&'a serde_json::Value> {
    events.iter().filter(|e| e["fields"]["message"] == message).collect()
}

async fn start_sequencer() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = SequencerHandle::spawn(1024);
    let svc = SequencerService::new(handle, Topology::parse("alice=p1").unwrap());
    tokio::spawn(async move {
        Server::builder()
            .add_service(SequencerServer::new(svc))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    format!("http://{addr}")
}

async fn start_store() -> (ContainerAsync<Neo4jImage>, ParticipantStore) {
    let container = Neo4j::default().with_password("password").start().await.unwrap();
    let uri = format!("neo4j://127.0.0.1:{}", container.get_host_port_ipv4(7687).await.unwrap());
    let store = ParticipantStore::connect("p1", &uri, "neo4j", "password").await.unwrap();
    store.bootstrap().await.unwrap();
    (container, store)
}

fn a_create(cid: &str) -> Transaction {
    Transaction {
        seed: Seed::ZERO,
        submitters: vec![PartyId("alice".into())],
        roots: vec![Action::Create(Create {
            contract_id: ContractId(cid.into()),
            code_ref: CodeRef::new("m", "T"),
            signatories: NonEmpty::one(PartyId("alice".into())),
            observers: vec![],
            arguments: fm! {"amount" => 1i64},
        })],
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_apply_loop_names_the_node_the_sequence_and_the_reason() {
    let buffer = Buffer(Arc::new(Mutex::new(Vec::new())));
    let writer = buffer.clone();
    // Scoped to this project's targets rather than a bare max level. These
    // assertions match on `fields.message` alone, so an unscoped capture would be
    // correct only for as long as no dependency emits an event by the same name.
    // It also keeps the buffer small: bollard, hyper, h2, tonic, neo4rs and a
    // wasmtime compile all run under this subscriber.
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_current_span(true)
        .with_span_list(true)
        .with_env_filter(tracing_subscriber::EnvFilter::new(
            "altcanton_sync=debug,altcanton_participant=debug,altcanton_view=debug",
        ))
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap();

    let addr = start_sequencer().await;
    let (_container, store) = start_store().await;
    let (outcomes, mut rx) = tokio::sync::broadcast::channel(16);
    let mut c = client::connect(addr).await.unwrap();
    let stream = run::subscribe(&mut c, "p1", &["alice".to_string()]).await.unwrap();
    let _loop_handle = tokio::spawn(run::apply_stream(
        stream,
        store,
        "p1".to_string(),
        vec![PartyId("alice".into())],
        "mediator".to_string(),
        // No components: this test feeds the loop transaction bytes, which the
        // confirmation path rejects at decode and never re-interprets.
        Vec::new(),
        c.clone(),
        outcomes,
    ));

    // seq 0 applies: alice signs it and alice submits it.
    client::submit(
        &mut c,
        "p1".into(),
        vec![Envelope::broadcast(codec::encode_bytes(&a_create("c0")))],
    )
    .await
    .unwrap();

    // seq 1 does not decode. That is a sender's fault rather than this node's, and
    // the loop must carry on — it publishes no outcome, which is why the wait below
    // counts two, not three.
    //
    // It goes here rather than last on purpose. A watermark that does not account
    // for this sequence leaves the next one looking like a missed delivery, and the
    // node stops for good. Submitted last, this test could not see that.
    client::submit(&mut c, "p1".into(), vec![Envelope::broadcast(vec![0xff, 0xff, 0xff])])
        .await
        .unwrap();

    // seq 2 is rejected at the root-authorization gate: alice signs it, bob submits
    // it, and alice witnesses it as a signatory. It arrives after the undecodable
    // one, so it only reaches the gate if the loop survived that.
    let mut unauthorized = a_create("c1");
    unauthorized.submitters = vec![PartyId("bob".into())];
    client::submit(
        &mut c,
        "p1".into(),
        vec![Envelope::broadcast(codec::encode_bytes(&unauthorized))],
    )
    .await
    .unwrap();

    // Read both verdicts off the broadcast before reading the buffer, so the events
    // are written by the time this asserts on them.
    for _ in 0..2 {
        tokio::time::timeout(std::time::Duration::from_secs(60), rx.recv())
            .await
            .expect("the apply loop should report both sequences")
            .unwrap();
    }

    let first_pass = events(&buffer);

    let applied = with_message(&first_pass, "applied");
    assert_eq!(applied.len(), 1, "one event for the one applied sequence");
    assert_eq!(applied[0]["fields"]["seq"], 0);
    assert_eq!(applied[0]["span"]["name"], "participant");
    assert_eq!(
        applied[0]["fields"]["node"], "p1",
        "on the event, not only the span: a consumer that does not project span \
         fields onto events sees only fields"
    );
    assert_eq!(
        applied[0]["span"]["node"], "p1",
        "the demo runs two participants in one process, so an event must name its node"
    );

    let rejected = with_message(&first_pass, "rejected");
    assert_eq!(rejected.len(), 1, "one event for the one rejected sequence");
    assert_eq!(rejected[0]["fields"]["seq"], 2);
    assert_eq!(rejected[0]["level"], "WARN");
    assert_eq!(
        rejected[0]["fields"]["node"], "p1",
        "node is a field here as well as the span's, so the event stands alone"
    );
    assert!(
        rejected[0]["fields"]["reason"].as_str().is_some_and(|r| !r.is_empty()),
        "a rejection with no reason cannot be acted on: {:?}",
        rejected[0]
    );

    // The undecodable payload arrived between the two verdicts, so it is already in
    // the buffer. Read it again anyway, so a reordering of this test does not turn
    // the assertions below into a race.
    let after = tokio::time::timeout(std::time::Duration::from_secs(60), async {
        loop {
            let seen = events(&buffer);
            if !with_message(&seen, "undecodable payload").is_empty() {
                return seen;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the loop should report a payload it could not decode");

    let undecodable = with_message(&after, "undecodable payload");
    assert_eq!(undecodable.len(), 1);
    assert_eq!(undecodable[0]["level"], "WARN");
    assert_eq!(undecodable[0]["fields"]["node"], "p1");
    assert_eq!(undecodable[0]["fields"]["seq"], 1);
    assert!(
        undecodable[0]["fields"]["error"].as_str().is_some_and(|e| !e.is_empty()),
        "the decode failure is the whole content of this event: {:?}",
        undecodable[0]
    );
}
