//! The chain reader against a real `solana-test-validator` and a real relay.
//!
//! **Every test here is `#[ignore]`d, and the validator group runs them with `--ignored`**, as
//! `solana_orderer.rs`'s are. Each test isolates itself with a fresh relay key, so each reads a
//! counter that starts at 0.

use altcanton_chain::testing as common;

use altcanton_chain::reader::{self, ReadError, ReaderConfig, Start};
use altcanton_chain::relay::{self, MemberKeys, MemberView};
use altcanton_chain::solana::{self, counter_address, SolanaOrderer, Timing};
use altcanton_chain::{Delivery, Orderer};
use altcanton_proto::relay_proto::relay_client::RelayClient;
use altcanton_proto::relay_proto::relay_server::{Relay, RelayServer};
use altcanton_proto::relay_proto::{AcknowledgeRequest, AcknowledgeResponse, FetchRequest, FetchResponse,
    StoreRequest, StoreResponse};
use altcanton_proto::Envelope;
use altcanton_sync::RelayService;
use altcanton_validation::batch::{Batch, Delivered, Members, BROADCAST};
use altcanton_validation::Hash;
use common::{fund, rpc, validator};
use solana_client::rpc_client::GetConfirmedSignaturesForAddress2Config;
use solana_client::rpc_config::RpcSendTransactionConfig;
use solana_commitment_config::CommitmentConfig;
use solana_instruction::{AccountMeta, Instruction};
use solana_keypair::Keypair;
use solana_message::Message;
use solana_signature::Signature;
use solana_signer::Signer;
use solana_transaction::Transaction;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_stream::StreamExt;
use tonic::transport::Server;

struct Net {
    relay: Arc<Keypair>,
    p1: Keypair,
    p2: Keypair,
    keys: MemberKeys,
    relay_url: String,
    dir: std::path::PathBuf,
}

impl Drop for Net {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); }
}

async fn serve<R: Relay>(relay: R) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(Server::builder().add_service(RelayServer::new(relay))
        .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener)));
    format!("http://{addr}")
}

/// A funded relay with its counter initialized, two funded members, and an honest relay service.
async fn net() -> Net { net_with(true).await }

/// The same network, with the counter created only when `initialized` says so.
async fn net_with(initialized: bool) -> Net {
    let v = validator().await;
    let (relay, p1, p2) = (Arc::new(Keypair::new()), Keypair::new(), Keypair::new());
    let (r, a, b) = (relay.pubkey(), p1.pubkey(), p2.pubkey());
    tokio::join!(fund(v, &r), fund(v, &a), fund(v, &b));
    if initialized {
        // p2 is the mediator, the one key that may release (piece 4).
        solana::initialize(&rpc(v), &relay, &p2.pubkey(), LOCK_TTL).await.unwrap();
    }
    let keys = MemberKeys::new([("p1", p1.pubkey()), ("p2", p2.pubkey())]).unwrap();
    let dir = std::env::temp_dir().join(format!("altcanton-relay-{}", relay.pubkey()));
    std::fs::create_dir(&dir).unwrap();
    let relay_url = serve(RelayService::new(relay.clone(), MemberView::fixed(keys.clone()), dir.clone())).await;
    Net { relay, p1, p2, keys, relay_url, dir }
}

/// N9's `D` at its default, 60 s in microseconds of record time (issue #310).
const LOCK_TTL: u64 = 60_000_000;

const TIMING: Timing = Timing { finality_timeout: Duration::from_secs(60), poll_interval: Duration::from_millis(50) };
/// The design's seventh group, this repository's sixth, passes `--poll-interval-ms 50`.
const POLL: Duration = Duration::from_millis(50);
const FETCH_TIMEOUT: Duration = Duration::from_secs(5);

async fn orderer(net: &Net, id: &str, key: &Keypair) -> SolanaOrderer {
    SolanaOrderer::new(id.to_string(), key.insecure_clone(), net.relay.pubkey(), MemberView::fixed(net.keys.clone()),
        RelayClient::connect(net.relay_url.clone()).await.unwrap(),
        solana_client::nonblocking::rpc_client::RpcClient::new(validator().await.rpc_url.clone()), TIMING).unwrap()
}

fn config(net: &Net, id: &str, key: &Keypair, relay_url: &str) -> ReaderConfig {
    ReaderConfig { id: id.into(), keypair: key.insecure_clone(), relay_key: net.relay.pubkey(),
        members: MemberView::fixed(net.keys.clone()), relay_uri: relay_url.into(), relay_tls: None, rpc_url: String::new(),
        poll_interval: POLL, fetch_timeout: FETCH_TIMEOUT, domain: "domain-a".into(), own_leaves_from: 0 }
}

type Deliveries = tokio_stream::wrappers::ReceiverStream<Result<Delivery, ReadError>>;

async fn reading(net: &Net, id: &str, key: &Keypair, start: Start) -> Deliveries {
    let mut config = config(net, id, key, &net.relay_url);
    config.rpc_url = validator().await.rpc_url.clone();
    reader::read(config, start).await.unwrap()
}

/// The next item, within a bound that turns a reader that stalls into a failure.
async fn item(stream: &mut Deliveries) -> Result<Delivery, ReadError> {
    tokio::time::timeout(Duration::from_secs(30), stream.next()).await
        .expect("the reader delivered nothing within 30 s").expect("the reader's stream ended")
}

async fn delivery(stream: &mut Deliveries) -> Delivery { item(stream).await.unwrap() }

fn to(recipients: &[&str], payload: &str) -> Envelope {
    Envelope::to(recipients.iter().map(|r| r.to_string()).collect(), payload.as_bytes().to_vec())
}

fn all(payload: &str) -> Envelope { Envelope::broadcast(payload.as_bytes().to_vec()) }

fn payloads(d: &Delivery) -> Vec<String> {
    d.message.envelopes.iter().map(|e| String::from_utf8(e.payload.clone()).unwrap()).collect()
}

