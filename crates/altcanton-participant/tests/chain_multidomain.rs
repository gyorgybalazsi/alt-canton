//! Several synchronizers on the chain, end to end: one participant with a SurrealDB store reads two
//! counters on one validator through one apply worker, routes, reassigns, and resumes both domains
//! from their own cursors after a restart.
//!
//! Piece 2a's plan, branch 2a-2, Task 6, called for this test. **It joins the seventh test group**, which needs a `solana-test-validator` and Docker
//! at once:
//!
//! ```sh
//! cargo test -p altcanton-participant --test chain_resume --test chain_multidomain -- --ignored --test-threads=1
//! ```
//!
//! Each domain is an `altcanton_sync::testing::ChainDomain`: its own relay key, so its own counter
//! numbering from 0, with its own relay and mediator in this process.

use altcanton_chain::reader;
use altcanton_chain::solana::SolanaOrderer;
use altcanton_chain::testing::validator;
use altcanton_model::topology::{Mapping, Op};
use altcanton_model::{DomainId, PartyId};
use altcanton_participant::run::{self, Route};
use altcanton_participant::submission::{SubmissionService, SubmitRoute};
use altcanton_participant::topology::{Topologies, LATEST};
use altcanton_proto::participant::submission_client::SubmissionClient;
use altcanton_proto::participant::submission_server::SubmissionServer;
use altcanton_proto::participant::{command::Kind, Arguments, Command, CreateCommand, ExerciseCommand,
    HalfOutcome, Outcome, ReassignRequest, SubmitCommandsRequest, SubmitCommandsResponse};
use altcanton_proto::transaction as tx;
use altcanton_proto::Envelope;
use altcanton_sync::testing::{ChainDomain, Retention};
use altcanton_sync::topology::order_remote;
use altcanton_validation::topology::SigningKey;
use altcanton_view::ParticipantStore;
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use altcanton_store::testing::{count, strings, TestServer};
use altcanton_store::StoreConfig;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::{Channel, Server};

const NODE: &str = "alice-node";
const COUNTER_WASM: &str = concat!(env!("CARGO_MANIFEST_DIR"),
    "/../altcanton-execution/tests/fixtures/counter.wasm");

/// Two chain domains, one participant key, and the participant's store.
struct Net {
    domains: Vec<ChainDomain>,
    node_key: Keypair,
    uri: StoreConfig,
    /// A handle for assertions, never moved into an apply loop.
    store: ParticipantStore,
    _container: TestServer,
}

/// One run of the participant: the apply loop, the submission service and its client, and the
/// topologies the loop folds, which an orderer started outside the node reads its members from.
struct Node {
    apply: JoinHandle<String>,
    serving: JoinHandle<()>,
    client: SubmissionClient<Channel>,
    topologies: Topologies,
    /// Issue #315: the node's own party management, ordering on each domain's chain.
    admin: altcanton_participant::admin::PartyAdmin,
}

impl Node {
    /// Stop both tasks and wait until they have stopped. `abort()` is asynchronous.
    async fn stop(self) -> Topologies {
        self.apply.abort();
        self.serving.abort();
        let _ = self.apply.await;
        let _ = self.serving.await;
        self.topologies
    }
}

async fn net() -> Net {
    let v = validator().await;
    let node_key = Keypair::new();
    // Issue #200: both domains start, and the node's key is funded, at once.
    let node = node_key.pubkey();
    let (a, b, ()) = tokio::try_join!(
        // Domain-a's relay sweeps its orphans every 500 ms, under receipts that last 15 s, so
        // step 8 sees a sweep within the test (#128 R2).
        ChainDomain::start_with(&v.rpc_url, DomainId::new("domain-a").unwrap(), "med-a",
            Retention { receipt_ttl: ORPHAN_TTL, pruning_interval: Duration::from_millis(500), ..Retention::default() }),
        ChainDomain::start(&v.rpc_url, DomainId::new("domain-b").unwrap(), "med-b"),
        altcanton_sync::testing::fund(&v.rpc_url, &node)).unwrap();
    let domains = vec![a, b];
    let container = TestServer::start().await;
    let uri = container.database("store").await;
    let store = ParticipantStore::connect(NODE, &uri).await.unwrap();
    store.bootstrap().await.unwrap();
    Net { domains, node_key, uri, store, _container: container }
}

impl Net {
    fn domain(&self, name: &str) -> &ChainDomain {
        self.domains.iter().find(|d| d.domain.as_str() == name).unwrap()
    }

