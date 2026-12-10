//! Issue #165: how long the mediator remembers a settled root, and how a restart keeps it.
//!
//! **The inbox is a channel these tests write, not a sequencer**, because the window counts
//! record time and only a hand-built message chooses its own. The orderer hands every batch
//! back to the test and never delivers it, so the mediator sees exactly the history a test
//! writes, its own verdicts included when a test puts them there.

use altcanton_chain::{OrderError, OrderItem, Orderer};
use altcanton_model::topology::{Mapping, Op, TopologyTransaction};
use altcanton_model::{fm, ContractId, DomainId, NonEmpty, PartyId, Seed, Topology};
use altcanton_proto::confirmation::{decode_settlement_notice_bytes, decode_verdict_bytes};
use altcanton_proto::{Envelope, SequencedMessage};
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::mediator::{self, ConfirmationResponse, ViewResponse};
use altcanton_validation::informee::{informee_tree, InformeeTree};
use altcanton_validation::reason::{ReasonCode, ViewRejection};
use altcanton_validation::testing::{keyed, signed_response, signed_tree, topology_key};
use altcanton_validation::view::{CoreAction, CoreExercise, CoreKind, Informee, Role, View};
use std::time::Duration;
use tokio::sync::mpsc;

/// A ledger time for a request built by hand, and the record time every test starts at.
const LT: i64 = 1_764_000_000_000_000;
/// The default tolerance's window: twice 60 s, in microseconds.
const WINDOW: i64 = 120_000_000;

fn p(s: &str) -> PartyId { PartyId(s.into()) }
fn dom() -> DomainId { DomainId::default_domain() }

/// One root view alice confirms. `node` varies the core's seed, so each test's root is its own.
fn view(node: u8) -> View {
    View {
        core: vec![CoreAction {
            node_seed: Seed([node; 32]),
            parent: None,
            kind: CoreKind::Exercise(CoreExercise {
                target: ContractId("t".into()), choice: "Do".into(),
                actors: NonEmpty::one(p("alice")), choice_observers: vec![], argument: fm!{},
                consuming: false,
                interface: None,
            }),
        }],
        inputs: vec![],
        informees: vec![Informee { party: p("alice"), role: Role::Confirming }],
        threshold: 1,
        subviews: vec![],
    }
}

fn tree_at(node: u8, ledger_time: i64) -> InformeeTree {
    informee_tree(&[view(node)], &[p("alice")], ledger_time)
}

fn config_with(topology: Topology) -> MediatorConfig {
    MediatorConfig {
        mediator: "mediator".to_string(),
        parties: keyed(topology).into(),
        // Out of reach of every record time here, so only a response settles a tree.
        confirmation_timeout_ms: 1_000_000_000,
        deadline_backstop_ms: 1_000_000_000,
        topology_key: None,
        domain: dom(),
        signers: topology_key().into(),
        limits: altcanton_sync::MediatorLimits::default(),
    }
}

/// alice on p1, so p1 is the one participant that may answer for her.
fn config() -> MediatorConfig {
    config_with(Topology::from_pairs([(p("alice"), "p1".to_string())]))
}

fn message(sequence: u64, sender: &str, record_time: i64, envelopes: Vec<Envelope>) -> SequencedMessage {
    SequencedMessage { sequence, sender: sender.into(), envelopes, domain: "default".into(),
        nullifiers: vec![], release: None, record_time }
}

/// p1 submitting `tree` to the mediator.
fn submit(sequence: u64, record_time: i64, tree: &InformeeTree) -> SequencedMessage {
    let bytes = altcanton_proto::confirmation::encode_informee_tree_bytes(&signed_tree(tree.clone(), "p1", &dom()));
    message(sequence, "p1", record_time, vec![Envelope::to(vec!["mediator".into()], bytes)])
}