/// Three batches from two members. Every member sees every sequence, carrying its own envelopes
/// and the broadcasts in batch order, exactly as the in-memory sequencer delivers them. `p1` is
/// addressed nothing in the second batch, so its delivery is empty.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_live_reader_delivers_every_order_in_counter_order() {
    let net = net().await;
    let mut r1 = reading(&net, "p1", &net.p1, Start::Live).await;
    let mut r2 = reading(&net, "p2", &net.p2, Start::Live).await;
    let (o1, o2) = (orderer(&net, "p1", &net.p1).await, orderer(&net, "p2", &net.p2).await);
    assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], "a to p2"), all("a to all")]).await.unwrap(), 0);
    assert_eq!(o2.submit("p2".into(), vec![to(&["p2"], "b to p2")]).await.unwrap(), 1);
    assert_eq!(o1.submit("p1".into(), vec![to(&["p1", "p2"], "c to both"), all("c to all"), to(&["p2"], "c to p2")])
        .await.unwrap(), 2);

    let seen: Vec<Delivery> = vec![delivery(&mut r1).await, delivery(&mut r1).await, delivery(&mut r1).await];
    assert_eq!(seen.iter().map(|d| d.message.sequence).collect::<Vec<_>>(), vec![0, 1, 2]);
    assert_eq!(seen.iter().map(|d| d.message.sender.as_str()).collect::<Vec<_>>(), vec!["p1", "p2", "p1"]);
    // Piece 2a: the reader stamps its configured domain on every message.
    assert!(seen.iter().all(|d| d.message.domain == "domain-a"));
    assert_eq!(payloads(&seen[0]), vec!["a to all"]);
    assert!(seen[1].message.envelopes.is_empty(), "p1 was addressed nothing at sequence 1");
    assert_eq!(payloads(&seen[2]), vec!["c to both", "c to all"]);
    assert_eq!(seen[2].message.envelopes[0].recipients, vec!["p1".to_string(), "p2".to_string()]);
    // The ledger time design's L1: the record time the program stamped reaches the message, never
    // going backwards, and it is the cluster's clock, which on this validator tracks the host's.
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_micros() as i64;
    let times: Vec<i64> = seen.iter().map(|d| d.message.record_time).collect();
    assert!(times.windows(2).all(|w| w[0] <= w[1]), "{times:?}");
    assert!(times.iter().all(|t| (now - 120_000_000..=now + 5_000_000).contains(t)), "{now} {times:?}");
    // Issue #128: each delivery names the root the chain ordered, which the relay stored under that
    // name, three distinct ones. The synchronizer's relay tells an ordered batch from an orphan by it.
    let roots: Vec<_> = seen.iter().map(|d| d.root.expect("a chain delivery names its root")).collect();
    assert!(roots.iter().all(|r| net.dir.join(format!("{r}.batch")).exists()), "{roots:?}");
    assert!(roots[0] != roots[1] && roots[1] != roots[2] && roots[0] != roots[2], "{roots:?}");

    let theirs: Vec<Delivery> = vec![delivery(&mut r2).await, delivery(&mut r2).await, delivery(&mut r2).await];
    assert_eq!(payloads(&theirs[0]), vec!["a to p2", "a to all"]);
    assert_eq!(payloads(&theirs[1]), vec!["b to p2"]);
    assert_eq!(payloads(&theirs[2]), vec!["c to both", "c to all", "c to p2"]);

    // Each delivery names the transaction that ordered it, and both readers name the same one.
    for (mine, other) in seen.iter().zip(&theirs) {
        let cursor = mine.cursor.as_deref().expect("a chain delivery carries its cursor");
        cursor.parse::<Signature>().expect("the cursor is a signature");
        assert_eq!(mine.cursor, other.cursor);
    }
    assert_ne!(seen[0].cursor, seen[1].cursor);
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_live_reader_starts_at_the_counter_and_skips_what_came_before() {
    let net = net().await;
    let o1 = orderer(&net, "p1", &net.p1).await;
    assert_eq!(o1.submit("p1".into(), vec![all("before")]).await.unwrap(), 0);
    let mut r2 = reading(&net, "p2", &net.p2, Start::Live).await;
    assert_eq!(o1.submit("p1".into(), vec![all("after")]).await.unwrap(), 1);
    let first = delivery(&mut r2).await;
    assert_eq!((first.message.sequence, payloads(&first)), (1, vec!["after".to_string()]));
}

/// A counter that does not exist yet reads as 0, which is what `initialize` writes. 3.3 may start
/// a participant before the synchronizer creates the counter, and it must then read from 0.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_live_reader_started_before_initialize_reads_from_zero() {
    let net = net_with(false).await;
    let mut r2 = reading(&net, "p2", &net.p2, Start::Live).await;
    solana::initialize(&rpc(validator().await), &net.relay, &net.p2.pubkey(), LOCK_TTL).await.unwrap();
    let o1 = orderer(&net, "p1", &net.p1).await;
    assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], "first")]).await.unwrap(), 0);
    let first = delivery(&mut r2).await;
    assert_eq!((first.message.sequence, payloads(&first)), (0, vec!["first".to_string()]));
}

/// A restarted participant resumes after the signature stored beside its watermark, and gets
/// exactly the sequences after it, each carrying the cursor the first reader saw.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_resumed_reader_replays_from_its_cursor_without_a_gap() {
    let net = net().await;
    let mut first = reading(&net, "p2", &net.p2, Start::Live).await;
    let o1 = orderer(&net, "p1", &net.p1).await;
    for n in 0..3 {
        assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], &format!("n{n}"))]).await.unwrap(), n);
    }
    let seen = [delivery(&mut first).await, delivery(&mut first).await, delivery(&mut first).await];
    let signature = seen[0].cursor.as_deref().unwrap().parse().unwrap();
    let mut resumed = reading(&net, "p2", &net.p2, Start::After { next: 1, signature }).await;
    assert_eq!(delivery(&mut resumed).await, seen[1]);
    assert_eq!(delivery(&mut resumed).await, seen[2]);
    assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], "n3")]).await.unwrap(), 3);
    assert_eq!(delivery(&mut resumed).await.message.sequence, 3);
}

/// The slot each delivery's transaction landed in.
async fn slots(deliveries: &[Delivery]) -> Vec<u64> {
    let client = rpc(validator().await);
    let mut out = Vec::new();
    for d in deliveries {
        let signature: Signature = d.cursor.as_deref().unwrap().parse().unwrap();
        let config = solana_client::rpc_config::RpcTransactionConfig {
            encoding: None, commitment: Some(CommitmentConfig::finalized()), max_supported_transaction_version: Some(0) };
        out.push(client.get_transaction_with_config(&signature, config).await.unwrap().slot);
    }
    out
}

/// The RPC does not define the order within a slot. Orders submitted at once share slots, and the
/// reader delivers them in counter order; a reader resumed after any of them gets exactly the rest.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn orders_that_share_a_slot_arrive_in_counter_order_and_resume_from_any_of_them() {
    let net = net().await;
    let mut r2 = reading(&net, "p2", &net.p2, Start::Live).await;
    let (o1, o2) = (orderer(&net, "p1", &net.p1).await, orderer(&net, "p2", &net.p2).await);
    let batch = |n: u32| vec![to(&["p2"], &format!("n{n}"))];
    let (a, b, c, d, e, f) = tokio::join!(o1.submit("p1".into(), batch(0)), o2.submit("p2".into(), batch(1)),
        o1.submit("p1".into(), batch(2)), o2.submit("p2".into(), batch(3)), o1.submit("p1".into(), batch(4)),
        o2.submit("p2".into(), batch(5)));
    for r in [a, b, c, d, e, f] { r.unwrap(); }
    let mut seen = Vec::new();
    for _ in 0..6 { seen.push(delivery(&mut r2).await); }
    assert_eq!(seen.iter().map(|d| d.message.sequence).collect::<Vec<_>>(), vec![0, 1, 2, 3, 4, 5]);

    let slots = slots(&seen).await;
    let shared: Vec<usize> = (1..6).filter(|&i| slots[i] == slots[i - 1]).collect();
    eprintln!("MEASURED slots of six concurrent orders: {slots:?}");
    assert!(!shared.is_empty(), "no two orders shared a slot ({slots:?}), so this run measured nothing");
    for i in shared {
        // `seen[i - 1]` shares its slot with `seen[i]`, and a resume after it must still get `seen[i]`.
        let signature = seen[i - 1].cursor.as_deref().unwrap().parse().unwrap();
        let mut resumed = reading(&net, "p2", &net.p2, Start::After { next: i as u64, signature }).await;
        for expected in &seen[i..] {
            assert_eq!(&delivery(&mut resumed).await, expected, "resumed after sequence {}", i - 1);
        }
    }
}

