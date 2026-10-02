//! The chain reader, `apply_stream` and a Neo4j store, joined.
//!
//! **The seventh test group.** It needs a `solana-test-validator` and Docker at once, which no
//! other group allows, so it runs alone:
//!
//! ```sh
//! cargo test -p altcanton-participant --test chain_resume -- --ignored --test-threads=1
//! ```

use altcanton_chain::config::ChainConfig;
use altcanton_chain::reader::{self, Start};
use altcanton_chain::relay::{MemberKeys, MemberView};
use altcanton_chain::solana;
use altcanton_chain::testing::{fund, rpc, validator};
use altcanton_chain::Orderer;
use altcanton_participant::run;
use altcanton_participant::topology::Topologies;
use altcanton_proto::relay_proto::relay_server::RelayServer;
use altcanton_proto::Envelope;
use altcanton_sync::RelayService;
use altcanton_view::ParticipantStore;
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use testcontainers_modules::neo4j::{Neo4j, Neo4jImage};
use testcontainers_modules::testcontainers::{runners::AsyncRunner, ContainerAsync};
use tokio::sync::broadcast;
use tonic::transport::Server;

/// The domain a node runs when its configuration names none, which is every
/// node these tests start.
fn dom() -> altcanton_model::DomainId { altcanton_model::DomainId::default_domain() }

/// **`Net` cannot hold one `ChainConfig`.** That type holds exactly one `keypair`, and a submit
/// is refused unless the member list gives that keypair's key to the submitter's `id`. Each node
/// orders under its own key, so one config cannot serve them all, and `ChainConfig` is not
/// `Clone` either because `Keypair` is not. So `Net` holds the parts and builds a config per call.
struct Net {
    relay: Arc<Keypair>,
    relay_url: String,
    rpc_url: String,
    /// One funded keypair per id.
    keys: BTreeMap<String, Keypair>,
    /// The map naming every id, which every root commits to.
    members: MemberKeys,
    /// One store handle per id, for assertions. Borrowed, never moved.
    stores: BTreeMap<String, ParticipantStore>,
    /// Each node's bolt URI, so a fresh handle can be connected per apply loop.
    uris: BTreeMap<String, String>,
    outcomes: BTreeMap<String, broadcast::Sender<run::ReportedOutcome>>,
    /// Held so the containers outlive the test.
    _containers: Vec<ContainerAsync<Neo4jImage>>,
    dir: PathBuf,
}

impl Drop for Net {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); }
}

impl Net {
    /// That node's own chain configuration, built fresh because `ChainConfig` is not `Clone`.
    fn chain(&self, id: &str) -> ChainConfig {
        ChainConfig {
            rpc_url: self.rpc_url.clone(),
            relay: self.relay_url.clone(),
            relay_key: self.relay.pubkey(),
            keypair: self.keys[id].insecure_clone(),
            fetch_timeout: Duration::from_secs(30),
            finality_timeout: Duration::from_secs(60),
            poll_interval: Duration::from_millis(50),
        }
    }

    /// **A fixed member list**, read at topology sequence 0. These tests order bare broadcasts and
    /// no topology, so the list piece 3 folds from the ledger would be this one throughout.
    fn members(&self) -> MemberView { MemberView::fixed(self.members.clone()) }

    fn store(&self, id: &str) -> &ParticipantStore { &self.stores[id] }

    /// A handle of this loop's own. **Connected fresh per call**, because a node's apply loop
    /// may start more than once: the resume test stops bob and starts him again.
    async fn connect(&self, id: &str) -> ParticipantStore {
        ParticipantStore::connect(id, &self.uris[id], "neo4j", "password").await.unwrap()
    }

    fn outcomes(&self, id: &str) -> broadcast::Sender<run::ReportedOutcome> {
        self.outcomes[id].clone()
    }

    /// The counter's `next`. **`rpc()` is already at finalized**, so plain `get_account` needs
    /// no `CommitmentConfig` and this crate needs no fourth `solana-*` dev-dependency.
    async fn counter_next(&self) -> u64 {
        let address = solana::counter_address(&self.relay.pubkey());
        let account = rpc(validator().await).get_account(&address).await.unwrap();
        u64::from_le_bytes(account.data[40..48].try_into().unwrap())
    }

    /// One broadcast envelope, ordered under `id`'s own key, and the sequence it took.
    async fn submit_one(&self, id: &str) -> u64 {
        let orderer = self.chain(id).orderer(id, &self.members()).unwrap();
        orderer.submit(id.to_string(), vec![Envelope::broadcast(b"x".to_vec())]).await.unwrap()
    }

