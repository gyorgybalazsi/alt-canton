//! Issue #128, R3: a participant's acknowledgement task against a real relay service, with no
//! chain and no store. The watermark is a number the test moves.

use altcanton_chain::relay::{MemberKeys, MemberView};
use altcanton_chain::solana::counter_address;
use altcanton_participant::acknowledge;
use altcanton_proto::relay_proto::relay_client::RelayClient;
use altcanton_proto::relay_proto::relay_server::{Relay as RelayTrait, RelayServer};
use altcanton_proto::relay_proto::{AcknowledgeRequest, AcknowledgeResponse, FetchRequest, FetchResponse,
    StoreRequest, StoreResponse};
use altcanton_sync::RelayService;
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tonic::transport::Server;
use tonic::Code;

const TICK: Duration = Duration::from_millis(20);

struct Relay {
    key: Arc<Keypair>,
    url: String,
    service_acks: Arc<altcanton_sync::relay::Acknowledgements>,
    calls: Calls,
    dir: std::path::PathBuf,
    _serving: tokio::task::JoinHandle<()>,
}

impl Drop for Relay {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); }
}

/// Every acknowledgement call the relay answered, by its gRPC code.
type Calls = Arc<Mutex<Vec<Code>>>;

/// The honest relay, counting each acknowledgement it answers.
struct Counting { honest: RelayService, calls: Calls }

#[tonic::async_trait]
impl RelayTrait for Counting {
    async fn store(&self, r: tonic::Request<StoreRequest>) -> Result<tonic::Response<StoreResponse>, tonic::Status> {
        self.honest.store(r).await
    }
    async fn fetch(&self, r: tonic::Request<FetchRequest>) -> Result<tonic::Response<FetchResponse>, tonic::Status> {
        self.honest.fetch(r).await
    }
    async fn acknowledge(&self, r: tonic::Request<AcknowledgeRequest>)
        -> Result<tonic::Response<AcknowledgeResponse>, tonic::Status>
    {
        let answer = self.honest.acknowledge(r).await;
        self.calls.lock().unwrap().push(answer.as_ref().map_or_else(|e| e.code(), |_| Code::Ok));
        answer
    }
}

async fn relay(keys: MemberKeys) -> Relay {
    let key = Arc::new(Keypair::new());
    let dir = std::env::temp_dir().join(format!("altcanton-ack-task-{}", Keypair::new().pubkey()));
    std::fs::create_dir(&dir).unwrap();
    let svc = RelayService::new(key.clone(), MemberView::fixed(keys), dir.clone());
    let service_acks = svc.acknowledgements();
    let calls = Calls::default();
    let counting = Counting { honest: svc, calls: calls.clone() };
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let serving = tokio::spawn(async move {
        Server::builder().add_service(RelayServer::new(counting))
            .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener)).await.unwrap();
    });
    Relay { key, url: format!("http://{addr}"), service_acks, calls, dir, _serving: serving }
}

/// Run the task for `member` against `relay`, signing for `counter`, and count how often it read
/// the watermark.
fn start(relay: &Relay, member: &str, keypair: &Keypair, counter: solana_address::Address,
    watermark: Arc<AtomicI64>) -> (tokio::task::JoinHandle<()>, Arc<AtomicUsize>)
{
    let reads = Arc::new(AtomicUsize::new(0));
    let client = RelayClient::new(tonic::transport::Endpoint::from_shared(relay.url.clone()).unwrap().connect_lazy());
    let counted = reads.clone();
    let task = tokio::spawn(acknowledge::run(member.to_string(), "d".to_string(), client,
        keypair.insecure_clone(), counter, TICK, move || {
            counted.fetch_add(1, Ordering::SeqCst);
            let w = watermark.clone();
            async move { Ok(w.load(Ordering::SeqCst)) }
        }));
    (task, reads)
}

async fn held(relay: &Relay, member: &str) -> Option<u64> {
    relay.service_acks.get().await.unwrap().get(member).copied()
}

/// **Nothing applied sends nothing; then the task acknowledges `applied + 1`, and follows the
/// watermark up.**
#[tokio::test]
async fn the_task_acknowledges_the_watermark_plus_one() {
    let p1 = Keypair::new();
    let relay = relay(MemberKeys::new([("p1", p1.pubkey())]).unwrap()).await;
    let watermark = Arc::new(AtomicI64::new(-1));
    let (task, reads) = start(&relay, "p1", &p1, counter_address(&relay.key.pubkey()), watermark.clone());

    while reads.load(Ordering::SeqCst) < 3 { tokio::time::sleep(TICK).await; }
    assert_eq!(held(&relay, "p1").await, None, "nothing is applied, so nothing is acknowledged");
    assert!(!relay.dir.join("acks").exists());

    watermark.store(6, Ordering::SeqCst);
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while held(&relay, "p1").await != Some(7) {
        assert!(tokio::time::Instant::now() < deadline, "the relay never held 7");
        tokio::time::sleep(TICK).await;
    }
    watermark.store(40, Ordering::SeqCst);
    while held(&relay, "p1").await != Some(41) {
        assert!(tokio::time::Instant::now() < deadline, "the relay never held 41");
        tokio::time::sleep(TICK).await;
    }
    // **A watermark that does not move sends nothing more**: two acknowledgements in all, one per
    // value, however many intervals pass.
    let read = reads.load(Ordering::SeqCst);
    while reads.load(Ordering::SeqCst) < read + 5 { tokio::time::sleep(TICK).await; }
    assert_eq!(*relay.calls.lock().unwrap(), vec![Code::Ok, Code::Ok]);
    task.abort();
}

/// **The task signs for its own domain's counter**: pointed at a relay whose counter is another,
/// every acknowledgement is refused, and the relay records nothing.
#[tokio::test]
async fn an_acknowledgement_for_another_domain_records_nothing() {
    let p1 = Keypair::new();
    let relay = relay(MemberKeys::new([("p1", p1.pubkey())]).unwrap()).await;
    let watermark = Arc::new(AtomicI64::new(6));
    let other = counter_address(&Keypair::new().pubkey());
    let (task, reads) = start(&relay, "p1", &p1, other, watermark);
    while relay.calls.lock().unwrap().len() < 2 { tokio::time::sleep(TICK).await; }
    assert!(reads.load(Ordering::SeqCst) >= 2);
    // Sent, refused as unauthenticated, and sent again: a refused value is never taken as held.
    assert!(relay.calls.lock().unwrap().iter().all(|c| *c == Code::Unauthenticated), "{:?}", relay.calls.lock().unwrap());
    assert_eq!(held(&relay, "p1").await, None);
    task.abort();
}