/// Send `instructions` signed by `payer`, preflight skipped, and wait for finalized.
async fn send_raw(payer: &Keypair, instructions: &[Instruction]) -> Signature {
    let client = rpc(validator().await);
    let blockhash = client.get_latest_blockhash_with_commitment(CommitmentConfig::finalized()).await.unwrap().0;
    let tx = Transaction::new(&[payer], Message::new(instructions, Some(&payer.pubkey())), blockhash);
    let config = RpcSendTransactionConfig { skip_preflight: true, ..RpcSendTransactionConfig::default() };
    let signature = client.send_transaction_with_config(&tx, config).await.unwrap();
    let started = std::time::Instant::now();
    loop {
        let status = client.get_signature_statuses(&[signature]).await.unwrap().value[0].clone();
        if status.is_some_and(|s| s.satisfies_commitment(CommitmentConfig::finalized())) { return signature; }
        assert!(started.elapsed() < Duration::from_secs(30), "{signature} did not finalize in 30 s");
        tokio::time::sleep(POLL).await;
    }
}

/// An order with the relay's genuine receipt, sent by hand. `Relay.Store` would refuse a stranger,
/// and an order needs no store to take a sequence.
fn order_with_receipt(relay: &Keypair, submitter: &solana_address::Address, root: &Hash) -> Vec<Instruction> {
    let receipt = relay::receipt_message(root, submitter, i64::MAX);
    let signature = relay.sign_message(&receipt);
    vec![solana::receipt_instruction(&relay.pubkey(), &receipt, &signature),
        solana::order_instruction(submitter, &relay.pubkey(), root, &[], None, None)]
}

/// §5A's ninth rule keeps a sender opaque: an order signed by a key no member holds is delivered
/// with no envelopes, under that key. The relay is never asked, and a fetch would fail here,
/// because no batch sits under this root.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn an_order_by_a_key_no_member_holds_is_delivered_empty_under_that_key() {
    let net = net().await;
    let mut r2 = reading(&net, "p2", &net.p2, Start::Live).await;
    let stranger = Keypair::new();
    fund(validator().await, &stranger.pubkey()).await;
    send_raw(&stranger, &order_with_receipt(&net.relay, &stranger.pubkey(), &Hash([4; 32]))).await;
    let first = delivery(&mut r2).await;
    assert_eq!((first.message.sequence, first.message.sender.as_str()), (0, stranger.pubkey().to_string().as_str()));
    assert!(first.message.envelopes.is_empty());
    let o1 = orderer(&net, "p1", &net.p1).await;
    assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], "after")]).await.unwrap(), 1);
    assert_eq!(payloads(&delivery(&mut r2).await), vec!["after"]);
}

/// Every signature in the counter's history at finalized.
async fn history(net: &Net) -> Vec<String> {
    rpc(validator().await).get_signatures_for_address_with_config(&counter_address(&net.relay.pubkey()),
        GetConfirmedSignaturesForAddress2Config { commitment: Some(CommitmentConfig::finalized()),
            ..GetConfirmedSignaturesForAddress2Config::default() })
        .await.unwrap().into_iter().map(|s| s.signature).collect()
}

/// A transfer of one lamport from `p1` to `p2` that lists the counter as a spare account, which
/// puts it in the counter's history. It returns once the transfer is there.
async fn transfer_naming_the_counter(net: &Net) -> Signature {
    let mut data = 2u32.to_le_bytes().to_vec();
    data.extend_from_slice(&1u64.to_le_bytes());
    let transfer = Instruction { program_id: solana_sdk_ids::system_program::ID, data, accounts: vec![
        AccountMeta::new(net.p1.pubkey(), true), AccountMeta::new(net.p2.pubkey(), false),
        AccountMeta::new_readonly(counter_address(&net.relay.pubkey()), false)] };
    let signature = send_raw(&net.p1, &[transfer]).await;
    assert!(history(net).await.contains(&signature.to_string()), "the transfer must be in the counter's history");
    signature
}

/// A transfer that lists the counter as a spare account lands in the counter's history, and it is
/// not an order. The reader skips it, and the sequences on either side stay consecutive.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_transaction_that_names_the_counter_and_is_not_an_order_is_skipped() {
    let net = net().await;
    let mut r2 = reading(&net, "p2", &net.p2, Start::Live).await;
    let o1 = orderer(&net, "p1", &net.p1).await;
    assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], "before")]).await.unwrap(), 0);
    transfer_naming_the_counter(&net).await;
    assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], "after")]).await.unwrap(), 1);
    assert_eq!(payloads(&delivery(&mut r2).await), vec!["before"]);
    let second = delivery(&mut r2).await;
    assert_eq!((second.message.sequence, payloads(&second)), (1, vec!["after".to_string()]));
}

/// An order with no receipt fails on chain and stays in the history. It assigned nothing.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_failed_order_in_the_history_is_skipped() {
    let net = net().await;
    let mut r2 = reading(&net, "p2", &net.p2, Start::Live).await;
    let failed = send_raw(&net.p1, &[solana::order_instruction(&net.p1.pubkey(), &net.relay.pubkey(), &Hash([4; 32]), &[], None, None)])
        .await;
    assert!(history(&net).await.contains(&failed.to_string()), "the failed order must be in the counter's history");
    let o1 = orderer(&net, "p1", &net.p1).await;
    assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], "first")]).await.unwrap(), 0);
    let first = delivery(&mut r2).await;
    assert_eq!((first.message.sequence, payloads(&first)), (0, vec!["first".to_string()]));
}

/// The counter's `next` at a commitment level.
async fn counter_at(net: &Net, commitment: CommitmentConfig) -> u64 {
    let account = rpc(validator().await).get_account_with_commitment(&counter_address(&net.relay.pubkey()), commitment)
        .await.unwrap().value.unwrap();
    u64::from_le_bytes(account.data[40..48].try_into().unwrap())
}

/// The design's commitment rule: an order the cluster has confirmed and not finalized is not
/// delivered. **The finalized counter pins it, not a timer**: it only grows, so if it already
/// counts the order when the delivery arrives, the delivery waited for finality.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_confirmed_order_is_not_delivered_before_it_is_finalized() {
    let net = net().await;
    let mut r2 = reading(&net, "p2", &net.p2, Start::Live).await;
    let o1 = orderer(&net, "p1", &net.p1).await;
    let submit = tokio::spawn(async move { o1.submit("p1".into(), vec![to(&["p2"], "x")]).await });
    while counter_at(&net, CommitmentConfig::confirmed()).await == 0 { tokio::time::sleep(Duration::from_millis(10)).await; }
    assert_eq!(counter_at(&net, CommitmentConfig::finalized()).await, 0,
        "the order was final by the time it was confirmed, so this run measured nothing");
    let first = delivery(&mut r2).await;
    let finalized = counter_at(&net, CommitmentConfig::finalized()).await;
    assert_eq!(first.message.sequence, 0);
    assert!(finalized >= 1, "sequence 0 arrived while the finalized counter read {finalized}");
    assert_eq!(submit.await.unwrap().unwrap(), 0);
}

/// A validator whose ledger was reset no longer holds the signature a participant stopped at.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_cursor_the_ledger_does_not_hold_stops_the_reader() {
    let net = net().await;
    let gone = Signature::from([7; 64]);
    let mut r2 = reading(&net, "p2", &net.p2, Start::After { next: 3, signature: gone }).await;
    let err = item(&mut r2).await.unwrap_err();
    assert!(matches!(&err, ReadError::LedgerGone { signature } if *signature == gone.to_string()), "{err}");
    assert!(r2.next().await.is_none(), "a stop ends the stream");
}