    /// Spawn one apply loop. **It returns the loop's own error**, because a reader that stops
    /// is otherwise invisible: the watermark simply never moves, and every failure reads as a
    /// timeout on whatever the test was waiting for. Measured: with the error swallowed,
    /// sabotage row F2 took 674 s to fail and said only "watermark stuck at 0". With it
    /// surfaced, it fails in 88 s and names `ReadError::Gap`.
    async fn run_apply_loop(&self, id: &str, start: Start) -> tokio::task::JoinHandle<String> {
        let stream = reader::read(self.chain(id).reader(id, altcanton_model::DomainId::DEFAULT, &self.members()), start).await.unwrap();
        let store = self.connect(id).await;
        let orderer = self.chain(id).orderer(id, &self.members()).unwrap();
        let outcomes = self.outcomes(id);
        // The node signs with its chain key, the one the member list holds, as `main` does.
        let signer = Arc::new(altcanton_validation::topology::SigningKey::from_bytes(self.keys[id].secret_bytes()));
        let id = id.to_string();
        tokio::spawn(async move {
            // Hosts nothing: every delivery here is a bare broadcast.
            let topologies = Topologies::from_genesis([(dom(), altcanton_model::Topology::genesis())]);
            match run::apply_stream(vec![(dom(), stream)],
                store, id, run::default_route("mediator".to_string(), orderer, altcanton_validation::testing::topology_public(), signer), vec![],
                outcomes, Duration::from_secs(30), topologies).await
            {
                Ok(()) => "the apply loop ended cleanly".to_string(),
                Err(e) => e.to_string(),
            }
        })
    }
}

async fn serve(relay: RelayService) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(Server::builder().add_service(RelayServer::new(relay))
        .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener)));
    format!("http://{addr}")
}

/// A relay, an initialized counter, and one funded key and one Neo4j store per id.
///
/// `solana_orderer.rs::net` is the shape the chain half copies; the store half copies
/// `altcanton-view/tests/e2e_multi_participant.rs`.
async fn net(ids: &[&str]) -> Net {
    let v = validator().await;
    let relay = Arc::new(Keypair::new());
    let keys: BTreeMap<String, Keypair> =
        ids.iter().map(|id| ((*id).to_string(), Keypair::new())).collect();

    // Every airdrop waits for finality, so they go out together rather than one after another.
    let mut funding = tokio::task::JoinSet::new();
    for key in std::iter::once(relay.pubkey()).chain(keys.values().map(|k| k.pubkey())) {
        funding.spawn(async move { fund(validator().await, &key).await });
    }
    while let Some(funded) = funding.join_next().await { funded.unwrap(); }
    // No mediator runs here and nothing is released, so the relay stands in for it (piece 4).
    solana::initialize(&rpc(v), &relay, &relay.pubkey(), 40).await.unwrap();

    let members =
        MemberKeys::new(keys.iter().map(|(id, k)| (id.clone(), k.pubkey()))).unwrap();
    let dir = std::env::temp_dir().join(format!("altcanton-resume-{}", relay.pubkey()));
    std::fs::create_dir(&dir).unwrap();
    let relay_url = serve(RelayService::new(relay.clone(), MemberView::fixed(members.clone()), dir.clone())).await;

    let mut stores = BTreeMap::new();
    let mut uris = BTreeMap::new();
    let mut outcomes = BTreeMap::new();
    let mut containers = Vec::new();
    for id in ids {
        let container = Neo4j::default().with_password("password").start().await.unwrap();
        let uri = format!("neo4j://127.0.0.1:{}", container.get_host_port_ipv4(7687).await.unwrap());
        let store = ParticipantStore::connect(id, &uri, "neo4j", "password").await.unwrap();
        store.bootstrap().await.unwrap();
        stores.insert((*id).to_string(), store);
        uris.insert((*id).to_string(), uri);
        outcomes.insert((*id).to_string(), broadcast::channel(run::QUEUE).0);
        containers.push(container);
    }

    Net {
        relay,
        relay_url,
        rpc_url: v.rpc_url.clone(),
        keys,
        members,
        stores,
        uris,
        outcomes,
        _containers: containers,
        dir,
    }
}

