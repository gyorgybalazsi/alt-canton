//! The Solana submitter against a real `solana-test-validator` and a real relay.
//!
//! **Every test here is `#[ignore]`d, and the validator group runs them with `--ignored`.** The
//! workspace group then compiles them without starting a validator.
//!
//! **Faults are injected, not waited for.** A proxy sits between the submitter and the RPC endpoint,
//! and can hang up on a chosen method after forwarding it, or before.

use altcanton_chain::testing as common;

use altcanton_chain::relay::{self, MemberKeys, MemberView};
use altcanton_chain::solana::{self, SolanaOrderer, Timing};
use altcanton_chain::{OrderError, Orderer};
use altcanton_proto::relay_proto::relay_client::RelayClient;
use altcanton_proto::relay_proto::relay_server::{Relay, RelayServer};
use altcanton_proto::relay_proto::{AcknowledgeRequest, AcknowledgeResponse, FetchRequest, FetchResponse,
    StoreRequest, StoreResponse};
use altcanton_proto::Envelope;
use altcanton_sync::RelayService;
use altcanton_validation::Hash;
use common::{fund, rpc, validator};
use solana_keypair::Keypair;
use solana_signer::Signer;
use solana_transaction_error::TransactionError;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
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
async fn net() -> Net {
    let v = validator().await;
    let (relay, p1, p2) = (Arc::new(Keypair::new()), Keypair::new(), Keypair::new());
    let (r, a, b) = (relay.pubkey(), p1.pubkey(), p2.pubkey());
    tokio::join!(fund(v, &r), fund(v, &a), fund(v, &b));
    // p2 is the mediator, the one key that may release (piece 4).
    solana::initialize(&rpc(v), &relay, &p2.pubkey(), LOCK_TTL).await.unwrap();
    let keys = MemberKeys::new([("p1", p1.pubkey()), ("p2", p2.pubkey())]).unwrap();
    let dir = std::env::temp_dir().join(format!("altcanton-relay-{}", relay.pubkey()));
    std::fs::create_dir(&dir).unwrap();
    let relay_url = serve(RelayService::new(relay.clone(), MemberView::fixed(keys.clone()), dir.clone())).await;
    Net { relay, p1, p2, keys, relay_url, dir }
}

/// N9's `D` at its default, 60 s in microseconds of record time (issue #310).
const LOCK_TTL: u64 = 60_000_000;

const TIMING: Timing = Timing { finality_timeout: Duration::from_secs(60), poll_interval: Duration::from_millis(50) };

async fn orderer(net: &Net, id: &str, key: &Keypair, relay_url: &str, rpc_url: &str, timing: Timing)
    -> SolanaOrderer
{
    SolanaOrderer::new(id.to_string(), key.insecure_clone(), net.relay.pubkey(), MemberView::fixed(net.keys.clone()),
        RelayClient::connect(relay_url.to_string()).await.unwrap(),
        solana_client::nonblocking::rpc_client::RpcClient::new(rpc_url.to_string()), timing).unwrap()
}

fn batch() -> Vec<Envelope> {
    vec![Envelope::to(vec!["p2".into()], b"to p2".to_vec()), Envelope::broadcast(b"to all".to_vec())]
}