/// **A cursor pruned while the chain was idle is not a reset.** A validator that limits its
/// ledger prunes the last order a node read once nothing has been ordered for long enough; the
/// counter still reads the node's `next`, so nothing was lost, and the reader reads on. Seen on
/// the Mac on 2026-09-28: the Solana demo's three readers stopped together with `LedgerGone`
/// about four minutes after its last order, on a validator that was not reset. A signature the
/// ledger never held stands in for the forgotten one here.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_cursor_pruned_while_nothing_was_ordered_is_read_past() {
    let net = net().await;
    let o1 = orderer(&net, "p1", &net.p1).await;
    assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], "before")]).await.unwrap(), 0);
    let pruned = Signature::from([9; 64]);
    let mut r2 = reading(&net, "p2", &net.p2, Start::After { next: 1, signature: pruned }).await;
    assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], "after")]).await.unwrap(), 1);
    let d = delivery(&mut r2).await;
    assert_eq!((d.message.sequence, payloads(&d)), (1, vec!["after".to_string()]));
}

/// What the RPC proxy changes. Each field is read on every call, so a test can change one while a
/// reader runs.
#[derive(Default)]
struct Tamper {
    /// The `getSignaturesForAddress` calls seen.
    listings: AtomicUsize,
    /// Signatures removed from every listing.
    hidden: Mutex<Vec<String>>,
    /// A signature moved to the top of its slot in every listing, which the RPC's undefined order
    /// within a slot permits.
    lead: Mutex<Option<String>>,
    /// Signatures whose `getTransaction` answers a transaction that does not decode.
    garbled: Mutex<Vec<String>>,
    /// Signatures whose `getTransaction` answers error -32015, a version the read did not ask for.
    unsupported: Mutex<Vec<String>>,
    /// While set, every `getSignaturesForAddress` answers a server error.
    down: AtomicBool,
    /// The listings refused while `down` was set.
    refused: AtomicUsize,
}

/// A plain HTTP/1.1 proxy in front of the validator's RPC port, which applies `tamper` to the calls
/// it names and forwards every other call untouched.
async fn rpc_proxy(target: String, tamper: Arc<Tamper>) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let http = reqwest::Client::new();
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let (target, http, tamper) = (target.clone(), http.clone(), tamper.clone());
            tokio::spawn(async move {
                let mut buf = Vec::new();
                loop {
                    let Some(end) = read_request(&mut socket, &mut buf).await else { return };
                    let request: Vec<u8> = buf.drain(..end).collect();
                    let split = request.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
                    let json: serde_json::Value = serde_json::from_slice(&request[split..]).unwrap();
                    let method = json["method"].as_str().unwrap_or("").to_string();
                    let signature = json["params"][0].as_str().unwrap_or("").to_string();
                    let error = |code: i64, message: &str| serde_json::to_vec(&serde_json::json!(
                        {"jsonrpc": "2.0", "id": json["id"], "error": {"code": code, "message": message}})).unwrap();
                    let listing = method == "getSignaturesForAddress";
                    if listing { tamper.listings.fetch_add(1, Ordering::SeqCst); }
                    let answer = if listing && tamper.down.load(Ordering::SeqCst) {
                        tamper.refused.fetch_add(1, Ordering::SeqCst);
                        error(-32000, "the proxy is down")
                    } else if method == "getTransaction" && tamper.unsupported.lock().unwrap().contains(&signature) {
                        error(-32015, "Transaction version (1) is not supported by the requesting client")
                    } else {
                        let answer = http.post(&target).header("content-type", "application/json")
                            .body(request[split..].to_vec()).send().await.unwrap().bytes().await.unwrap().to_vec();
                        let mut value: serde_json::Value = serde_json::from_slice(&answer).unwrap();
                        if listing && let Some(entries) = value["result"].as_array_mut() {
                            let hidden = tamper.hidden.lock().unwrap().clone();
                            entries.retain(|e| !hidden.iter().any(|h| e["signature"] == h.as_str()));
                            let lead = tamper.lead.lock().unwrap().clone();
                            if let Some(i) = lead.and_then(|l| entries.iter().position(|e| e["signature"] == l.as_str())) {
                                let slot = entries[i]["slot"].clone();
                                let top = entries.iter().position(|e| e["slot"] == slot).unwrap();
                                let moved = entries.remove(i);
                                entries.insert(top, moved);
                            }
                        }
                        if method == "getTransaction" && tamper.garbled.lock().unwrap().contains(&signature) {
                            value["result"]["transaction"][0] = serde_json::Value::from("!! not base64 !!");
                        }
                        serde_json::to_vec(&value).unwrap()
                    };
                    let head = format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n",
                        answer.len());
                    if socket.write_all(head.as_bytes()).await.is_err() { return; }
                    if socket.write_all(&answer).await.is_err() { return; }
                }
            });
        }
    });
    format!("http://{addr}")
}

/// The length of the first whole request in `buf`, reading more as needed. `None` at end of stream.
async fn read_request(socket: &mut tokio::net::TcpStream, buf: &mut Vec<u8>) -> Option<usize> {
    loop {
        if let Some(split) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..split]).to_ascii_lowercase();
            let len: usize = head.lines().find_map(|l| l.strip_prefix("content-length:"))
                .map(|v| v.trim().parse().unwrap()).unwrap_or(0);
            if buf.len() >= split + 4 + len { return Some(split + 4 + len); }
        }
        let mut chunk = [0u8; 8192];
        match socket.read(&mut chunk).await {
            Ok(0) | Err(_) => return None,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
}

/// `--poll-interval-ms` sets how often the reader pages the history. An idle reader at 200 ms pages
/// it about ten times in two seconds; one with no interval would page it hundreds of times.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn an_idle_reader_pages_the_history_once_per_poll_interval() {
    let net = net().await;
    let tamper = Arc::new(Tamper::default());
    let mut config = config(&net, "p2", &net.p2, &net.relay_url);
    config.rpc_url = rpc_proxy(validator().await.rpc_url.clone(), tamper.clone()).await;
    config.poll_interval = Duration::from_millis(200);
    let _r2 = reader::read(config, Start::Live).await.unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    let n = tamper.listings.load(Ordering::SeqCst);
    eprintln!("MEASURED history pages in 2 s at a 200 ms interval: {n}");
    assert!((5..=11).contains(&n), "{n} pages in 2 s at a 200 ms interval");
}

/// The apply loop drops its stream when it stops. An idle reader never sends, so only the closed
/// channel tells it, and it must then stop paging rather than outlive every consumer.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_reader_whose_stream_is_dropped_stops_paging() {
    let net = net().await;
    let tamper = Arc::new(Tamper::default());
    let mut config = config(&net, "p2", &net.p2, &net.relay_url);
    config.rpc_url = rpc_proxy(validator().await.rpc_url.clone(), tamper.clone()).await;
    let r2 = reader::read(config, Start::Live).await.unwrap();
    // The reader pages through the proxy before the drop, or this test would measure nothing.
    while tamper.listings.load(Ordering::SeqCst) == 0 { tokio::time::sleep(POLL).await; }
    drop(r2);
    tokio::time::sleep(Duration::from_millis(500)).await;
    let then = tamper.listings.load(Ordering::SeqCst);
    // Twenty polls' worth at 50 ms.
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(tamper.listings.load(Ordering::SeqCst), then, "the reader kept paging after its stream was dropped");
}