/// Wait for a watermark, and **stop at once if the apply loop stops first**, reporting its own
/// error. Without this, every reader fault reads as "watermark stuck" after the whole bound.
async fn wait_for_watermark(
    store: &ParticipantStore,
    target: i64,
    loop_handle: &mut tokio::task::JoinHandle<String>,
) {
    let started = Instant::now();
    loop {
        if loop_handle.is_finished() {
            let why = loop_handle.await.unwrap();
            let applied = store.applied_seq(&dom()).await.unwrap();
            panic!("the apply loop stopped at watermark {applied}, wanted {target}: {why}");
        }
        let applied = store.applied_seq(&dom()).await.unwrap();
        if applied >= target { return; }
        assert!(started.elapsed() < Duration::from_secs(180),
            "watermark stuck at {applied}, wanted {target}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// The join branch 3.2 left to 3.3: an order on the chain reaches a Neo4j store.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs solana-test-validator and Docker; the seventh group runs it"]
async fn an_ordered_sequence_reaches_the_store() {
    let net = net(&["alice"]).await;
    let mut apply = net.run_apply_loop("alice", Start::Live).await;
    let seq = net.submit_one("alice").await;
    wait_for_watermark(net.store("alice"), seq as i64, &mut apply).await;
    assert_eq!(net.counter_next().await, seq + 1);
    apply.abort();
}

/// **A participant that restarts more than one history page behind applies every order it
/// missed.** `PAGE` is 1000, so this orders 1001 while the participant is stopped. Branch 3.2's
/// accept 7 recorded that no test pages past one page; this is that test.
///
/// **The orders go out in waves of 200.** Measured 2026-09-20: a wave costs about one finality
/// round trip whatever its size, so one at a time would take 45 minutes.
#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
#[ignore = "needs solana-test-validator and Docker; the seventh group runs it"]
async fn a_participant_resumes_past_one_history_page() {
    let net = net(&["alice", "bob"]).await;
    let mut alice = net.run_apply_loop("alice", Start::Live).await;
    let mut bob = net.run_apply_loop("bob", Start::Live).await;

    // 1. One order, applied by both.
    let seq = net.submit_one("alice").await;
    wait_for_watermark(net.store("alice"), seq as i64, &mut alice).await;
    wait_for_watermark(net.store("bob"), seq as i64, &mut bob).await;

    // 2. Stop bob and read where he stopped. `abort()` is asynchronous, so await the task.
    //    The counter assertion pins what step 5's arithmetic rests on: without it, a bob who
    //    lags by one fails later in a way that reads exactly like a paging bug.
    bob.abort();
    let _ = bob.await;
    let stopped_at = net.store("bob").applied_seq(&dom()).await.unwrap();
    let resumed_from = net.store("bob").last_signature(&dom()).await.unwrap()
        .expect("an applied order writes its signature beside the watermark");
    assert_eq!(net.counter_next().await, stopped_at as u64 + 1,
        "bob must be level with the counter before the backlog starts");

    // 3. Order 1001 more while bob applies nothing. **Waves of 200**, against 45 minutes one at
    //    a time.
    //    Every task clones one orderer, so the waves share one relay channel. An orderer per
    //    task opened 200 connects at once, past macOS's listen backlog of 128, and the relay
    //    reset the excess.
    let started = Instant::now();
    let shared = net.chain("alice").orderer("alice", &net.members()).unwrap();
    for _ in 0..5 {
        let mut set = tokio::task::JoinSet::new();
        for _ in 0..200 {
            let orderer = shared.clone();
            set.spawn(async move {
                orderer.submit("alice".into(), vec![Envelope::broadcast(b"x".to_vec())]).await
            });
        }
        while let Some(r) = set.join_next().await { r.unwrap().unwrap(); }
    }
    net.submit_one("alice").await;
    eprintln!("MEASURED 1001 orders in {:?}", started.elapsed());

    // 4. Restart bob from the stored cursor, exactly as `main.rs::on_chain` does.
    let start = Start::After {
        next: stopped_at as u64 + 1,
        signature: resumed_from.parse().unwrap(),
    };
    let mut bob = net.run_apply_loop("bob", start).await;

    // 5. Every missed order applies.
    let last = stopped_at as u64 + 1001;
    let applying = Instant::now();
    wait_for_watermark(net.store("bob"), last as i64, &mut bob).await;
    eprintln!("MEASURED bob applied 1001 orders in {:?}", applying.elapsed());

    // 6. The design's passing-state criterion 2: bob's watermark is the counter's last
    //    assigned sequence.
    assert_eq!(net.counter_next().await, last + 1);

    alice.abort();
    bob.abort();
}