/// The ledger time design, L2: a Solana domain's time is its latest finalized slot's block
/// time, in microseconds. A block time is whole seconds, so the reading is a multiple of a
/// million. On the test validator the cluster's clock is this machine's, so it reads within
/// half the default tolerance of the wall clock, and a later read is never earlier.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn the_domain_time_is_the_latest_finalized_block_time() {
    let net = net().await;
    let url = validator().await.rpc_url.clone();
    let p1 = orderer(&net, "p1", &net.p1, &net.relay_url, &url, TIMING).await;
    let first = p1.domain_time().await.unwrap();
    let wall = altcanton_chain::wall_clock_micros();
    assert_eq!(first % 1_000_000, 0, "a block time is whole seconds: {first}");
    assert!((first - wall).abs() < 30_000_000, "domain time {first} µs, wall clock {wall} µs");
    // A measurement, not an assertion: how far the finalized block time trails this clock.
    eprintln!("MEASURED domain time minus wall clock: {} ms", (first - wall) / 1000);
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let second = p1.domain_time().await.unwrap();
    assert!(second >= first, "{second} after {first}");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn orders_take_sequences_from_zero_in_the_order_they_finalize() {
    let net = net().await;
    let url = validator().await.rpc_url.clone();
    let p1 = orderer(&net, "p1", &net.p1, &net.relay_url, &url, TIMING).await;
    let p2 = orderer(&net, "p2", &net.p2, &net.relay_url, &url, TIMING).await;
    let started = Instant::now();
    assert_eq!(p1.submit("p1".into(), batch()).await.unwrap(), 0);
    let first = started.elapsed();
    assert_eq!(p2.submit("p2".into(), batch()).await.unwrap(), 1);
    assert_eq!(p1.submit("p1".into(), batch()).await.unwrap(), 2);
    // Three batches with identical envelopes, and three files: each batch drew fresh salts, so
    // no two roots agree.
    let stored = std::fs::read_dir(&net.dir).unwrap().filter(|e| {
        e.as_ref().unwrap().file_name().to_string_lossy().ends_with(".batch")
    }).count();
    assert_eq!(stored, 3, "identical envelopes must still give distinct roots");
    // A measurement, not an assertion: the design's finality figure was arithmetic.
    eprintln!("MEASURED first submit to finalized sequence: {first:?}; three: {:?}", started.elapsed());
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn concurrent_submits_take_distinct_contiguous_sequences() {
    let net = net().await;
    let url = validator().await.rpc_url.clone();
    let p1 = orderer(&net, "p1", &net.p1, &net.relay_url, &url, TIMING).await;
    let p2 = orderer(&net, "p2", &net.p2, &net.relay_url, &url, TIMING).await;
    let (a, b, c, d) = tokio::join!(p1.submit("p1".into(), batch()), p2.submit("p2".into(), batch()),
        p1.submit("p1".into(), batch()), p2.submit("p2".into(), batch()));
    let mut got = vec![a.unwrap(), b.unwrap(), c.unwrap(), d.unwrap()];
    got.sort();
    assert_eq!(got, vec![0, 1, 2, 3]);
}

/// A relay that answers `Store` with the honest relay's receipt over a root of its choosing.
struct LyingRelay { honest: RelayService, key: Arc<Keypair>, lie: Lie }

#[derive(Clone, Copy)]
enum Lie { AnotherRoot, ReceiptByAnotherKey, ShortRoot, AnotherDeadline, Expired }

#[tonic::async_trait]
impl Relay for LyingRelay {
    async fn store(&self, request: tonic::Request<StoreRequest>) -> Result<tonic::Response<StoreResponse>, tonic::Status> {
        let submitter = relay::key_of(&request.get_ref().submitter).unwrap();
        let mut response = self.honest.store(request).await?.into_inner();
        match self.lie {
            Lie::AnotherRoot => {
                let root = Hash([9; 32]);
                response.root = root.0.to_vec();
                response.receipt = self.key.sign_message(&relay::receipt_message(&root, &submitter, response.not_after))
                    .as_ref().to_vec();
            }
            Lie::ReceiptByAnotherKey => {
                let root = relay::hash_of(&response.root).unwrap();
                response.receipt = Keypair::new().sign_message(&relay::receipt_message(&root, &submitter,
                    response.not_after)).as_ref().to_vec();
            }
            // The receipt the relay signed, with a later deadline reported beside it.
            Lie::AnotherDeadline => { response.not_after += 1; }
            // A genuine receipt, by the relay's own key, whose deadline has already passed.
            Lie::Expired => {
                let root = relay::hash_of(&response.root).unwrap();
                response.not_after = 1;
                response.receipt = self.key.sign_message(&relay::receipt_message(&root, &submitter, 1))
                    .as_ref().to_vec();
            }
            Lie::ShortRoot => { response.root.pop(); }
        }
        Ok(tonic::Response::new(response))
    }
    async fn fetch(&self, request: tonic::Request<FetchRequest>) -> Result<tonic::Response<FetchResponse>, tonic::Status> {
        self.honest.fetch(request).await
    }
    async fn acknowledge(&self, request: tonic::Request<AcknowledgeRequest>)
        -> Result<tonic::Response<AcknowledgeResponse>, tonic::Status>
    {
        self.honest.acknowledge(request).await
    }
}

async fn lying_relay_url(net: &Net, lie: Lie) -> String {
    serve(LyingRelay { honest: RelayService::new(net.relay.clone(), MemberView::fixed(net.keys.clone()), net.dir.clone()),
        key: net.relay.clone(), lie }).await
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_that_stores_another_root_is_refused_and_nothing_is_ordered() {
    let net = net().await;
    let url = validator().await.rpc_url.clone();
    let lying = lying_relay_url(&net, Lie::AnotherRoot).await;
    let p1 = orderer(&net, "p1", &net.p1, &lying, &url, TIMING).await;
    let err = p1.submit("p1".into(), batch()).await.unwrap_err();
    assert!(matches!(err, OrderError::RelayRootMismatch { ours, relay } if relay == Hash([9; 32]) && ours != relay),
        "{err}");
    let honest = orderer(&net, "p1", &net.p1, &net.relay_url, &url, TIMING).await;
    assert_eq!(honest.submit("p1".into(), batch()).await.unwrap(), 0, "the refused order must not take a sequence");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_receipt_by_another_key_is_refused_and_nothing_is_ordered() {
    let net = net().await;
    let url = validator().await.rpc_url.clone();
    let lying = lying_relay_url(&net, Lie::ReceiptByAnotherKey).await;
    let p1 = orderer(&net, "p1", &net.p1, &lying, &url, TIMING).await;
    let err = p1.submit("p1".into(), batch()).await.unwrap_err();
    assert!(matches!(err, OrderError::BadReceipt(_)), "{err}");
    let honest = orderer(&net, "p1", &net.p1, &net.relay_url, &url, TIMING).await;
    assert_eq!(honest.submit("p1".into(), batch()).await.unwrap(), 0, "the refused order must not take a sequence");
}

/// Issue #128: the deadline is signed, so a relay that reports another one beside its signature
/// is caught before anything is sent.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_deadline_the_relay_did_not_sign_is_refused_and_nothing_is_ordered() {
    let net = net().await;
    let url = validator().await.rpc_url.clone();
    let lying = lying_relay_url(&net, Lie::AnotherDeadline).await;
    let p1 = orderer(&net, "p1", &net.p1, &lying, &url, TIMING).await;
    let err = p1.submit("p1".into(), batch()).await.unwrap_err();
    assert!(matches!(err, OrderError::BadReceipt(_)), "{err}");
    let honest = orderer(&net, "p1", &net.p1, &net.relay_url, &url, TIMING).await;
    assert_eq!(honest.submit("p1".into(), batch()).await.unwrap(), 0, "the refused order must not take a sequence");
}

/// **Issue #128, D1, on the chain through the submitter.** A genuine receipt whose deadline has
/// passed is refused by the program, read back as `ReceiptExpired` naming that deadline, and takes
/// no sequence. This is what makes it safe for a relay to delete a batch nobody ordered.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn an_order_past_its_receipt_deadline_is_refused_as_receipt_expired() {
    let net = net().await;
    let url = validator().await.rpc_url.clone();
    let lying = lying_relay_url(&net, Lie::Expired).await;
    let p1 = orderer(&net, "p1", &net.p1, &lying, &url, TIMING).await;
    let err = p1.submit("p1".into(), batch()).await.unwrap_err();
    assert!(matches!(err, OrderError::ReceiptExpired { not_after: 1 }), "{err}");
    let honest = orderer(&net, "p1", &net.p1, &net.relay_url, &url, TIMING).await;
    assert_eq!(honest.submit("p1".into(), batch()).await.unwrap(), 0, "the refused order must not take a sequence");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_second_initialize_fails() {
    let net = net().await;
    let err = solana::initialize(&rpc(validator().await), &net.relay, &net.p2.pubkey(), LOCK_TTL).await.unwrap_err();
    // The system program's `AccountAlreadyInUse`, raised by Anchor's `init` in instruction 0.
    let OrderError::Failed { error, .. } = &err else { panic!("{err}") };
    assert_eq!(*error, TransactionError::InstructionError(0,
        solana_instruction::error::InstructionError::Custom(0)), "{err}");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn an_order_against_a_counter_never_initialized_fails_with_the_programs_error() {
    let net = net().await;
    let url = validator().await.rpc_url.clone();
    let uninitialized = Arc::new(Keypair::new());
    let relay_url = serve(RelayService::new(uninitialized.clone(), MemberView::fixed(net.keys.clone()), net.dir.clone())).await;
    let p1 = SolanaOrderer::new("p1".into(), net.p1.insecure_clone(), uninitialized.pubkey(), MemberView::fixed(net.keys.clone()),
        RelayClient::connect(relay_url).await.unwrap(),
        solana_client::nonblocking::rpc_client::RpcClient::new(url), TIMING).unwrap();
    let err = p1.submit("p1".into(), batch()).await.unwrap_err();
    // Anchor's `AccountNotInitialized`, on the counter, in instruction 1.
    let OrderError::Failed { error, .. } = &err else { panic!("{err}") };
    assert_eq!(*error, TransactionError::InstructionError(1,
        solana_instruction::error::InstructionError::Custom(3012)), "{err}");
}

/// What the proxy does with one JSON-RPC method.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Rule { Forward, ForwardThenHangUp, HangUp, ForwardSkippingPreflight }

type Rules = Arc<Mutex<Box<dyn Fn(&str) -> Rule + Send>>>;

/// A plain HTTP/1.1 proxy in front of the validator's RPC port. Each request is read whole, by its
/// `content-length`, and the method is read off the JSON body.
async fn proxy(target: String, rules: Rules) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let http = reqwest::Client::new();
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let (target, rules, http) = (target.clone(), rules.clone(), http.clone());
            tokio::spawn(async move {
                let mut buf = Vec::new();
                loop {
                    let Some(end) = read_request(&mut socket, &mut buf).await else { return };
                    let request: Vec<u8> = buf.drain(..end).collect();
                    let split = request.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
                    let mut json: serde_json::Value = serde_json::from_slice(&request[split..]).unwrap();
                    let rule = (rules.lock().unwrap())(json["method"].as_str().unwrap_or(""));
                    if rule == Rule::HangUp { return; }
                    if rule == Rule::ForwardSkippingPreflight {
                        json["params"][1]["skipPreflight"] = serde_json::Value::Bool(true);
                    }
                    let body = serde_json::to_vec(&json).unwrap();
                    let answer = http.post(&target).header("content-type", "application/json").body(body)
                        .send().await.unwrap().bytes().await.unwrap();
                    if rule == Rule::ForwardThenHangUp { return; }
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

fn rules(f: impl Fn(&str) -> Rule + Send + 'static) -> Rules { Arc::new(Mutex::new(Box::new(f))) }

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_send_whose_answer_is_lost_resolves_by_signature_to_its_sequence() {
    let net = net().await;
    let url = proxy(validator().await.rpc_url.clone(),
        rules(|m| if m == "sendTransaction" { Rule::ForwardThenHangUp } else { Rule::Forward })).await;
    let p1 = orderer(&net, "p1", &net.p1, &net.relay_url, &url, TIMING).await;
    assert_eq!(p1.submit("p1".into(), batch()).await.unwrap(), 0);
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_finalized_order_whose_first_read_fails_still_returns_its_sequence() {
    let net = net().await;
    let hung = AtomicBool::new(false);
    let url = proxy(validator().await.rpc_url.clone(), rules(move |m| {
        if m == "getTransaction" && !hung.swap(true, Ordering::SeqCst) { Rule::HangUp } else { Rule::Forward }
    })).await;
    let p1 = orderer(&net, "p1", &net.p1, &net.relay_url, &url, TIMING).await;
    assert_eq!(p1.submit("p1".into(), batch()).await.unwrap(), 0);
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn an_order_that_cannot_be_resolved_in_time_is_unresolved_and_names_its_transaction() {
    let net = net().await;
    let url = proxy(validator().await.rpc_url.clone(),
        rules(|m| if m == "getSignatureStatuses" { Rule::HangUp } else { Rule::Forward })).await;
    let timing = Timing { finality_timeout: Duration::from_secs(5), ..TIMING };
    let p1 = orderer(&net, "p1", &net.p1, &net.relay_url, &url, timing).await;
    let err = p1.submit("p1".into(), batch()).await.unwrap_err();
    assert!(matches!(err, OrderError::Unresolved { signature: Some(_) }), "{err}");
    // It landed, which is why the error says it may have.
    let honest = orderer(&net, "p1", &net.p1, &net.relay_url, &validator().await.rpc_url, TIMING).await;
    assert_eq!(honest.submit("p1".into(), batch()).await.unwrap(), 1,
        "the unresolved order must have taken sequence 0; a 0 here means the 5 s deadline fired before the send");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_send_that_never_reaches_the_cluster_expires_with_no_sequence() {
    let net = net().await;
    let url = proxy(validator().await.rpc_url.clone(),
        rules(|m| if m == "sendTransaction" { Rule::HangUp } else { Rule::Forward })).await;
    let p1 = orderer(&net, "p1", &net.p1, &net.relay_url, &url, TIMING).await;
    let started = Instant::now();
    let err = p1.submit("p1".into(), batch()).await.unwrap_err();
    assert!(matches!(err, OrderError::Expired { .. }), "{err}");
    eprintln!("MEASURED expiry after {:?}", started.elapsed());
    let honest = orderer(&net, "p1", &net.p1, &net.relay_url, &validator().await.rpc_url, TIMING).await;
    assert_eq!(honest.submit("p1".into(), batch()).await.unwrap(), 0, "the expired order must not take a sequence");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn an_order_that_fails_on_chain_after_preflight_reports_the_programs_error() {
    let net = net().await;
    let v = validator().await;
    // Preflight would refuse this order, so the proxy skips it and the chain executes it.
    let url = proxy(v.rpc_url.clone(),
        rules(|m| if m == "sendTransaction" { Rule::ForwardSkippingPreflight } else { Rule::Forward })).await;
    let uninitialized = Arc::new(Keypair::new());
    let relay_url = serve(RelayService::new(uninitialized.clone(), MemberView::fixed(net.keys.clone()), net.dir.clone())).await;
    let p1 = SolanaOrderer::new("p1".into(), net.p1.insecure_clone(), uninitialized.pubkey(), MemberView::fixed(net.keys.clone()),
        RelayClient::connect(relay_url).await.unwrap(),
        solana_client::nonblocking::rpc_client::RpcClient::new(url), TIMING).unwrap();
    let err = p1.submit("p1".into(), batch()).await.unwrap_err();
    let OrderError::Failed { error, .. } = &err else { panic!("{err}") };
    assert_eq!(*error, TransactionError::InstructionError(1,
        solana_instruction::error::InstructionError::Custom(3012)), "{err}");
}

#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_relay_that_answers_with_a_malformed_root_is_refused() {
    let net = net().await;
    let url = validator().await.rpc_url.clone();
    let lying = lying_relay_url(&net, Lie::ShortRoot).await;
    let p1 = orderer(&net, "p1", &net.p1, &lying, &url, TIMING).await;
    let err = p1.submit("p1".into(), batch()).await.unwrap_err();
    assert!(matches!(&err, OrderError::BadReceipt(why) if why.contains("root is unusable")), "{err}");
}

/// The ordinary path: the counter is missing, so this call creates it.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn initialize_if_absent_creates_a_counter_that_does_not_exist() {
    let v = validator().await;
    let relay = Keypair::new();
    fund(v, &relay.pubkey()).await;
    assert!(solana::initialize_if_absent(&rpc(v), &relay, &relay.pubkey(), LOCK_TTL).await.unwrap());
}

/// The restart path: the counter is already there, so this call sends nothing.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn initialize_if_absent_leaves_a_counter_that_exists() {
    let v = validator().await;
    let relay = Keypair::new();
    fund(v, &relay.pubkey()).await;
    solana::initialize(&rpc(v), &relay, &relay.pubkey(), LOCK_TTL).await.unwrap();
    assert!(!solana::initialize_if_absent(&rpc(v), &relay, &relay.pubkey(), LOCK_TTL).await.unwrap());
}

/// **The classification, tested without a chain.** `already_created` is what decides whether a
/// failed `initialize` means "another process got there first". The race that produces it
/// cannot be staged deterministically, so this test stages the error instead.
#[test]
fn already_created_recognises_the_system_programs_account_already_in_use() {
    use solana_instruction::error::InstructionError;
    use solana_transaction_error::TransactionError;
    let signature = "s".to_string();
    let already = OrderError::Failed {
        signature: signature.clone(),
        error: TransactionError::InstructionError(0, InstructionError::Custom(0)),
    };
    assert!(solana::already_created(&already));
}

/// **Every other failure is a failure.** A second instruction's error 0, a different error
/// code, and a non-instruction error must each escape rather than read as "already created".
#[test]
fn already_created_refuses_every_other_failure() {
    use solana_instruction::error::InstructionError;
    use solana_transaction_error::TransactionError;
    let s = || "s".to_string();
    for error in [
        // The receipt's own instruction, not Anchor's `init`.
        TransactionError::InstructionError(1, InstructionError::Custom(0)),
        // Anchor's own error space starts at 6000; error 0 there is not the system program's.
        TransactionError::InstructionError(0, InstructionError::Custom(6000)),
        TransactionError::InstructionError(0, InstructionError::InvalidAccountData),
    ] {
        let e = OrderError::Failed { signature: s(), error };
        assert!(!solana::already_created(&e), "{e}");
    }
    assert!(!solana::already_created(&OrderError::Chain("no rpc".into())));
}

/// **A failure that is not `AccountAlreadyInUse` escapes.** Reading every failure as "already
/// created" would let a synchronizer start against a counter that does not exist, and every
/// participant would then idle on an empty history at sequence 0.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn initialize_if_absent_passes_a_failure_that_is_not_already_in_use_through() {
    let v = validator().await;
    // Never funded, so the payer cannot pay the counter's rent.
    let relay = Keypair::new();
    let err = solana::initialize_if_absent(&rpc(v), &relay, &relay.pubkey(), LOCK_TTL).await.unwrap_err();
    // **Read the error.** An `unwrap_err` that never looks passes for any reason at all. The
    // variant is the one the run printed on 2026-09-20: the cluster rejects the payer at
    // preflight, so this arrives as `Failed`, not `Chain`.
    assert!(matches!(&err, OrderError::Failed { error: TransactionError::AccountNotFound, .. }), "{err:?}");
    assert!(!solana::already_created(&err), "{err}");
}

/// **Piece 4 on the chain, end to end through the submitter.** p1 takes a lock; p2's order for
/// the same nullifier is refused as a `Conflict` that names it, and takes no sequence; p2, the
/// mediator here, releases p1's request, the lock's rent goes back to p1, and the nullifier is
/// free again. A second release of the same request is then stale, found by the submitter's own
/// read before anything is sent.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_held_nullifier_is_refused_until_the_mediator_releases_it() {
    use altcanton_chain::{OrderItem, Release};
    let net = net().await;
    let url = validator().await.rpc_url.clone();
    let p1 = orderer(&net, "p1", &net.p1, &net.relay_url, &url, TIMING).await;
    let p2 = orderer(&net, "p2", &net.p2, &net.relay_url, &url, TIMING).await;
    let n = Hash([0x4e; 32]);
    let take = |sender: &str| OrderItem { sender: sender.into(), envelopes: batch(), nullifiers: vec![n], release: None, max_record_time: None };
    assert_eq!(p1.order(take("p1")).await.unwrap(), 0);
    let lock = solana::lock_address(&solana::counter_address(&net.relay.pubkey()), &n);
    let rent = rpc(validator().await).get_balance(&lock).await.unwrap();
    assert!(rent > 0, "the lock account exists");
    let err = p2.order(take("p2")).await.unwrap_err();
    assert!(matches!(err, OrderError::Conflict { nullifier } if nullifier == n), "{err}");

    let before = rpc(validator().await).get_balance(&net.p1.pubkey()).await.unwrap();
    let release = || OrderItem { sender: "p2".into(), envelopes: vec![], nullifiers: vec![],
        release: Some(Release { holder: 0, nullifiers: vec![n] }), max_record_time: None };
    assert_eq!(p2.order(release()).await.unwrap(), 1, "the refused order took no sequence");
    assert_eq!(rpc(validator().await).get_balance(&net.p1.pubkey()).await.unwrap(), before + rent);
    assert_eq!(p2.order(take("p2")).await.unwrap(), 2, "a released nullifier is free");
    let err = p2.order(release()).await.unwrap_err();
    assert!(matches!(err, OrderError::StaleRelease { release: 0 }), "{err}");
}

/// **The ledger time design, L8, on the chain through the submitter.** An order whose
/// `max_record_time` the cluster's clock has passed is refused as `OrderedTooLate`, naming its
/// maximum, and takes no sequence and no lock; one whose maximum is an hour ahead is ordered.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn an_order_past_its_max_record_time_is_refused_as_too_late() {
    use altcanton_chain::OrderItem;
    let net = net().await;
    let url = validator().await.rpc_url.clone();
    let p1 = orderer(&net, "p1", &net.p1, &net.relay_url, &url, TIMING).await;
    let n = Hash([0x50; 32]);
    let now = p1.domain_time().await.unwrap();
    let take = |max: i64| OrderItem { sender: "p1".into(), envelopes: batch(), nullifiers: vec![n],
        release: None, max_record_time: Some(max) };
    let past = now - 60_000_000;
    let err = p1.order(take(past)).await.unwrap_err();
    assert!(matches!(err, OrderError::OrderedTooLate { max_record_time } if max_record_time == past), "{err}");
    let lock = solana::lock_address(&solana::counter_address(&net.relay.pubkey()), &n);
    assert_eq!(rpc(validator().await).get_balance(&lock).await.unwrap(), 0, "the refused order took no lock");
    assert_eq!(p1.order(take(now + 3_600_000_000)).await.unwrap(), 0, "and no sequence");
}

/// Only the counter's mediator may release. The submitter has no way to know that ahead, so this
/// is the chain's refusal, mapped back.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_release_by_a_member_that_is_not_the_mediator_is_refused() {
    use altcanton_chain::{OrderItem, Release};
    let net = net().await;
    let url = validator().await.rpc_url.clone();
    let p1 = orderer(&net, "p1", &net.p1, &net.relay_url, &url, TIMING).await;
    let n = Hash([0x4f; 32]);
    p1.order(OrderItem { sender: "p1".into(), envelopes: batch(), nullifiers: vec![n], release: None, max_record_time: None })
        .await.unwrap();
    let err = p1.order(OrderItem { sender: "p1".into(), envelopes: vec![], nullifiers: vec![],
        release: Some(Release { holder: 0, nullifiers: vec![n] }), max_record_time: None }).await.unwrap_err();
    assert!(matches!(&err, OrderError::NotTheMediator { sender } if sender == "p1"), "{err}");
}

/// Issue #194's fault, provoked: a launch whose faucet port another process holds reports the
/// port taken, rather than waiting 60 s for a slot that never comes. The faucet binds `0.0.0.0`,
/// so a listener there is the conflict the issue's chain_resume log records. This launch is a
/// second validator beside the shared one, on ports and a ledger of its own.
#[tokio::test]
#[ignore = "needs solana-test-validator; the validator group runs it"]
async fn a_launch_whose_port_is_taken_reports_it_rather_than_waiting() {
    let ports = common::pick_ports().unwrap();
    let _hog = std::net::TcpListener::bind(("0.0.0.0", ports.faucet)).unwrap();
    let started = Instant::now();
    match common::launch(ports).await.unwrap() {
        common::Launch::PortTaken(_) => {}
        common::Launch::Ready(_) => panic!("a validator started on a faucet port another process holds"),
    }
    assert!(started.elapsed() < Duration::from_secs(30), "took {:?}", started.elapsed());
}