/// p1 answering for alice on `tree`'s one view.
fn answer(sequence: u64, record_time: i64, tree: &InformeeTree, approve: bool) -> SequencedMessage {
    let response = ConfirmationResponse {
        signature: altcanton_model::Signature::ed25519(altcanton_model::Fingerprint([6; 32]), [6; 64]),
        sender: "p1".into(),
        root_hash: tree.root_hash,
        views: vec![ViewResponse { view_hash: tree.views[0].view_hash, parties: vec![p("alice")], approve,
            reason: (!approve).then(|| ViewRejection::new(ReasonCode::Conflict, "an input is locked")) }],
    };
    let bytes = altcanton_proto::confirmation::encode_confirmation_response_bytes(&signed_response(response, &dom()));
    message(sequence, "p1", record_time, vec![Envelope::to(vec!["mediator".into()], bytes)])
}

/// Hands every batch the mediator orders back to the test, and never delivers it.
#[derive(Clone)]
struct Recording {
    handed: mpsc::UnboundedSender<Vec<Envelope>>,
}

impl Orderer for Recording {
    fn domain_time(&self) -> impl std::future::Future<Output = Result<i64, OrderError>> + Send {
        std::future::ready(Ok(LT))
    }

    fn order(&self, item: OrderItem) -> impl std::future::Future<Output = Result<u64, OrderError>> + Send {
        let _ = self.handed.send(item.envelopes);
        std::future::ready(Ok(0))
    }
}

struct Running {
    inbox: mpsc::Sender<SequencedMessage>,
    ordered: mpsc::UnboundedReceiver<Vec<Envelope>>,
}

impl Running {
    fn start(cfg: MediatorConfig, live_from: u64) -> Running {
        let (handed, ordered) = mpsc::unbounded_channel();
        let (inbox, rx) = mpsc::channel(64);
        tokio::spawn(mediator::run_from(Recording { handed }, cfg, rx, live_from));
        Running { inbox, ordered }
    }

    async fn send(&self, msg: SequencedMessage) { self.inbox.send(msg).await.unwrap(); }

    /// The next batch the mediator orders, within 5 s.
    async fn next(&mut self) -> Vec<Envelope> {
        tokio::time::timeout(Duration::from_secs(5), self.ordered.recv()).await
            .expect("a batch within 5 s").expect("the mediator stopped")
    }

    /// Nothing more is ordered for 200 ms.
    async fn quiet(&mut self) {
        let next = tokio::time::timeout(Duration::from_millis(200), self.ordered.recv()).await;
        assert!(next.is_err(), "the mediator ordered a batch: {next:?}");
    }
}

fn verdict_of(batch: &[Envelope]) -> mediator::Verdict {
    decode_verdict_bytes(&batch[0].payload).expect("a verdict first")
}

/// Settle `tree` as rejected at `record_time`, at sequences 0 and 1, and answer the batch.
async fn reject(m: &mut Running, tree: &InformeeTree, record_time: i64) -> Vec<Envelope> {
    m.send(submit(0, record_time, tree)).await;
    m.send(answer(1, record_time, tree, false)).await;
    let batch = m.next().await;
    assert_eq!(verdict_of(&batch).reason.map(|r| r.code), Some(ReasonCode::Conflict));
    batch
}

/// **A rejected root is remembered to the end of its window, and no further.** At the
/// window's closing record time a replay still orders the same batch again. One
/// microsecond later the root is forgotten, and the replay aggregates afresh: nothing is
/// ordered until a response settles it, and that response's outcome is the verdict.
///
/// Past the window an honest confirmer refuses the tree on its ledger time, so the
/// approve this test's hand-made response draws is what no honest participant would give.
/// It is here because it is the only outcome that tells a fresh aggregation from a remembered
/// reject.
#[tokio::test]
async fn a_rejected_root_is_remembered_until_its_window_closes() {
    let mut m = Running::start(config(), 0);
    let tree = tree_at(1, LT);
    let first = reject(&mut m, &tree, LT).await;

    m.send(submit(2, LT + WINDOW, &tree)).await;
    assert_eq!(m.next().await, first, "at the closing record time the root is still remembered");

    m.send(submit(3, LT + WINDOW + 1, &tree)).await;
    m.quiet().await;
    m.send(answer(4, LT + WINDOW + 1, &tree, true)).await;
    assert!(verdict_of(&m.next().await).approve, "past its window the root aggregated afresh");
}