    /// Start the participant **as the binary does**: each domain's reader starts where the store
    /// says, from genesis on a fresh store and after the stored cursor on a persisted one
    /// (`reader::start_from`), and the apply worker rebuilds each topology from the store (T10).
    async fn start(&self) -> Node {
        let store = ParticipantStore::connect(NODE, &self.uri).await.unwrap();
        store.bootstrap().await.unwrap();
        let topologies = Topologies::from_genesis(self.domains.iter().map(|d| (d.domain.clone(), d.genesis())));
        let signer = Arc::new(SigningKey::from_bytes(self.node_key.secret_bytes()));
        let mut streams = Vec::new();
        let mut routes = BTreeMap::new();
        let mut submit_routes = BTreeMap::new();
        let mut admin_routes = BTreeMap::new();
        for d in &self.domains {
            let config = d.config(self.node_key.insecure_clone());
            let members = topologies.members(&d.domain);
            let orderer = config.orderer(NODE, &members).unwrap();
            let start = reader::start_from(store.applied_seq(&d.domain).await.unwrap(),
                store.last_signature(&d.domain).await.unwrap().as_deref()).unwrap();
            let stream = reader::read(config.reader(NODE, d.domain.as_str(), &members), start).await.unwrap();
            streams.push((d.domain.clone(), stream));
            routes.insert(d.domain.clone(), Route { mediator: d.mediator.clone(), orderer: orderer.clone(),
                topology_key: d.topology_key.clone(), signer: signer.clone() });
            admin_routes.insert(d.domain.clone(), (orderer.clone(), signer.clone()));
            submit_routes.insert(d.domain.clone(), SubmitRoute { orderer, mediator: d.mediator.clone(),
                signer: signer.clone() });
        }
        let components = vec![("counter".to_string(), COUNTER_WASM.into())];
        let (outcomes, _) = tokio::sync::broadcast::channel(run::QUEUE);
        let submission_outcomes = outcomes.subscribe();
        let submission_store = store.inner.clone();
        let loop_topologies = topologies.clone();
        // **It returns the loop's own error**, for the reason `chain_resume.rs` measured: a
        // reader that stops is otherwise visible only as a watermark that never moves.
        let apply = tokio::spawn(async move {
            match run::apply_stream(streams, store, NODE.to_string(), routes, components, outcomes,
                reader::DEFAULT_FETCH_TIMEOUT, loop_topologies).await
            {
                Ok(()) => "the apply loop returned Ok, which it never does since issue #61".to_string(),
                Err(e) => e.to_string(),
            }
        });
        let svc = SubmissionService::new(NODE.to_string(), submit_routes, submission_store,
            vec![("counter".to_string(), COUNTER_WASM.into())], submission_outcomes, topologies.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let serving = tokio::spawn(async move {
            Server::builder().add_service(SubmissionServer::new(svc))
                .serve_with_incoming(TcpListenerStream::new(listener)).await.unwrap();
        });
        let client = SubmissionClient::connect(format!("http://{addr}")).await.unwrap();
        let admin = altcanton_participant::admin::PartyAdmin::new(NODE.to_string(), admin_routes, topologies.clone());
        Node { apply, serving, client, topologies, admin }
    }

    /// Admit the node and vet the counter on both domains, through each domain's admin call, then
    /// **allocate `alice` through the node's own party management** (issue #315), which orders her
    /// hosting on the chain itself and answers once the node has folded it.
    async fn admit(&self, node: &Node, alice: &PartyId) {
        for d in &self.domains {
            let member = Mapping::Member { id: NODE.to_string(), key: Some(altcanton_model::PublicKey::ed25519(self.node_key.pubkey().to_bytes())) };
            // Code identity C5: the node creates only under a build it vetted.
            let vetting = Mapping::VettedPackage { participant: NODE.to_string(), module: "counter".into(),
                package: altcanton_model::PackageId::of_bytes(&std::fs::read(COUNTER_WASM).unwrap()),
                version: altcanton_execution::testing::fixture_version("counter"),
                source: altcanton_execution::testing::fixture_source("counter") };
            for mapping in [member, vetting] {
                order_remote(&d.relay_url, None, None, Op::Replace, &mapping, &[&self.node_key]).await.unwrap();
            }
            // The member must be folded before the node orders under it: the chain reader
            // attributes the hosting's order by the members as of its sequence.
            let started = Instant::now();
            while !node.topologies.read()[&d.domain].members(LATEST).contains_key(NODE) {
                assert!(started.elapsed() < Duration::from_secs(60), "{NODE} never folded its admission on {}", d.domain);
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let allocated = node.admin.allocate_party("alice", d.domain.as_str()).await.unwrap();
            assert_eq!(&allocated.party, alice);
            assert_eq!(node.topologies.hosts(&d.domain, alice, LATEST).as_deref(), Some(NODE),
                "folded when the call answers");
        }
    }

    /// Wait until the store's watermark on every domain is the last sequence its counter assigned,
    /// and **stop at once if the apply loop stops first**, reporting its own error.
    async fn caught_up(&self, node: &mut Node) {
        let started = Instant::now();
        loop {
            if node.apply.is_finished() {
                let why = (&mut node.apply).await.unwrap();
                panic!("the apply loop stopped: {why}");
            }
            let mut level = true;
            for d in &self.domains {
                let last = d.counter_next().await.unwrap() as i64 - 1;
                level &= self.store.applied_seq(&d.domain).await.unwrap() >= last;
            }
            if level { return; }
            assert!(started.elapsed() < Duration::from_secs(180), "the watermarks never reached the counters");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn applied(&self, name: &str) -> i64 {
        self.store.applied_seq(&DomainId::new(name).unwrap()).await.unwrap()
    }

    /// How many active contracts the store holds on `domain`.
    async fn active_on(&self, domain: &str) -> i64 {
        count(&self.store.inner, &format!(
            "SELECT VALUE id FROM created WHERE domain = '{domain}' AND array::len(<-consumes) = 0"))
            .await as i64
    }

    /// The id of the one active contract on `domain` that `skip` does not name.
    async fn active_id(&self, domain: &str, skip: Option<&str>) -> String {
        let ids = strings(&self.store.inner, &format!(
            "SELECT VALUE contract_id FROM created WHERE domain = '{domain}' \
             AND array::len(<-consumes) = 0 AND contract_id != '{}'", skip.unwrap_or(""))).await;
        ids.first().expect("an active contract").clone()
    }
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

/// The response applied, on `domain`.
fn assert_applied(r: &SubmitCommandsResponse, domain: &str) {
    assert_eq!(Outcome::try_from(r.outcome), Ok(Outcome::Applied), "{r:?}");
    assert_eq!(r.domain, domain, "{r:?}");
}

fn assert_half_applied(h: &Option<HalfOutcome>, domain: &str) {
    let h = h.as_ref().expect("the half was sent");
    assert_eq!(Outcome::try_from(h.outcome), Ok(Outcome::Applied), "{h:?}");
    assert_eq!(h.domain, domain, "{h:?}");
}

/// One broadcast ordered on `d` under the node's own key, while no apply loop runs. **The orderer
/// reads its members off the stopped node's topologies**, which hold the node's admission: the
/// relay commits a leaf to every member, and a genesis would name the mediator alone.
async fn order_broadcast(net: &Net, d: &ChainDomain, topologies: &Topologies) -> u64 {
    let orderer: SolanaOrderer = d.config(net.node_key.insecure_clone())
        .orderer(NODE, &topologies.members(&d.domain)).unwrap();
    // The path form: see `CLAUDE.md` on `Orderer` and a generated client's `submit`.
    altcanton_chain::Orderer::submit(&orderer, NODE.to_string(), vec![Envelope::broadcast(b"x".to_vec())])
        .await.unwrap()
}

/// Piece 2a's three steps and piece 2c's two on two counters of one validator, then a restart
/// that resumes each domain from its own cursor.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
#[ignore = "needs solana-test-validator and Docker; the seventh group runs it"]
async fn two_chain_domains_route_reassign_and_resume() {
    let net = net().await;
    let mut node = net.start().await;
    let alice = PartyId::with_fingerprint("alice", &altcanton_model::PublicKey::ed25519(net.node_key.pubkey().to_bytes()));
    net.admit(&node, &alice).await;

    // 1. A create on each domain. A create has no inputs, so it names its domain.
    let r = submit(&mut node.client, &alice, Some("domain-a"), 1, create_counter(&alice, 0)).await.unwrap();
    assert_applied(&r, "domain-a");
    let r = submit(&mut node.client, &alice, Some("domain-b"), 2, create_counter(&alice, 10)).await.unwrap();
    assert_applied(&r, "domain-b");
    let on_b = net.active_id("domain-b", None).await;

    // 2. An exercise naming a domain this node does not order on is refused before anything
    //    is ordered. (Naming domain-b would move the input there: the router's, tested on gRPC.)
    let on_a = net.active_id("domain-a", None).await;
    let next_b = net.domain("domain-b").counter_next().await.unwrap();
    let refused = submit(&mut node.client, &alice, Some("domain-c"), 3, increment(&on_a)).await.unwrap_err();
    assert_eq!(refused.code(), tonic::Code::InvalidArgument, "{refused:?}");
    assert!(refused.message().contains("domain-c"), "{refused:?}");
    assert_eq!(net.domain("domain-b").counter_next().await.unwrap(), next_b,
        "a refused request must order nothing on domain-b");

    // 3. The same exercise naming no domain routes to domain-a, where its input sits.
    let r = submit(&mut node.client, &alice, None, 4, increment(&on_a)).await.unwrap();
    assert_applied(&r, "domain-a");

    // 4. Reassign domain-a's counter to domain-b, and exercise it where it arrived.
    let moving = net.active_id("domain-a", None).await;
    let r = node.client.reassign(ReassignRequest { submitter: alice.0.clone(), contract_id: moving.clone(),
        target: "domain-b".into(), seed: vec![5; 32], user_id: String::new() }).await.unwrap().into_inner();
    assert_half_applied(&r.unassign, "domain-a");
    assert_half_applied(&r.assign, "domain-b");
    let r = submit(&mut node.client, &alice, None, 6, increment(&moving)).await.unwrap();
    assert_applied(&r, "domain-b");
    net.caught_up(&mut node).await;
    assert_eq!((net.active_on("domain-a").await, net.active_on("domain-b").await), (0, 2));

    // 5. Stop the node, and order on both domains while it applies nothing: one sequence on
    //    domain-a, two on domain-b, so a reader resuming from the other domain's cursor misses.
    let topologies = node.stop().await;
    let (stopped_a, stopped_b) = (net.applied("domain-a").await, net.applied("domain-b").await);
    order_broadcast(&net, net.domain("domain-a"), &topologies).await;
    order_broadcast(&net, net.domain("domain-b"), &topologies).await;
    order_broadcast(&net, net.domain("domain-b"), &topologies).await;
    assert_eq!(net.domain("domain-a").counter_next().await.unwrap(), stopped_a as u64 + 2);
    assert_eq!(net.domain("domain-b").counter_next().await.unwrap(), stopped_b as u64 + 3);

    // 6. Restart from the stored cursors. Each domain applies exactly what it missed.
    let mut node = net.start().await;
    net.caught_up(&mut node).await;
    assert_eq!(net.applied("domain-a").await, stopped_a + 1);
    assert_eq!(net.applied("domain-b").await, stopped_b + 2);

    // 7. The restarted node rebuilt alice's hosting from its store, so it still routes and
    //    applies. Increment the counter that arrived on domain-b by reassignment.
    let moved = net.active_id("domain-b", Some(&on_b)).await;
    let r = submit(&mut node.client, &alice, None, 7, increment(&moved)).await.unwrap();
    assert_applied(&r, "domain-b");
    assert!(r.sequence as i64 > stopped_b + 2, "{r:?}");
    net.caught_up(&mut node).await;
    assert_eq!((net.active_on("domain-a").await, net.active_on("domain-b").await), (0, 2));
    let topologies = node.stop().await;

    // 8. A batch stored on domain-a's relay and never ordered is an orphan. The running relay
    //    deletes it once domain-a's chain moves past its receipt's deadline, and keeps every
    //    batch that was ordered (#128 R2).
    let a = net.domain("domain-a");
    // Whole or compacted: the relay has compacted, since start, what was ordered before the node's
    // admission, which no member's leaf is in (R4).
    let ordered = kept(a);
    let orphan = store_orphan(&net, a, &topologies).await;
    assert!(batch_files(a).contains(&orphan), "the relay holds the stored batch");
    tokio::time::sleep(ORPHAN_TTL + Duration::from_secs(1)).await;
    assert!(batch_files(a).contains(&orphan), "no order on domain-a has moved its record time yet");
    // The chain stamps whole seconds by its own clock, so one order may still land at or before
    // the deadline: order again until one lands past it and the sweep follows.
    let start = Instant::now();
    'swept: while start.elapsed() < Duration::from_secs(30) {
        order_broadcast(&net, a, &topologies).await;
        for _ in 0..20 {
            if !batch_files(a).contains(&orphan) { break 'swept; }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
    assert!(!batch_files(a).contains(&orphan), "the orphan {orphan} was never swept");
    // R4 may have compacted an ordered batch by now, so its root is kept whole or compacted.
    let left = kept(a);
    assert!(ordered.iter().all(|f| left.contains(f)), "an ordered batch was swept: {ordered:?} left {left:?}");
    assert!(!left.contains(&orphan), "the orphan was compacted, not deleted");

    // 9. The node acknowledges how far it applied on domain-a (#128 R3), and the relay compacts the
    //    batches behind it to their broadcasts (R4). A reader from genesis as the node, which had
    //    a leaf in them, then stops as pruned; the node's own cursor is past them.
    use altcanton_proto::relay_proto::relay_client::RelayClient;
    use tokio_stream::StreamExt;
    let applied = net.applied("domain-a").await;
    // What was ordered before the node's admission is compacted already; the acknowledgement
    // must add to it.
    let before = compacted(a).len();
    let counter = altcanton_chain::solana::counter_address(&a.relay_key);
    let mut relay = RelayClient::connect(a.relay_url.clone()).await.unwrap();
    let held = relay.acknowledge(altcanton_participant::acknowledge::request(&net.node_key, &counter, NODE,
        applied as u64 + 1)).await.unwrap().into_inner();
    assert_eq!(held.next, applied as u64 + 1);
    let start = Instant::now();
    while compacted(a).len() <= before && start.elapsed() < Duration::from_secs(40) {
        order_broadcast(&net, a, &topologies).await;
        tokio::time::sleep(Duration::from_millis(600)).await;
    }
    let cut = compacted(a);
    assert!(cut.len() > before, "nothing was compacted behind the node's acknowledgement");
    assert!(cut.iter().all(|r| ordered.contains(r)), "only batches ordered before step 8 are behind it: {cut:?}");
    let config = a.config(net.node_key.insecure_clone());
    let mut genesis = reader::read(config.reader(NODE, "domain-a", &topologies.members(&a.domain)),
        reader::Start::Genesis).await.unwrap();
    let stopped = loop {
        match tokio::time::timeout(Duration::from_secs(30), genesis.next()).await.expect("the reader stalled") {
            Some(Ok(_)) => continue,
            Some(Err(e)) => break e,
            None => panic!("the reader ended without an error"),
        }
    };
    assert!(matches!(stopped, altcanton_chain::reader::ReadError::Pruned { .. }), "{stopped}");
}

/// The roots `d`'s relay holds, whole or compacted, as `<root>.batch` names.
fn kept(d: &ChainDomain) -> Vec<String> {
    let mut kept = batch_files(d);
    kept.extend(compacted(d));
    kept
}

/// The roots `d`'s relay has compacted, as `<root>.batch` names, so they compare with
/// [`batch_files`].
fn compacted(d: &ChainDomain) -> Vec<String> {
    std::fs::read_dir(&d.batch_dir).unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter_map(|n| n.strip_suffix(".compact").map(|r| format!("{r}.batch")))
        .collect()
}

/// How long a receipt from domain-a's relay lasts in this test.
const ORPHAN_TTL: Duration = Duration::from_secs(15);

/// The `.batch` files in `d`'s relay directory, by name.
fn batch_files(d: &ChainDomain) -> Vec<String> {
    std::fs::read_dir(&d.batch_dir).unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.ends_with(".batch"))
        .collect()
}

/// Stores one broadcast on `d`'s relay as the node, and orders nothing. Returns its file's name.
async fn store_orphan(net: &Net, d: &ChainDomain, topologies: &Topologies) -> String {
    use altcanton_proto::relay_proto::{relay_client::RelayClient, StoreRequest};
    let (seq, keys) = topologies.members(&d.domain).head();
    let members = keys.members().at(seq);
    let salts: Vec<[u8; 32]> = (0..members.leaf_count()).map(|i| [i as u8 + 41; 32]).collect();
    let payload = b"orphan".to_vec();
    let root = altcanton_validation::batch::Batch::new(&members, &salts, [(&[] as &[String], payload.as_slice())])
        .unwrap().root();
    let mut client = RelayClient::connect(d.relay_url.clone()).await.unwrap();
    client.store(StoreRequest {
        submitter: net.node_key.pubkey().to_bytes().to_vec(),
        envelopes: vec![Envelope::broadcast(payload)],
        salts: salts.iter().map(|s| s.to_vec()).collect(),
        signature: net.node_key.sign_message(&altcanton_chain::relay::store_message(&root)).as_ref().to_vec(),
        topology_seq: seq,
    }).await.unwrap();
    format!("{root}.batch")
}
