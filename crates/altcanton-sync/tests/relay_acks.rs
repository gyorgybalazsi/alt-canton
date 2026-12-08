//! Issue #128, R3: a member's acknowledgements to the relay, over a real gRPC connection, with no
//! chain. Each refusal is aimed at one field of the signed message.
//!
//! **Every fixture `next` differs from what a dropped field decodes to**: none is 0, and the
//! values a test compares differ from each other.

use altcanton_chain::relay::{self, MemberHistory, MemberKeys, MemberView};
use altcanton_chain::solana::counter_address;
use altcanton_proto::relay_proto::relay_client::RelayClient;
use altcanton_proto::relay_proto::relay_server::RelayServer;
use altcanton_proto::relay_proto::AcknowledgeRequest;
use altcanton_sync::RelayService;
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tonic::transport::{Channel, Server};
use tonic::Code;

struct Net {
    relay: Arc<Keypair>,
    alice: Keypair,
    bob: Keypair,
    keys: MemberKeys,
    dir: PathBuf,
}

impl Net {
    fn new() -> Net {
        let (alice, bob) = (Keypair::new(), Keypair::new());
        let keys = MemberKeys::new([("p1", alice.pubkey()), ("p2", bob.pubkey())]).unwrap();
        let dir = std::env::temp_dir().join(format!("altcanton-acks-{}", Keypair::new().pubkey()));
        std::fs::create_dir(&dir).unwrap();
        Net { relay: Arc::new(Keypair::new()), alice, bob, keys, dir }
    }

    fn service(&self, members: MemberView) -> RelayService {
        RelayService::new(self.relay.clone(), members, self.dir.clone())
    }

    fn fixed(&self) -> RelayService { self.service(MemberView::fixed(self.keys.clone())) }

    /// `signer`'s acknowledgement of `next` as `member`, on this net's counter.
    fn ack(&self, signer: &Keypair, member: &str, next: u64) -> AcknowledgeRequest {
        ack_on(&counter_address(&self.relay.pubkey()), signer, member, next)
    }
}

impl Drop for Net {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); }
}

fn ack_on(counter: &solana_address::Address, signer: &Keypair, member: &str, next: u64) -> AcknowledgeRequest {
    AcknowledgeRequest {
        member: member.to_string(),
        next,
        signature: signer.sign_message(&relay::ack_message(counter, member, next)).as_ref().to_vec(),
    }
}

async fn serve_at(service: RelayService) -> (RelayClient<Channel>, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let serving = tokio::spawn(async move {
        Server::builder().add_service(RelayServer::new(service))
            .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener)).await.unwrap();
    });
    (RelayClient::connect(format!("http://{addr}")).await.unwrap(), serving)
}

/// **An acknowledgement is kept durably, and a restarted relay reads it back.** The second relay
/// is built fresh over the same directory, so only the file can carry the value.
#[tokio::test]
async fn an_acknowledgement_is_recorded_and_survives_a_restart() {
    let net = Net::new();
    let svc = net.fixed();
    let acks = svc.acknowledgements();
    let (mut client, serving) = serve_at(svc).await;
    let answer = client.acknowledge(net.ack(&net.alice, "p1", 17)).await.unwrap().into_inner();
    assert_eq!(answer.next, 17);
    client.acknowledge(net.ack(&net.bob, "p2", 4)).await.unwrap();
    assert_eq!(acks.get().await.unwrap(), BTreeMap::from([("p1".to_string(), 17), ("p2".to_string(), 4)]));
    serving.abort();

    let again = net.fixed();
    assert_eq!(again.acknowledgements().load().await.unwrap(), 2);
    assert_eq!(again.acknowledgements().get().await.unwrap(),
        BTreeMap::from([("p1".to_string(), 17), ("p2".to_string(), 4)]));
}

/// **Only a larger `next` counts.** An earlier one, or a replay, leaves the held value, and the
/// answer says what is held.
#[tokio::test]
async fn an_acknowledgement_never_lowers_what_is_held() {
    let net = Net::new();
    let svc = net.fixed();
    let acks = svc.acknowledgements();
    let (mut client, _serving) = serve_at(svc).await;
    client.acknowledge(net.ack(&net.alice, "p1", 30)).await.unwrap();
    let answer = client.acknowledge(net.ack(&net.alice, "p1", 12)).await.unwrap().into_inner();
    assert_eq!(answer.next, 30);
    let answer = client.acknowledge(net.ack(&net.alice, "p1", 30)).await.unwrap().into_inner();
    assert_eq!(answer.next, 30);
    let answer = client.acknowledge(net.ack(&net.alice, "p1", 31)).await.unwrap().into_inner();
    assert_eq!(answer.next, 31);
    assert_eq!(acks.get().await.unwrap().get("p1"), Some(&31));
}

/// **The counter binds an acknowledgement to one domain.** The same key, member and `next`,
/// signed for another relay's counter, is refused, and nothing is recorded.
#[tokio::test]
async fn an_acknowledgement_signed_for_another_counter_is_refused() {
    let net = Net::new();
    let svc = net.fixed();
    let acks = svc.acknowledgements();
    let (mut client, _serving) = serve_at(svc).await;
    let other = counter_address(&Keypair::new().pubkey());
    let err = client.acknowledge(ack_on(&other, &net.alice, "p1", 9)).await.unwrap_err();
    assert_eq!(err.code(), Code::Unauthenticated, "{err}");
    assert!(acks.get().await.unwrap().is_empty());
    assert!(!net.dir.join("acks").exists());
}