/// **The window runs from the ledger time when it is later than the record time.** A tree
/// may carry a ledger time up to the tolerance ahead, and a confirmer approves it until
/// the record time passes that ledger time by the tolerance. Kept from the record time
/// alone, this root would be forgotten while a tree for it could still be approved.
#[tokio::test]
async fn the_window_runs_from_a_ledger_time_ahead_of_the_record_time() {
    let mut m = Running::start(config(), 0);
    let ahead = 50_000_000;
    let tree = tree_at(2, LT + ahead);
    let first = reject(&mut m, &tree, LT).await;

    m.send(submit(2, LT + WINDOW + ahead, &tree)).await;
    assert_eq!(m.next().await, first, "the root was forgotten before its ledger time's window closed");
}

/// **The window is twice the tolerance the domain sets**, at the request's sequence, not
/// twice the default. At 10 s, a replay 21 s on aggregates afresh. A parameter folded at
/// sequence 0 takes effect after it, so the tree goes out at sequence 1.
#[tokio::test]
async fn the_window_follows_the_domains_tolerance() {
    let mut topology = keyed(Topology::from_pairs([(p("alice"), "p1".to_string())]));
    topology.fold(0, TopologyTransaction { op: Op::Replace, serial: 1,
        mapping: Mapping::DomainParameters { ledger_time_tolerance_micros: 10_000_000,
            reconciliation_interval_secs: altcanton_model::topology::DEFAULT_RECONCILIATION_INTERVAL_SECS,
            signing_schemes: altcanton_model::topology::default_signing_schemes() } }).unwrap();
    let mut m = Running::start(config_with(topology), 0);
    let tree = tree_at(3, LT);
    m.send(submit(1, LT, &tree)).await;
    m.send(answer(2, LT, &tree, false)).await;
    let first = m.next().await;

    m.send(submit(3, LT + 20_000_000, &tree)).await;
    assert_eq!(m.next().await, first, "inside 20 s the root is remembered");
    m.send(submit(4, LT + 20_000_001, &tree)).await;
    m.quiet().await;
}

/// **A restarted mediator reads its own verdicts back from the history**, so a root it
/// settled before the restart draws the same batch again, for an approved root its notice
/// alone. A first mediator settles two roots; a second one is handed the same history, its
/// predecessor's batches included, below `live_from`, and orders nothing for any of it.
#[tokio::test]
async fn a_restarted_mediator_remembers_the_roots_its_history_settled() {
    let rejected = tree_at(4, LT);
    let approved = tree_at(5, LT);
    let mut first = Running::start(config(), 0);
    let history_in = [submit(0, LT, &rejected), answer(1, LT, &rejected, false),
        submit(2, LT, &approved), answer(3, LT, &approved, true)];
    for msg in history_in.iter().take(2) { first.send(msg.clone()).await; }
    let reject_batch = first.next().await;
    for msg in history_in.iter().skip(2) { first.send(msg.clone()).await; }
    let approve_batch = first.next().await;
    assert!(verdict_of(&approve_batch).approve);

    let mut history: Vec<SequencedMessage> = history_in.to_vec();
    history.push(message(4, "mediator", LT, reject_batch.clone()));
    history.push(message(5, "mediator", LT, approve_batch.clone()));
    let mut second = Running::start(config(), 6);
    for msg in history { second.send(msg).await; }
    second.quiet().await;

    second.send(submit(6, LT + WINDOW, &rejected)).await;
    assert_eq!(second.next().await, reject_batch);
    second.send(submit(7, LT + WINDOW, &approved)).await;
    let again = second.next().await;
    assert_eq!(again.len(), 1, "the notice alone: {again:?}");
    let notice = decode_settlement_notice_bytes(&again[0].payload).unwrap();
    assert_eq!((notice.root_hash, notice.rejected), (approved.root_hash, None));
}