/// Two orders from `p1`, each final before the next is sent, and a reader of `p2`'s that resumes
/// after `initialize` through a proxy hiding order 0. It returns the reader and the proxy's tamper.
async fn a_reader_missing_order_zero(net: &Net) -> (Deliveries, Arc<Tamper>) {
    let o1 = orderer(net, "p1", &net.p1).await;
    assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], "hidden")]).await.unwrap(), 0);
    assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], "seen")]).await.unwrap(), 1);
    // Newest first, and each order finalized before the next was sent, so they sit in this order.
    let listed = history(net).await;
    assert_eq!(listed.len(), 3, "initialize and two orders: {listed:?}");
    let (order0, initialize) = (listed[1].clone(), listed[2].parse().unwrap());
    let tamper = Arc::new(Tamper { hidden: Mutex::new(vec![order0]), ..Tamper::default() });
    let mut config = config(net, "p2", &net.p2, &net.relay_url);
    config.rpc_url = rpc_proxy(validator().await.rpc_url.clone(), tamper.clone()).await;
    (reader::read(config, Start::After { next: 0, signature: initialize }).await.unwrap(), tamper)
}

/// A history that hides an order is a history that lies, and the counter proves it: a later
/// sequence is there and an earlier one is not. The reader waits the fetch timeout for the order to
/// appear, then stops, rather than skipping it or waiting for ever.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_history_that_hides_an_order_stops_the_reader_with_a_gap() {
    let net = net().await;
    let (mut r2, _) = a_reader_missing_order_zero(&net).await;
    let started = std::time::Instant::now();
    let err = item(&mut r2).await.unwrap_err();
    assert!(matches!(err, ReadError::Gap { expected: 0, found: 1 }), "{err}");
    assert!(started.elapsed() >= FETCH_TIMEOUT - POLL, "the gap stopped the reader after {:?}", started.elapsed());
}

/// A gap the history closes within the fetch timeout is waited out. The cursor stays before the
/// gap, so the next pass lists the missing order, and both orders are delivered in counter order.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_history_that_hides_an_order_briefly_still_delivers_it() {
    let net = net().await;
    let (mut r2, tamper) = a_reader_missing_order_zero(&net).await;
    tokio::time::sleep(Duration::from_secs(1)).await;
    tamper.hidden.lock().unwrap().clear();
    let (first, second) = (delivery(&mut r2).await, delivery(&mut r2).await);
    assert_eq!((first.message.sequence, payloads(&first)), (0, vec!["hidden".to_string()]));
    assert_eq!((second.message.sequence, payloads(&second)), (1, vec!["seen".to_string()]));
}

/// Each gap gets the whole fetch timeout from when the reader meets it. The proxy hides orders 0
/// and 2. Order 0 appears a second before its timeout would run out, so the pass that delivers 0
/// and 1 meets the gap at 2 with the first gap's clock nearly spent. Order 2 appears two seconds
/// later, past the first gap's timeout and well within its own.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_second_gap_gets_its_own_fetch_timeout() {
    let net = net().await;
    let o1 = orderer(&net, "p1", &net.p1).await;
    for n in 0..4u64 {
        assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], &format!("n{n}"))]).await.unwrap(), n);
    }
    // Newest first, and each order finalized before the next was sent, so they sit in this order.
    let listed = history(&net).await;
    assert_eq!(listed.len(), 5, "initialize and four orders: {listed:?}");
    let (order0, order2, initialize) = (listed[3].clone(), listed[1].clone(), listed[4].parse().unwrap());
    let tamper = Arc::new(Tamper { hidden: Mutex::new(vec![order0.clone(), order2]), ..Tamper::default() });
    let mut config = config(&net, "p2", &net.p2, &net.relay_url);
    config.rpc_url = rpc_proxy(validator().await.rpc_url.clone(), tamper.clone()).await;
    let mut r2 = reader::read(config, Start::After { next: 0, signature: initialize }).await.unwrap();

    tokio::time::sleep(FETCH_TIMEOUT - Duration::from_secs(1)).await;
    tamper.hidden.lock().unwrap().retain(|s| *s != order0);
    let (first, second) = (delivery(&mut r2).await, delivery(&mut r2).await);
    assert_eq!((first.message.sequence, second.message.sequence), (0, 1));

    tokio::time::sleep(Duration::from_secs(2)).await;
    tamper.hidden.lock().unwrap().clear();
    let (third, fourth) = (delivery(&mut r2).await, delivery(&mut r2).await);
    assert_eq!((third.message.sequence, payloads(&third)), (2, vec!["n2".to_string()]));
    assert_eq!((fourth.message.sequence, payloads(&fourth)), (3, vec!["n3".to_string()]));
}

/// The RPC does not define the order within a slot, so a listing may put an order below `next`
/// above one at `next` in the same slot. Six orders submitted at once share a slot, and a seventh
/// lands in a later one. The proxy moves the order just below `next` to the top of its slot.
///
/// **The later order is what makes the paging stop matter.** A stop at the first entry below `next`
/// collects the seventh order, breaks on the moved one, and never reaches the order at `next`. The
/// seventh then reads as a gap, which holds the cursor, so every pass breaks the same way and the
/// reader stops with `Gap`. The slot-bound stop reads the rest of the slot and delivers them all.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_slot_listed_out_of_counter_order_still_delivers_every_order() {
    let net = net().await;
    let mut live = reading(&net, "p2", &net.p2, Start::Live).await;
    let (o1, o2) = (orderer(&net, "p1", &net.p1).await, orderer(&net, "p2", &net.p2).await);
    let batch = |n: u32| vec![to(&["p2"], &format!("n{n}"))];
    let (a, b, c, d, e, f) = tokio::join!(o1.submit("p1".into(), batch(0)), o2.submit("p2".into(), batch(1)),
        o1.submit("p1".into(), batch(2)), o2.submit("p2".into(), batch(3)), o1.submit("p1".into(), batch(4)),
        o2.submit("p2".into(), batch(5)));
    for r in [a, b, c, d, e, f] { r.unwrap(); }
    assert_eq!(o1.submit("p1".into(), batch(6)).await.unwrap(), 6);
    let mut seen = Vec::new();
    for _ in 0..7 { seen.push(delivery(&mut live).await); }
    let slots = slots(&seen).await;
    let i = (1..6).find(|&i| slots[i] == slots[i - 1])
        .unwrap_or_else(|| panic!("no two of six orders shared a slot ({slots:?}), so this run measured nothing"));
    assert!(slots[6] > slots[i], "the seventh order shares the slot ({slots:?}), so this run measured nothing");
    // The reader resumes after the order before the moved one, or after `initialize`.
    let after = match i {
        1 => history(&net).await.last().unwrap().clone(),
        _ => seen[i - 2].cursor.clone().unwrap(),
    };
    let tamper = Arc::new(Tamper { lead: Mutex::new(seen[i - 1].cursor.clone()), ..Tamper::default() });
    let mut config = config(&net, "p2", &net.p2, &net.relay_url);
    config.rpc_url = rpc_proxy(validator().await.rpc_url.clone(), tamper).await;
    let mut resumed = reader::read(config, Start::After { next: i as u64, signature: after.parse().unwrap() })
        .await.unwrap();
    for expected in &seen[i..] {
        assert_eq!(&delivery(&mut resumed).await, expected, "resumed at sequence {i}");
    }
}