/// Each signed field, changed after signing, fails the signature; another member's key does too.
#[tokio::test]
async fn an_acknowledgement_whose_signature_covers_another_field_is_refused() {
    let net = Net::new();
    let (mut client, _serving) = serve_at(net.fixed()).await;
    let mut moved = net.ack(&net.alice, "p1", 9);
    moved.next = 10;
    assert_eq!(client.acknowledge(moved).await.unwrap_err().code(), Code::Unauthenticated);
    let mut renamed = net.ack(&net.alice, "p1", 9);
    renamed.member = "p2".into();
    assert_eq!(client.acknowledge(renamed).await.unwrap_err().code(), Code::Unauthenticated);
    assert_eq!(client.acknowledge(net.ack(&net.bob, "p1", 9)).await.unwrap_err().code(), Code::Unauthenticated);
}

/// A stranger, a `next` of 0 and a short signature are refused before anything is written.
#[tokio::test]
async fn a_stranger_a_zero_and_a_short_signature_are_refused() {
    let net = Net::new();
    let (mut client, _serving) = serve_at(net.fixed()).await;
    let stranger = Keypair::new();
    assert_eq!(client.acknowledge(net.ack(&stranger, "p9", 9)).await.unwrap_err().code(), Code::PermissionDenied);
    assert_eq!(client.acknowledge(net.ack(&net.alice, "p1", 0)).await.unwrap_err().code(), Code::InvalidArgument);
    let mut short = net.ack(&net.alice, "p1", 9);
    short.signature.pop();
    assert_eq!(client.acknowledge(short).await.unwrap_err().code(), Code::InvalidArgument);
    assert!(!net.dir.join("acks").exists());
}

/// `p2` is a member up to sequence 4 and removed at 5; `p1` throughout.
struct Shrinking { before: MemberKeys, after: MemberKeys, folded: Arc<Mutex<Option<u64>>> }

impl MemberHistory for Shrinking {
    fn members_at(&self, seq: u64) -> MemberKeys { if seq < 5 { self.before.clone() } else { self.after.clone() } }
    fn folded(&self) -> Option<u64> { *self.folded.lock().unwrap() }
}

/// **A removed member still acknowledges what it read as a member**: the key is the one at
/// `next - 1`. An acknowledgement that covers a sequence past its removal is refused.
#[tokio::test]
async fn a_removed_member_acknowledges_under_its_key_at_next_minus_one() {
    let net = Net::new();
    let folded = Arc::new(Mutex::new(Some(20)));
    let after = MemberKeys::new([("p1", net.alice.pubkey())]).unwrap();
    let svc = net.service(MemberView::new(Shrinking { before: net.keys.clone(), after, folded }));
    let acks = svc.acknowledgements();
    let (mut client, _serving) = serve_at(svc).await;
    // Covers sequences 0 to 4, all of which p2 was a member at.
    client.acknowledge(net.ack(&net.bob, "p2", 5)).await.unwrap();
    // Covers 5, where p2 is no member.
    let err = client.acknowledge(net.ack(&net.bob, "p2", 6)).await.unwrap_err();
    assert_eq!(err.code(), Code::PermissionDenied, "{err}");
    assert_eq!(acks.get().await.unwrap().get("p2"), Some(&5));
}

/// **A relay that has not folded far enough says so**, as `FailedPrecondition`, which the sender
/// retries at its next interval, and it takes the acknowledgement once it has.
#[tokio::test]
async fn an_acknowledgement_past_the_relays_fold_waits_for_it() {
    let net = Net::new();
    let folded = Arc::new(Mutex::new(Some(2)));
    let svc = net.service(MemberView::new(Shrinking { before: net.keys.clone(), after: net.keys.clone(),
        folded: folded.clone() }));
    let (mut client, _serving) = serve_at(svc).await;
    // `next` 5 is checked at 4, which needs 3 folded.
    let err = client.acknowledge(net.ack(&net.alice, "p1", 5)).await.unwrap_err();
    assert_eq!(err.code(), Code::FailedPrecondition, "{err}");
    *folded.lock().unwrap() = Some(3);
    client.acknowledge(net.ack(&net.alice, "p1", 5)).await.unwrap();
}

/// **A damaged acknowledgement file is never overwritten.** Loading it fails, which stops a chain
/// domain at start, and every acknowledgement is refused as the relay's own fault, so the bytes an
/// operator has to look at stay as they were.
#[tokio::test]
async fn a_damaged_acknowledgement_file_is_refused_and_kept() {
    let net = Net::new();
    std::fs::write(net.dir.join("acks"), [0xff; 9]).unwrap();
    let svc = net.fixed();
    assert!(svc.acknowledgements().load().await.is_err());
    let (mut client, _serving) = serve_at(svc).await;
    let err = client.acknowledge(net.ack(&net.alice, "p1", 9)).await.unwrap_err();
    assert_eq!(err.code(), Code::Internal, "{err}");
    assert_eq!(std::fs::read(net.dir.join("acks")).unwrap(), vec![0xff; 9]);
}