/// **The history's trees give its verdicts their ledger time**, so a restart keeps a root
/// for the window the live mediator would have, not a shorter one from the verdict's
/// record time. The tree's ledger time is ahead of every record time in the history.
#[tokio::test]
async fn a_restarted_mediator_keeps_a_root_from_its_trees_ledger_time() {
    let ahead = 50_000_000;
    let tree = tree_at(6, LT + ahead);
    let mut first = Running::start(config(), 0);
    let batch = reject(&mut first, &tree, LT).await;

    // A tree that names the same root and misstates its ledger time binds none. One
    // before the honest tree does not stop it noting its time, and one after does not
    // erase it.
    let mut forged = tree.clone();
    forged.ledger_time = Some(LT);
    let mut second = Running::start(config(), 5);
    second.send(submit(0, LT, &forged)).await;
    second.send(submit(1, LT, &tree)).await;
    second.send(submit(2, LT, &forged)).await;
    second.send(answer(3, LT, &tree, false)).await;
    second.send(message(4, "mediator", LT, batch.clone())).await;
    second.send(submit(5, LT + WINDOW + ahead, &tree)).await;
    assert_eq!(second.next().await, batch, "the restart kept the root from its record time alone");
}

/// **A root's window passes during the history too.** A root settled more than a window
/// before the live head is forgotten by the time the live head arrives.
#[tokio::test]
async fn a_root_whose_window_closed_in_the_history_is_forgotten() {
    let tree = tree_at(7, LT);
    let mut first = Running::start(config(), 0);
    let batch = reject(&mut first, &tree, LT).await;

    let mut second = Running::start(config(), 3);
    second.send(submit(0, LT, &tree)).await;
    second.send(answer(1, LT, &tree, false)).await;
    second.send(message(2, "mediator", LT, batch)).await;
    second.send(submit(3, LT + WINDOW + 1, &tree)).await;
    second.quiet().await;
}

/// **T9: the history's topology is folded, and the history is never settled.** A
/// synchronizer reading the chain from 0 hands its mediator every message, and the mediator
/// folds each topology transaction before the live head. A tree in the history draws no
/// verdict, because whoever sent it is no longer waiting.
#[tokio::test]
async fn the_history_is_folded_and_never_settled() {
    use altcanton_proto::topology::encode_topology_transaction_bytes;
    use altcanton_sync::TopologyKey;
    use altcanton_validation::topology::{signing_hash, SignedTopologyTransaction, SigningKey};
    use solana_signer::Signer;

    let signer = solana_keypair::Keypair::new();
    let p8 = solana_keypair::Keypair::new();
    // `tx` co-signed by `own`, and signed by the topology key when `signed`: every hosting before
    // #315 P1 carried it, and the replay of such a history must keep its parties.
    let order = |seq: u64, tx: TopologyTransaction, own: &solana_keypair::Keypair, signed: bool| {
        let hash = signing_hash(&dom(), &tx);
        let signature = signed.then(|| altcanton_validation::signature::sign(&SigningKey::from_bytes(signer.secret_bytes()), &hash));
        let co_signatures = vec![altcanton_validation::signature::sign(&SigningKey::from_bytes(own.secret_bytes()), &hash)];
        message(seq, "mediator", LT, vec![Envelope::broadcast(encode_topology_transaction_bytes(
            &SignedTopologyTransaction { tx, signature, co_signatures }))])
    };
    // Piece 5: each member co-signs its own admission with the key it registers.
    let member = |seq: u64, id: &str, own: &solana_keypair::Keypair| order(seq, TopologyTransaction { op: Op::Replace,
        serial: 1, mapping: Mapping::Member { id: id.into(),
            key: Some(altcanton_model::PublicKey::ed25519(own.pubkey().to_bytes())) } }, own, true);
    let party = |name: &str| altcanton_model::PartyId::with_fingerprint(name,
        &altcanton_model::PublicKey::ed25519(p8.pubkey().to_bytes()));
    let hosting = |name: &str| TopologyTransaction { op: Op::Replace, serial: 1,
        mapping: Mapping::single_host(party(name), "p8") };
    let mut cfg = config();
    cfg.topology_key = Some(TopologyKey { domain: dom(),
        key: altcanton_model::PublicKey::ed25519(signer.pubkey().to_bytes()) });
    let topology = cfg.parties.clone();
    let mut m = Running::start(cfg, 5);
    m.send(member(0, "p8", &p8)).await;
    m.send(member(1, "p9", &solana_keypair::Keypair::new())).await;
    // #315 P1: a hosting signed by the topology key, as before P1, and one its owner ordered alone.
    m.send(order(2, hosting("alice"), &p8, true)).await;
    m.send(order(3, hosting("bob"), &p8, false)).await;
    m.send(submit(4, LT, &tree_at(8, LT))).await;
    m.quiet().await;

    let state = topology.read();
    assert_eq!(state.seen, Some(4), "the mediator read every sequence of the history");
    let members: Vec<String> = state.topology.members(4).keys().cloned().collect();
    assert!(members.contains(&"p8".to_string()) && members.contains(&"p9".to_string()), "{members:?}");
    assert_eq!(state.topology.hosts(&party("alice"), 5), Some("p8"), "a hosting signed before P1 re-folds");
    assert_eq!(state.topology.hosts(&party("bob"), 5), Some("p8"));
}