/// A transaction naming the counter that the RPC cannot return as one of ours is not an order, on
/// every read. The reader skips it rather than retrying until the fetch timeout stops every node.
/// The proxy makes one stranger's transaction undecodable and answers -32015 for another.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_transaction_the_rpc_cannot_return_as_an_order_is_skipped() {
    let net = net().await;
    let (garbled, unsupported) = (transfer_naming_the_counter(&net).await, transfer_naming_the_counter(&net).await);
    let initialize = history(&net).await.last().unwrap().parse().unwrap();
    let tamper = Arc::new(Tamper { garbled: Mutex::new(vec![garbled.to_string()]),
        unsupported: Mutex::new(vec![unsupported.to_string()]), ..Tamper::default() });
    let mut config = config(&net, "p2", &net.p2, &net.relay_url);
    config.rpc_url = rpc_proxy(validator().await.rpc_url.clone(), tamper).await;
    let mut r2 = reader::read(config, Start::After { next: 0, signature: initialize }).await.unwrap();
    let o1 = orderer(&net, "p1", &net.p1).await;
    assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], "first")]).await.unwrap(), 0);
    let first = delivery(&mut r2).await;
    assert_eq!((first.message.sequence, payloads(&first)), (0, vec!["first".to_string()]));
}

/// An RPC outage shorter than the fetch timeout skips nothing. The order ordered during it is
/// delivered once the chain answers again. The outage spans the submit, about 3.5 s here, so this
/// reader gets a 15 s timeout rather than the file's 5 s, which a loaded machine could reach.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_chain_outage_shorter_than_the_fetch_timeout_skips_nothing() {
    let net = net().await;
    let tamper = Arc::new(Tamper::default());
    let mut config = config(&net, "p2", &net.p2, &net.relay_url);
    config.rpc_url = rpc_proxy(validator().await.rpc_url.clone(), tamper.clone()).await;
    config.fetch_timeout = Duration::from_secs(15);
    let mut r2 = reader::read(config, Start::Live).await.unwrap();
    tamper.down.store(true, Ordering::SeqCst);
    let o1 = orderer(&net, "p1", &net.p1).await;
    assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], "during")]).await.unwrap(), 0);
    tokio::time::sleep(Duration::from_secs(1)).await;
    tamper.down.store(false, Ordering::SeqCst);
    let refused = tamper.refused.load(Ordering::SeqCst);
    assert!(refused >= 2, "the proxy refused {refused} listings, so the outage was not seen");
    let first = delivery(&mut r2).await;
    assert_eq!((first.message.sequence, payloads(&first)), (0, vec!["during".to_string()]));
}

/// What an adversarial relay does to a `Fetch`. It stores honestly, so every order holds a
/// receipt, and then serves something the ordered root does not prove, or serves nothing.
#[derive(Clone, Copy, Debug)]
enum Attack {
    /// Honest, from the batches it recorded.
    None,
    TamperPayload,
    DropEnvelope,
    /// Serves this node's leaf with no envelopes, which reads as "nothing addressed here".
    EmptyLeaf,
    /// Serves the leaves of the other batch it holds.
    AnotherBatch,
    /// Serves this node's leaf and withholds the broadcast leaf, which hides every verdict.
    WithholdBroadcast,
    /// Serves both leaves, with the broadcast leaf's envelopes removed.
    EmptyBroadcast,
    NotFound,
    /// Never answers.
    Silent,
    /// Answers `NotFound` once, then never answers.
    RefuseThenSilent,
    /// Serves the broadcast leaf and withholds this node's own.
    WithholdOwn,
    /// Serves this node's leaf with a salt one byte short.
    ShortSalt,
    /// Serves both leaves honestly and names a topology sequence after the order's own (T8).
    FutureTopology,
}

/// An adversarial relay, in the way `adversarial-guests/` supplies adversarial guests. `Store`
/// goes to an honest relay service, and the adversary records each stored batch so it can serve
/// proofs, true or false, itself. A test can also plant a batch no honest store could produce.
struct Adversary {
    honest: RelayService,
    members: Members,
    batches: Arc<Mutex<HashMap<[u8; 32], Batch>>>,
    attack: Attack,
    refused: AtomicBool,
    fetches: Arc<AtomicUsize>,
}

#[tonic::async_trait]
impl Relay for Adversary {
    async fn store(&self, request: tonic::Request<StoreRequest>) -> Result<tonic::Response<StoreResponse>, tonic::Status> {
        let stored = request.get_ref().clone();
        let salts: Vec<_> = stored.salts.iter().map(|s| relay::salt_of(s).unwrap()).collect();
        let batch = Batch::new(&self.members, &salts,
            stored.envelopes.iter().map(|e| (e.recipients.as_slice(), e.payload.as_slice()))).unwrap();
        self.batches.lock().unwrap().insert(batch.root().0, batch);
        self.honest.store(request).await
    }

    async fn fetch(&self, request: tonic::Request<FetchRequest>) -> Result<tonic::Response<FetchResponse>, tonic::Status> {
        self.fetches.fetch_add(1, Ordering::SeqCst);
        let request = request.into_inner();
        let root = relay::hash_of(&request.root).unwrap();
        match self.attack {
            Attack::NotFound => return Err(tonic::Status::not_found("withheld")),
            Attack::Silent => std::future::pending::<()>().await,
            Attack::RefuseThenSilent if self.refused.swap(true, Ordering::SeqCst) => std::future::pending::<()>().await,
            Attack::RefuseThenSilent => return Err(tonic::Status::not_found("withheld")),
            _ => {}
        }
        let batches = self.batches.lock().unwrap();
        let batch = match self.attack {
            Attack::AnotherBatch => batches.iter().find(|(r, _)| **r != root.0).map(|(_, b)| b),
            _ => batches.get(&root.0),
        }.ok_or_else(|| tonic::Status::not_found("no such batch"))?;
        let mut own = batch.prove(&request.member).unwrap();
        let mut broadcast = batch.prove(BROADCAST).unwrap();
        match self.attack {
            Attack::TamperPayload => own.envelopes[0].payload.push(b'!'),
            Attack::DropEnvelope => { own.envelopes.pop(); }
            Attack::EmptyLeaf => own.envelopes.clear(),
            Attack::EmptyBroadcast => broadcast.envelopes.clear(),
            _ => {}
        }
        let broadcast = match self.attack {
            Attack::WithholdBroadcast => None,
            _ => Some(relay::leaf_to_wire(&broadcast)),
        };
        let mut own = relay::leaf_to_wire(&own);
        if let Attack::ShortSalt = self.attack { own.salt.pop(); }
        let own = match self.attack {
            Attack::WithholdOwn => None,
            _ => Some(own),
        };
        let topology_seq = match self.attack {
            Attack::FutureTopology => u64::MAX,
            _ => 0,
        };
        Ok(tonic::Response::new(FetchResponse { own, broadcast, topology_seq, pruned: false }))
    }

    async fn acknowledge(&self, request: tonic::Request<AcknowledgeRequest>)
        -> Result<tonic::Response<AcknowledgeResponse>, tonic::Status>
    {
        self.honest.acknowledge(request).await
    }
}

/// The adversary's address, the batches it serves from, and how many fetches it has answered.
struct Served {
    url: String,
    batches: Arc<Mutex<HashMap<[u8; 32], Batch>>>,
    fetches: Arc<AtomicUsize>,
}

async fn adversary(net: &Net, attack: Attack) -> Served {
    let (batches, fetches) = (Arc::new(Mutex::new(HashMap::new())), Arc::new(AtomicUsize::new(0)));
    let url = serve(Adversary { honest: RelayService::new(net.relay.clone(), MemberView::fixed(net.keys.clone()), net.dir.clone()),
        members: net.keys.members(), batches: batches.clone(), attack, refused: AtomicBool::new(false),
        fetches: fetches.clone() }).await;
    Served { url, batches, fetches }
}

/// What an attack did to `p2`'s reader.
struct Attacked {
    err: ReadError,
    /// From the submit's return to the reader's stop.
    waited: Duration,
    fetches: usize,
}

/// `p1` orders one batch through the adversary: an envelope to `p2` and a broadcast, so both of
/// `p2`'s leaves hold something to tamper with. `p2` then reads through the adversary. Every stop
/// the relay causes names the relay, and the sequence it stopped at.
async fn attacked(attack: Attack) -> Attacked {
    let net = net().await;
    let Served { url, batches, fetches } = adversary(&net, attack).await;
    // A batch that was stored and never ordered, for `AnotherBatch` to serve. Its envelopes have
    // the ordered batch's shape, so only the root tells them apart.
    let members = net.keys.members();
    let other = Batch::new(&members, &[[8; 32]; 3], [(&["p2".to_string()][..], &b"to p2"[..])]).unwrap();
    batches.lock().unwrap().insert(other.root().0, other);
    let mut config = config(&net, "p2", &net.p2, &url);
    config.rpc_url = validator().await.rpc_url.clone();
    let mut r2 = reader::read(config, Start::Live).await.unwrap();
    let o1 = SolanaOrderer::new("p1".into(), net.p1.insecure_clone(), net.relay.pubkey(), MemberView::fixed(net.keys.clone()),
        RelayClient::connect(url.clone()).await.unwrap(),
        solana_client::nonblocking::rpc_client::RpcClient::new(validator().await.rpc_url.clone()), TIMING).unwrap();
    let batch = vec![to(&["p2"], "to p2"), to(&["p1", "p2"], "to both"), all("to all")];
    let sequence = o1.submit("p1".into(), batch).await.unwrap();
    let submitted = std::time::Instant::now();
    let err = item(&mut r2).await.unwrap_err();
    let waited = submitted.elapsed();
    assert!(r2.next().await.is_none(), "a stop ends the stream");
    assert!(matches!(&err, ReadError::Lied { sequence: s, relay, .. } | ReadError::Unserved { sequence: s, relay, .. }
        if *s == sequence && *relay == url), "{err}");
    Attacked { err, waited, fetches: fetches.load(Ordering::SeqCst) }
}

/// The reader starts its fetch timeout when it first asks, which can be a poll before the submit
/// sees its own order final. A second is far more than that, and far less than the timeout.
const FETCH_TIMEOUT_AFTER_SUBMIT: Duration = Duration::from_secs(4);

/// A stop "at the fetch timeout" comes after `FETCH_TIMEOUT_AFTER_SUBMIT` and before three seconds
/// past the timeout, which allows for a loaded machine.
fn at_the_fetch_timeout(waited: Duration) {
    assert!(waited >= FETCH_TIMEOUT_AFTER_SUBMIT && waited < FETCH_TIMEOUT + Duration::from_secs(3),
        "stopped {waited:?} after the order finalized");
}