/// **A verdict the previous process ordered can land after the live head**, for a tree the
/// history held. No aggregation here settles that tree, so the verdict is read back on the
/// live path too, and a replay draws it again.
#[tokio::test]
async fn a_verdict_landing_after_the_live_head_is_remembered() {
    let tree = tree_at(9, LT);
    let mut first = Running::start(config(), 0);
    let batch = reject(&mut first, &tree, LT).await;

    let mut second = Running::start(config(), 2);
    second.send(submit(0, LT, &tree)).await;
    second.send(answer(1, LT, &tree, false)).await;
    second.send(message(2, "mediator", LT, batch.clone())).await;
    second.quiet().await;
    second.send(submit(3, LT, &tree)).await;
    assert_eq!(second.next().await, batch, "the late verdict was not remembered");
}

/// Answers `StaleRelease` to any batch that releases locks, and orders every other one.
#[derive(Clone)]
struct Stale {
    handed: mpsc::UnboundedSender<Vec<Envelope>>,
}

impl Orderer for Stale {
    fn domain_time(&self) -> impl std::future::Future<Output = Result<i64, OrderError>> + Send {
        std::future::ready(Ok(LT))
    }

    fn order(&self, item: OrderItem) -> impl std::future::Future<Output = Result<u64, OrderError>> + Send {
        let answer = match item.release {
            Some(r) => Err(OrderError::StaleRelease { release: r.holder }),
            None => { let _ = self.handed.send(item.envelopes); Ok(0) }
        };
        std::future::ready(answer)
    }
}

/// **An approve whose locks had expired goes out as a `timeout` reject, and the root is
/// remembered as that reject** (N8). A replay draws the reject again, never the approve's
/// settlement notice, which would tell a recipient the root was approved.
#[tokio::test]
async fn an_approve_that_fell_back_to_a_reject_is_remembered_as_the_reject() {
    let (handed, ordered) = mpsc::unbounded_channel();
    let (inbox, rx) = mpsc::channel(64);
    tokio::spawn(mediator::run_from(Stale { handed }, config(), rx, 0));
    let mut m = Running { inbox, ordered };
    let tree = tree_at(10, LT);
    let mut locked = submit(0, LT, &tree);
    locked.nullifiers = vec![vec![7; 32]];
    m.send(locked).await;
    m.send(answer(1, LT, &tree, true)).await;
    let fallback = m.next().await;
    let verdict = verdict_of(&fallback);
    assert!(!verdict.approve && verdict.reason.map(|r| r.code) == Some(ReasonCode::Timeout));

    // Long enough for the ordering task's answer to reach the loop.
    tokio::time::sleep(Duration::from_millis(100)).await;
    m.send(submit(2, LT, &tree)).await;
    assert_eq!(m.next().await, fallback, "a replay drew the approve's notice");
}