fn lied(err: &ReadError, expected: &str) {
    assert!(matches!(err, ReadError::Lied { reason, .. } if reason.contains(expected)), "{err}");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn an_honest_adversary_is_believed() {
    let net = net().await;
    let Served { url, batches, .. } = adversary(&net, Attack::None).await;
    let mut config = config(&net, "p2", &net.p2, &url);
    config.rpc_url = validator().await.rpc_url.clone();
    let mut r2 = reader::read(config, Start::Live).await.unwrap();
    let o1 = SolanaOrderer::new("p1".into(), net.p1.insecure_clone(), net.relay.pubkey(), MemberView::fixed(net.keys.clone()),
        RelayClient::connect(url).await.unwrap(),
        solana_client::nonblocking::rpc_client::RpcClient::new(validator().await.rpc_url.clone()), TIMING).unwrap();
    o1.submit("p1".into(), vec![to(&["p2"], "to p2"), all("to all")]).await.unwrap();
    assert_eq!(payloads(&delivery(&mut r2).await), vec!["to p2", "to all"]);
    // A measurement, not an assertion: the design's decision 4 asks for one fetch timed against a
    // validator, as the input to `--fetch-timeout-ms`, which 3.3 sets. The honest relay shares the
    // adversary's batch directory, so it reads this batch from disk and rebuilds its tree.
    let root = Hash(*batches.lock().unwrap().keys().next().unwrap());
    let request = FetchRequest { root: root.0.to_vec(), member: "p2".into(),
        signature: net.p2.sign_message(&relay::fetch_message(&root, "p2")).as_ref().to_vec() };
    let mut honest = RelayClient::connect(net.relay_url.clone()).await.unwrap();
    let started = std::time::Instant::now();
    honest.fetch(request).await.unwrap();
    eprintln!("MEASURED one Fetch from the honest relay, reading its batch from disk: {:?}", started.elapsed());
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_that_tampers_with_a_payload_stops_the_reader() {
    lied(&attacked(Attack::TamperPayload).await.err, "this node's leaf: the proof does not hash to the ordered root");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_that_drops_an_envelope_stops_the_reader() {
    lied(&attacked(Attack::DropEnvelope).await.err, "this node's leaf: the proof does not hash to the ordered root");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_that_claims_nothing_was_addressed_here_stops_the_reader() {
    lied(&attacked(Attack::EmptyLeaf).await.err, "this node's leaf: the proof does not hash to the ordered root");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_that_serves_another_batch_stops_the_reader() {
    lied(&attacked(Attack::AnotherBatch).await.err, "this node's leaf: the proof does not hash to the ordered root");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_that_withholds_the_broadcast_leaf_stops_the_reader() {
    lied(&attacked(Attack::WithholdBroadcast).await.err, "the relay served no broadcast leaf");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_that_empties_the_broadcast_leaf_stops_the_reader() {
    lied(&attacked(Attack::EmptyBroadcast).await.err, "the broadcast leaf: the proof does not hash to the ordered root");
}

/// The relay signed a receipt for the root, so a batch it will not serve is its fault. The reader
/// retries until the fetch timeout and then stops, naming the relay.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_that_answers_not_found_stops_the_reader_at_the_fetch_timeout() {
    let Attacked { err, waited, fetches } = attacked(Attack::NotFound).await;
    assert!(matches!(&err, ReadError::Unserved { last, .. } if last.contains("withheld")), "{err}");
    at_the_fetch_timeout(waited);
    // One fetch per poll interval: more means no pause between retries, one means no retry.
    let most = (FETCH_TIMEOUT.as_millis() / POLL.as_millis()) as usize + 2;
    assert!((2..=most).contains(&fetches), "{fetches} fetches in one fetch timeout");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_that_never_answers_stops_the_reader_at_the_fetch_timeout() {
    let Attacked { err, waited, fetches } = attacked(Attack::Silent).await;
    assert!(matches!(&err, ReadError::Unserved { last, .. } if last == "the relay did not answer"), "{err}");
    at_the_fetch_timeout(waited);
    assert_eq!(fetches, 1, "the one call that never answers is the only one");
}

/// The relay's refusal is what the error names, even when the fetch timeout cuts off a later call
/// in flight. This relay refuses once and then never answers, so the last call always hangs.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_that_refuses_and_then_goes_silent_is_reported_by_its_refusal() {
    let Attacked { err, .. } = attacked(Attack::RefuseThenSilent).await;
    assert!(matches!(&err, ReadError::Unserved { last, .. } if last.contains("withheld")), "{err}");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_that_withholds_this_nodes_leaf_stops_the_reader() {
    lied(&attacked(Attack::WithholdOwn).await.err, "the relay served no leaf for this node");
}

/// A leaf that does not decode is the relay's lie too, reported before any proof runs.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_that_serves_a_malformed_leaf_stops_the_reader() {
    lied(&attacked(Attack::ShortSalt).await.err, "a salt must be 32 bytes, and one was 31");
}

/// **A batch cannot claim a topology later than its own sequence** (T8): the state there is not
/// final when the batch is ordered, so no honest submitter could have built over it.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_naming_a_topology_after_the_order_is_believed_by_nobody() {
    lied(&attacked(Attack::FutureTopology).await.err, "after its own sequence");
}

/// A relay nobody listens at does not serve either. The reader retries to the fetch timeout, then
/// stops naming it. The order goes through the honest relay, which then goes quiet for this reader.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_nobody_listens_at_stops_the_reader_at_the_fetch_timeout() {
    let net = net().await;
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let nowhere = format!("http://{}", closed.local_addr().unwrap());
    drop(closed);
    let mut config = config(&net, "p2", &net.p2, &nowhere);
    config.rpc_url = validator().await.rpc_url.clone();
    let mut r2 = reader::read(config, Start::Live).await.unwrap();
    let o1 = orderer(&net, "p1", &net.p1).await;
    assert_eq!(o1.submit("p1".into(), vec![to(&["p2"], "x")]).await.unwrap(), 0);
    let submitted = std::time::Instant::now();
    let err = item(&mut r2).await.unwrap_err();
    at_the_fetch_timeout(submitted.elapsed());
    assert!(matches!(&err, ReadError::Unserved { relay, sequence: 0, .. } if *relay == nowhere), "{err}");
}

/// `verify` checks one leaf at a time, so only `interleave` can see an envelope counting more
/// broadcasts than the broadcast leaf holds. No honest store produces such a batch: `p1` colludes
/// with the relay, orders the root of a planted batch, and the relay serves its proofs.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn an_envelope_counting_more_broadcasts_than_the_batch_holds_stops_the_reader() {
    let net = net().await;
    let Served { url, batches, .. } = adversary(&net, Attack::None).await;
    let mut config = config(&net, "p2", &net.p2, &url);
    config.rpc_url = validator().await.rpc_url.clone();
    let mut r2 = reader::read(config, Start::Live).await.unwrap();
    let d = |count: u32, recipients: &[&str], payload: &str| Delivered { broadcasts_before: count,
        recipients: recipients.iter().map(|r| r.to_string()).collect(), payload: payload.as_bytes().to_vec() };
    let members = net.keys.members();
    let planted = Batch::from_leaves(&members, vec![
        ([1; 32], vec![d(0, &[], "the only broadcast")]),
        ([2; 32], vec![]),
        ([3; 32], vec![d(3, &["p2"], "after three broadcasts")]),
    ]).unwrap();
    let root = planted.root();
    batches.lock().unwrap().insert(root.0, planted);
    send_raw(&net.p1, &order_with_receipt(&net.relay, &net.p1.pubkey(), &root)).await;
    let err = item(&mut r2).await.unwrap_err();
    lied(&err, "an envelope counts 3 broadcasts before it, and the broadcast leaf holds 1");
}

/// [`net`], with the relay's tracker and record time in the test's hands, so it can compact.
async fn net_tracked() -> (Net, Arc<altcanton_sync::relay::Orphans>, altcanton_sync::relay::ObservedRecordTime) {
    let v = validator().await;
    let (relay, p1, p2) = (Arc::new(Keypair::new()), Keypair::new(), Keypair::new());
    let (r, a, b) = (relay.pubkey(), p1.pubkey(), p2.pubkey());
    tokio::join!(fund(v, &r), fund(v, &a), fund(v, &b));
    solana::initialize(&rpc(v), &relay, &p2.pubkey(), LOCK_TTL).await.unwrap();
    let keys = MemberKeys::new([("p1", p1.pubkey()), ("p2", p2.pubkey())]).unwrap();
    let dir = std::env::temp_dir().join(format!("altcanton-relay-{}", relay.pubkey()));
    std::fs::create_dir(&dir).unwrap();
    let observed = altcanton_sync::relay::ObservedRecordTime::default();
    let service = RelayService::new(relay.clone(), MemberView::fixed(keys.clone()), dir.clone())
        .with_observed(observed.clone());
    let orphans = service.orphans();
    let relay_url = serve(service).await;
    (Net { relay, p1, p2, keys, relay_url, dir }, orphans, observed)
}

/// **Issue #128, R4: a compacted batch is read past by every reader that needs only its
/// broadcasts, and stops a member that needs its own leaf with `Pruned`**, at once rather than at
/// the fetch timeout. A node admitted later reads from genesis to the head; a synchronizer's
/// mediator, whose `own_leaves_from` is the live head it read at start, does too; `p1`, which
/// had a leaf in each batch, stops at the first.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_compacted_batch_is_read_past_by_a_newcomer_and_stops_a_member() {
    let (net, orphans, observed) = net_tracked().await;
    let o1 = orderer(&net, "p1", &net.p1).await;
    assert_eq!(o1.submit("p1".into(), vec![to(&["p1"], "a to p1"), all("a to all")]).await.unwrap(), 0);
    assert_eq!(o1.submit("p1".into(), vec![to(&["p1", "p2"], "b to both"), all("b to all")]).await.unwrap(), 1);
    // The relay learns what was ordered as the synchronizer's own reader would tell it.
    let mut r2 = reading(&net, "p2", &net.p2, Start::Genesis).await;
    for _ in 0..2 {
        let d = delivery(&mut r2).await;
        orphans.ordered(d.root.unwrap(), d.message.sequence, d.message.record_time);
    }
    observed.observe(i64::MAX);
    assert_eq!(orphans.compact(2, MemberView::fixed(net.keys.clone())).await.len(), 2);

    let newcomer = Keypair::new();
    let mut fresh = reading(&net, "p3", &newcomer, Start::Genesis).await;
    assert_eq!(payloads(&delivery(&mut fresh).await), vec!["a to all"]);
    assert_eq!(payloads(&delivery(&mut fresh).await), vec!["b to all"]);

    let mut config = config(&net, "p2", &net.p2, &net.relay_url);
    config.rpc_url = validator().await.rpc_url.clone();
    config.own_leaves_from = 2;
    let mut mediator = reader::read(config, Start::Genesis).await.unwrap();
    assert_eq!(payloads(&delivery(&mut mediator).await), vec!["a to all"]);
    assert_eq!(payloads(&delivery(&mut mediator).await), vec!["b to all"], "its own leaf is gone, below the head");

    let started = std::time::Instant::now();
    let mut member = reading(&net, "p1", &net.p1, Start::Genesis).await;
    let err = item(&mut member).await.unwrap_err();
    assert!(matches!(&err, ReadError::Pruned { sequence: 0, .. }), "{err}");
    assert!(started.elapsed() < FETCH_TIMEOUT, "a pruned batch stops the reader before its fetch timeout");
    assert!(member.next().await.is_none(), "a stop ends the stream");
}
