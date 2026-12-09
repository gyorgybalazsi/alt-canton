//! The relay service over a real gRPC connection, with no chain. A submitter's store and a
//! member's fetch are built by hand here, so every refusal can be aimed at one field.
//!
//! **Every fixture value differs from what a dropped field decodes to.** The salts are distinct and
//! non-zero, one envelope has two recipients, and the broadcasts-before counts are not all zero.

use altcanton_chain::relay::{self, MemberHistory, MemberKeys, MemberView};
use altcanton_proto::relay_proto::relay_client::RelayClient;
use altcanton_proto::relay_proto::relay_server::RelayServer;
use altcanton_proto::relay_proto::{FetchRequest, StoreRequest};
use altcanton_proto::Envelope;
use altcanton_sync::RelayService;
use altcanton_validation::batch::{self, Batch, Delivered, Salt, BROADCAST};
use altcanton_validation::Hash;
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tonic::transport::{Channel, Server};
use tonic::Code;

struct Net {
    relay: Arc<Keypair>,
    alice: Keypair,
    bob: Keypair,
    mediator: Keypair,
    keys: MemberKeys,
    dir: PathBuf,
}

impl Net {
    fn new() -> Net {
        let (alice, bob, mediator) = (Keypair::new(), Keypair::new(), Keypair::new());
        let keys = MemberKeys::new([("p1", alice.pubkey()), ("p2", bob.pubkey()),
            ("mediator", mediator.pubkey())]).unwrap();
        let dir = std::env::temp_dir().join(format!("altcanton-relay-{}", Keypair::new().pubkey()));
        std::fs::create_dir(&dir).unwrap();
        Net { relay: Arc::new(Keypair::new()), alice, bob, mediator, keys, dir }
    }

    /// A relay on a fresh port over this net's directory, and the task serving it.
    async fn serve(&self) -> (RelayClient<Channel>, tokio::task::JoinHandle<()>) {
        serve_at(RelayService::new(self.relay.clone(), MemberView::fixed(self.keys.clone()), self.dir.clone())).await
    }
}

impl Drop for Net {
    fn drop(&mut self) { let _ = std::fs::remove_dir_all(&self.dir); }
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

fn s(v: &[&str]) -> Vec<String> { v.iter().map(|x| x.to_string()).collect() }

fn envelopes() -> Vec<Envelope> {
    vec![
        Envelope::to(s(&["p2", "p1"]), b"to p1 and p2".to_vec()),
        Envelope::broadcast(b"broadcast one".to_vec()),
        Envelope::to(s(&["p1"]), b"to p1".to_vec()),
        Envelope::to(s(&["mediator"]), b"to the mediator".to_vec()),
        Envelope::broadcast(b"broadcast two".to_vec()),
    ]
}

/// Four leaves: the broadcast leaf and three members.
fn salts() -> Vec<Salt> { (0..4).map(|i| [i as u8 + 7; 32]).collect() }

fn root_of(net: &Net, envelopes: &[Envelope], salts: &[Salt]) -> Hash {
    Batch::new(&net.keys.members(), salts,
        envelopes.iter().map(|e| (e.recipients.as_slice(), e.payload.as_slice()))).unwrap().root()
}

fn store_request(submitter: &Keypair, signer: &Keypair, root: &Hash, envelopes: Vec<Envelope>,
    salts: &[Salt]) -> StoreRequest
{
    StoreRequest {
        submitter: submitter.pubkey().to_bytes().to_vec(),
        envelopes,
        salts: salts.iter().map(|s| s.to_vec()).collect(),
        signature: signer.sign_message(&relay::store_message(root)).as_ref().to_vec(),
        topology_seq: 0,
    }
}

fn fetch_request(signer: &Keypair, root: &Hash, member: &str) -> FetchRequest {
    FetchRequest {
        root: root.0.to_vec(),
        member: member.to_string(),
        signature: signer.sign_message(&relay::fetch_message(root, member)).as_ref().to_vec(),
    }
}

/// Store the fixture as `p2`, and return its root.
async fn store_fixture(net: &Net, client: &mut RelayClient<Channel>) -> Hash {
    let root = root_of(net, &envelopes(), &salts());
    client.store(store_request(&net.bob, &net.bob, &root, envelopes(), &salts())).await.unwrap();
    root
}

fn delivered(before: u32, recipients: &[&str], payload: &[u8]) -> Delivered {
    Delivered { broadcasts_before: before, recipients: s(recipients), payload: payload.to_vec() }
}

#[tokio::test]
async fn a_stored_batch_is_fetched_back_and_verifies_against_the_root() {
    let net = Net::new();
    let (mut client, _serving) = net.serve().await;
    let root = root_of(&net, &envelopes(), &salts());

    // Stored by two members, so a receipt bound to one fixed member cannot pass for both.
    for submitter in [&net.alice, &net.bob] {
        let stored = client.store(store_request(submitter, submitter, &root, envelopes(), &salts()))
            .await.unwrap().into_inner();
        assert_eq!(relay::hash_of(&stored.root).unwrap(), root);
        let receipt = relay::signature_of(&stored.receipt).unwrap();
        assert!(receipt.verify(net.relay.pubkey().as_ref(),
            &relay::receipt_message(&root, &submitter.pubkey(), stored.not_after)),
            "the receipt must be the relay's signature over root, this submitter and the deadline it reports");
    }

    let fetched = client.fetch(fetch_request(&net.bob, &root, "p2")).await.unwrap().into_inner();
    let members = net.keys.members();
    let own = batch::verify(&root, &members, "p2",
        &relay::leaf_from_wire(fetched.own.unwrap()).unwrap()).unwrap();
    let broadcasts = batch::verify(&root, &members, BROADCAST,
        &relay::leaf_from_wire(fetched.broadcast.unwrap()).unwrap()).unwrap();
    assert_eq!(batch::interleave(&own, &broadcasts).unwrap(), vec![
        delivered(0, &["p2", "p1"], b"to p1 and p2"),
        delivered(0, &[], b"broadcast one"),
        delivered(1, &[], b"broadcast two"),
    ]);
}

#[tokio::test]
async fn each_member_fetches_its_own_leaf() {
    let net = Net::new();
    let (mut client, _serving) = net.serve().await;
    let root = store_fixture(&net, &mut client).await;
    let fetched = client.fetch(fetch_request(&net.mediator, &root, "mediator")).await.unwrap().into_inner();
    let own = batch::verify(&root, &net.keys.members(), "mediator",
        &relay::leaf_from_wire(fetched.own.unwrap()).unwrap()).unwrap();
    assert_eq!(own, vec![delivered(1, &["mediator"], b"to the mediator")]);
}

#[tokio::test]
async fn a_restarted_relay_serves_a_batch_it_stored_before() {
    let net = Net::new();
    let (mut first, serving) = net.serve().await;
    let root = store_fixture(&net, &mut first).await;
    // Stopped before the second starts, so nothing the first held in memory can answer.
    serving.abort();
    let _ = serving.await;
    let (mut restarted, _serving) = net.serve().await;
    let fetched = restarted.fetch(fetch_request(&net.alice, &root, "p1")).await.unwrap().into_inner();
    let own = batch::verify(&root, &net.keys.members(), "p1",
        &relay::leaf_from_wire(fetched.own.unwrap()).unwrap()).unwrap();
    assert_eq!(own.len(), 2);
}

#[tokio::test]
async fn a_store_from_a_key_outside_the_map_is_refused() {
    let net = Net::new();
    let (mut client, _serving) = net.serve().await;
    let stranger = Keypair::new();
    let root = root_of(&net, &envelopes(), &salts());
    let err = client.store(store_request(&stranger, &stranger, &root, envelopes(), &salts())).await.unwrap_err();
    assert_eq!(err.code(), Code::PermissionDenied, "{err}");
}

#[tokio::test]
async fn a_store_signed_by_another_members_key_is_refused() {
    let net = Net::new();
    let (mut client, _serving) = net.serve().await;
    let root = root_of(&net, &envelopes(), &salts());
    let err = client.store(store_request(&net.alice, &net.bob, &root, envelopes(), &salts())).await.unwrap_err();
    assert_eq!(err.code(), Code::Unauthenticated, "{err}");
}

#[tokio::test]
async fn a_store_whose_signature_covers_another_root_is_refused() {
    let net = Net::new();
    let (mut client, _serving) = net.serve().await;
    let other = root_of(&net, &envelopes()[..1], &salts());
    let err = client.store(store_request(&net.alice, &net.alice, &other, envelopes(), &salts())).await.unwrap_err();
    assert_eq!(err.code(), Code::Unauthenticated, "{err}");
}

#[tokio::test]
async fn a_store_whose_salts_do_not_match_the_leaves_is_refused() {
    let net = Net::new();
    let (mut client, _serving) = net.serve().await;
    let root = root_of(&net, &envelopes(), &salts());
    // Both directions: four leaves need four salts, so three and five are equally wrong.
    let surplus = [salts().as_slice(), &salts()[..1]].concat();
    for (what, salts) in [("three", salts()[..3].to_vec()), ("five", surplus)] {
        let err = client.store(store_request(&net.alice, &net.alice, &root, envelopes(), &salts))
            .await.unwrap_err();
        assert_eq!(err.code(), Code::InvalidArgument, "{what}: {err}");
        assert!(err.message().contains("salts"), "{what}: {err}");
    }
}

#[tokio::test]
async fn a_store_naming_a_recipient_outside_the_map_is_refused() {
    let net = Net::new();
    let (mut client, _serving) = net.serve().await;
    let mut bad = envelopes();
    bad.push(Envelope::to(s(&["p9"]), b"to nobody".to_vec()));
    let err = client.store(store_request(&net.alice, &net.alice, &Hash([1; 32]), bad, &salts()))
        .await.unwrap_err();
    assert_eq!(err.code(), Code::InvalidArgument, "{err}");
    assert!(err.message().contains("p9"), "{err}");
}

#[tokio::test]
async fn a_relay_that_cannot_write_the_batch_issues_no_receipt() {
    let net = Net::new();
    let missing = net.dir.join("absent");
    let (mut client, _serving) = serve_at(RelayService::new(net.relay.clone(), MemberView::fixed(net.keys.clone()), missing)).await;
    let root = root_of(&net, &envelopes(), &salts());
    let err = client.store(store_request(&net.alice, &net.alice, &root, envelopes(), &salts())).await.unwrap_err();
    assert_eq!(err.code(), Code::Internal, "{err}");
}

#[tokio::test]
async fn a_store_writes_the_batch_under_its_root() {
    let net = Net::new();
    let (mut client, _serving) = net.serve().await;
    let root = store_fixture(&net, &mut client).await;
    assert!(net.dir.join(format!("{root}.batch")).is_file());
    assert!(net.dir.join(format!("{root}.until")).is_file(), "the deadline sits beside the batch");
    let names: Vec<_> = std::fs::read_dir(&net.dir).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names.len(), 2, "the batch, its deadline, and no temporary file: {names:?}");
}

#[tokio::test]
async fn a_fetch_signed_by_another_member_is_refused() {
    let net = Net::new();
    let (mut client, _serving) = net.serve().await;
    let root = store_fixture(&net, &mut client).await;
    let err = client.fetch(fetch_request(&net.bob, &root, "p1")).await.unwrap_err();
    assert_eq!(err.code(), Code::Unauthenticated, "{err}");
}

#[tokio::test]
async fn a_fetch_whose_signature_covers_another_root_is_refused() {
    let net = Net::new();
    let (mut client, _serving) = net.serve().await;
    let root = store_fixture(&net, &mut client).await;
    let mut request = fetch_request(&net.alice, &Hash([3; 32]), "p1");
    request.root = root.0.to_vec();
    let err = client.fetch(request).await.unwrap_err();
    assert_eq!(err.code(), Code::Unauthenticated, "{err}");
}

/// **Anyone may read a batch's broadcasts** (piece 3): a node admitted later reads its own
/// admission there. A caller naming no member, or the broadcast leaf itself, receives the
/// broadcast leaf and no other.
#[tokio::test]
async fn a_fetch_for_a_non_member_or_the_broadcast_key_serves_the_broadcasts_alone() {
    let net = Net::new();
    let (mut client, _serving) = net.serve().await;
    let root = store_fixture(&net, &mut client).await;
    for member in ["p9", BROADCAST] {
        let fetched = client.fetch(fetch_request(&Keypair::new(), &root, member)).await.unwrap().into_inner();
        assert!(fetched.own.is_none(), "{member:?} is no member, so it has no leaf");
        let broadcasts = batch::verify(&root, &net.keys.members(), BROADCAST,
            &relay::leaf_from_wire(fetched.broadcast.unwrap()).unwrap()).unwrap();
        assert_eq!(broadcasts.len(), 2, "{member:?}");
    }
}

#[tokio::test]
async fn a_fetch_for_a_root_never_stored_is_not_found() {
    let net = Net::new();
    let (mut client, _serving) = net.serve().await;
    let err = client.fetch(fetch_request(&net.alice, &Hash([5; 32]), "p1")).await.unwrap_err();
    assert_eq!(err.code(), Code::NotFound, "{err}");
}

/// **Issue #159: only a missing file answers `NotFound`.** A relay whose disk fails must not tell
/// a member that the batch never existed. A directory under the batch's name opens, and reading
/// it fails with `EISDIR` on Linux and macOS alike, so the read fails without the file being
/// missing.
#[tokio::test]
async fn a_batch_the_relay_cannot_read_is_its_own_fault_not_a_missing_batch() {
    let net = Net::new();
    let (mut client, _serving) = net.serve().await;
    let root = Hash([5; 32]);
    std::fs::create_dir(net.dir.join(format!("{root}.batch"))).unwrap();
    let err = client.fetch(fetch_request(&net.alice, &root, "p1")).await.unwrap_err();
    assert_eq!(err.code(), Code::Internal, "{err}");
    assert!(err.message().contains(&format!("reading batch {root}")), "{err}");
}

#[tokio::test]
async fn a_batch_damaged_on_disk_is_not_served() {
    let net = Net::new();
    let (mut client, _serving) = net.serve().await;
    let root = store_fixture(&net, &mut client).await;
    let other = root_of(&net, &envelopes()[..2], &salts());
    client.store(store_request(&net.alice, &net.alice, &other, envelopes()[..2].to_vec(), &salts()))
        .await.unwrap();
    std::fs::copy(net.dir.join(format!("{other}.batch")), net.dir.join(format!("{root}.batch"))).unwrap();
    let err = client.fetch(fetch_request(&net.alice, &root, "p1")).await.unwrap_err();
    assert_eq!(err.code(), Code::Internal, "{err}");
    // `fetch` answers `Internal` at five sites, so the code alone does not say which ran. This
    // test exists for the on-disk root check, and the message is what names it.
    //
    // **The root is named, not just the phrase.** `BatchError::UnknownRecipient` carries a
    // recipient string read off disk, so the "no longer forms a batch" branch can quote arbitrary
    // caller text. Naming `other` pins the branch whatever a future fixture stores, and pins that
    // the file served was the copied batch.
    assert!(err.message().contains(&format!("hashes to {other}")), "{err}");
}

#[tokio::test]
async fn a_store_with_a_short_field_is_refused() {
    let net = Net::new();
    let (mut client, _serving) = net.serve().await;
    let root = root_of(&net, &envelopes(), &salts());
    let good = || store_request(&net.alice, &net.alice, &root, envelopes(), &salts());
    let mut short_submitter = good();
    short_submitter.submitter.pop();
    let mut short_salt = good();
    short_salt.salts[2].pop();
    let mut short_signature = good();
    short_signature.signature.pop();
    for (what, request) in [("submitter", short_submitter), ("salt", short_salt), ("signature", short_signature)] {
        let err = client.store(request).await.unwrap_err();
        assert_eq!(err.code(), Code::InvalidArgument, "{what}: {err}");
        assert!(err.message().contains("bytes, and one was"), "{what}: {err}");
    }
}

#[tokio::test]
async fn a_fetch_with_a_short_field_is_refused() {
    let net = Net::new();
    let (mut client, _serving) = net.serve().await;
    let root = store_fixture(&net, &mut client).await;
    let mut short_root = fetch_request(&net.alice, &root, "p1");
    short_root.root.pop();
    let mut short_signature = fetch_request(&net.alice, &root, "p1");
    short_signature.signature.pop();
    for (what, request) in [("root", short_root), ("signature", short_signature)] {
        let err = client.fetch(request).await.unwrap_err();
        assert_eq!(err.code(), Code::InvalidArgument, "{what}: {err}");
        assert!(err.message().contains("bytes, and one was"), "{what}: {err}");
    }
}

#[tokio::test]
async fn a_stored_file_that_no_longer_decodes_is_the_relays_fault() {
    let net = Net::new();
    let (mut client, _serving) = net.serve().await;
    let root = store_fixture(&net, &mut client).await;
    std::fs::write(net.dir.join(format!("{root}.batch")), [0xff; 16]).unwrap();
    let err = client.fetch(fetch_request(&net.alice, &root, "p1")).await.unwrap_err();
    assert_eq!(err.code(), Code::Internal, "{err}");
    assert!(err.message().contains("does not decode"), "{err}");
}

/// A member list that gains `p3` from topology sequence 5, folded as far as the test says.
struct Growing {
    before: MemberKeys,
    after: MemberKeys,
    folded: Arc<Mutex<Option<u64>>>,
}

impl MemberHistory for Growing {
    fn members_at(&self, seq: u64) -> MemberKeys { if seq < 5 { self.before.clone() } else { self.after.clone() } }
    fn folded(&self) -> Option<u64> { *self.folded.lock().unwrap() }
}

impl Net {
    /// The net's members, then `p3` from sequence 5, and the handle that moves the fold.
    fn growing(&self, p3: &Keypair, folded: Option<u64>) -> (MemberView, Arc<Mutex<Option<u64>>>) {
        let after = MemberKeys::new([("p1", self.alice.pubkey()), ("p2", self.bob.pubkey()),
            ("mediator", self.mediator.pubkey()), ("p3", p3.pubkey())]).unwrap();
        let folded = Arc::new(Mutex::new(folded));
        (MemberView::new(Growing { before: self.keys.clone(), after, folded: folded.clone() }), folded)
    }
}

/// **A batch stays servable after the member list changes** (piece 3, which closes issue #151).
/// It is rebuilt under the list at its own topology sequence, which its stored request names.
#[tokio::test]
async fn a_batch_stored_before_a_member_joined_is_still_served() {
    let net = Net::new();
    let (mut client, _serving) = net.serve().await;
    let root = store_fixture(&net, &mut client).await;
    let p3 = Keypair::new();
    let (members, _) = net.growing(&p3, Some(9));
    let (mut grown, _grown) = serve_at(RelayService::new(net.relay.clone(), members, net.dir.clone())).await;
    let fetched = grown.fetch(fetch_request(&net.alice, &root, "p1")).await.unwrap().into_inner();
    assert_eq!(fetched.topology_seq, 0);
    batch::verify(&root, &net.keys.members(), "p1", &relay::leaf_from_wire(fetched.own.unwrap()).unwrap()).unwrap();
    // p3 joined after this batch, so it has no leaf in it.
    let fetched = grown.fetch(fetch_request(&p3, &root, "p3")).await.unwrap().into_inner();
    assert!(fetched.own.is_none());
}

/// **The root binds the topology sequence** (T8). A batch built over the list at 5 has a leaf
/// for p3, and its root is not the root of the same envelopes and salts at 0; the relay rebuilds
/// it at the sequence the request names and serves p3 its leaf.
#[tokio::test]
async fn a_batch_is_built_over_the_list_at_its_own_topology_sequence() {
    let net = Net::new();
    let p3 = Keypair::new();
    let (members, _) = net.growing(&p3, Some(9));
    let (mut client, _serving) = serve_at(RelayService::new(net.relay.clone(), members.clone(), net.dir.clone())).await;
    let keys = members.members_at(5).unwrap();
    let salts: Vec<Salt> = (0..5).map(|i| [i as u8 + 7; 32]).collect();
    let mut envelopes = envelopes();
    envelopes.push(Envelope::to(s(&["p3"]), b"to p3".to_vec()));
    let batch = |at: u64| Batch::new(&keys.members().at(at), &salts,
        envelopes.iter().map(|e| (e.recipients.as_slice(), e.payload.as_slice()))).unwrap().root();
    let root = batch(5);
    assert_ne!(root, batch(0), "the sequence is part of the root");

    // Signed over the root at 0, stored at 5: the relay's root differs, so the signature fails.
    let mut stale = store_request(&p3, &p3, &batch(0), envelopes.clone(), &salts);
    stale.topology_seq = 5;
    assert_eq!(client.store(stale).await.unwrap_err().code(), Code::Unauthenticated);

    let mut request = store_request(&p3, &p3, &root, envelopes.clone(), &salts);
    request.topology_seq = 5;
    client.store(request).await.unwrap();
    let fetched = client.fetch(fetch_request(&p3, &root, "p3")).await.unwrap().into_inner();
    assert_eq!(fetched.topology_seq, 5);
    let own = batch::verify(&root, &keys.members().at(5), "p3",
        &relay::leaf_from_wire(fetched.own.unwrap()).unwrap()).unwrap();
    assert_eq!(own, vec![delivered(2, &["p3"], b"to p3")]);
}

/// **A relay that has not folded a batch's topology says so**, as `FailedPrecondition`, which a
/// submitter retries, and it stores the batch once it has. A member admitted at 5 is no member
/// of a batch at 4, whatever it signs.
#[tokio::test]
async fn a_store_at_a_topology_the_relay_has_not_folded_is_refused_until_it_has() {
    let net = Net::new();
    let p3 = Keypair::new();
    let (members, folded) = net.growing(&p3, Some(3));
    let (mut client, _serving) = serve_at(RelayService::new(net.relay.clone(), members.clone(), net.dir.clone())).await;
    let keys = members.members_at(4).unwrap();
    let root_at = |at: u64| Batch::new(&keys.members().at(at), &salts(),
        envelopes().iter().map(|e| (e.recipients.as_slice(), e.payload.as_slice()))).unwrap().root();

    let mut request = store_request(&net.alice, &net.alice, &root_at(5), envelopes(), &salts());
    request.topology_seq = 5;
    let err = client.store(request.clone()).await.unwrap_err();
    assert_eq!(err.code(), Code::FailedPrecondition, "{err}");
    *folded.lock().unwrap() = Some(4);
    let err = client.store(request.clone()).await.unwrap_err();
    assert_eq!(err.code(), Code::InvalidArgument, "p3 is a member at 5, so four salts no longer fit: {err}");

    let mut early = store_request(&p3, &p3, &root_at(4), envelopes(), &salts());
    early.topology_seq = 4;
    assert_eq!(client.store(early).await.unwrap_err().code(), Code::PermissionDenied);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_stores_of_one_batch_all_get_receipts() {
    let net = Net::new();
    let (client, _serving) = net.serve().await;
    let root = root_of(&net, &envelopes(), &salts());
    let stores = (0..8).map(|_| {
        let mut client = client.clone();
        let request = store_request(&net.alice, &net.alice, &root, envelopes(), &salts());
        tokio::spawn(async move { client.store(request).await })
    }).collect::<Vec<_>>();
    for store in stores {
        store.await.unwrap().expect("every concurrent store of one batch gets its receipt");
    }
    let names: Vec<_> = std::fs::read_dir(&net.dir).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names.len(), 2, "one batch file, its deadline, and no temporary file: {names:?}");
    let fetched = client.clone().fetch(fetch_request(&net.alice, &root, "p1")).await.unwrap().into_inner();
    batch::verify(&root, &net.keys.members(), "p1", &relay::leaf_from_wire(fetched.own.unwrap()).unwrap()).unwrap();
}

// Issue #128, R1: the receipt's deadline and the file that records it.

fn now_micros() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_micros() as i64
}

fn deadline_on_disk(net: &Net, root: &Hash) -> Option<i64> {
    std::fs::read(net.dir.join(format!("{root}.until"))).ok()
        .map(|b| i64::from_le_bytes(b.as_slice().try_into().unwrap()))
}

/// **A receipt's deadline is its TTL past this host's clock, and the file beside the batch holds
/// it before the receipt is returned.** The TTL is far from the default, so a relay that ignored
/// `with_receipt_ttl` fails.
#[tokio::test]
async fn a_receipt_carries_its_deadline_and_the_relay_records_it() {
    let net = Net::new();
    let ttl = std::time::Duration::from_secs(7_000);
    let (mut client, _serving) = serve_at(RelayService::new(net.relay.clone(),
        MemberView::fixed(net.keys.clone()), net.dir.clone()).with_receipt_ttl(ttl)).await;
    let root = root_of(&net, &envelopes(), &salts());
    let before = now_micros();
    let stored = client.store(store_request(&net.bob, &net.bob, &root, envelopes(), &salts()))
        .await.unwrap().into_inner();
    let after = now_micros();
    let ttl = ttl.as_micros() as i64;
    assert!(stored.not_after >= before + ttl && stored.not_after <= after + ttl, "{}", stored.not_after);
    assert_eq!(deadline_on_disk(&net, &root), Some(stored.not_after));
}

/// **A second receipt for one root raises the recorded deadline, and an earlier one never lowers
/// it**: the relay must hold the batch until the last receipt it signed expires.
#[tokio::test]
async fn a_root_keeps_the_latest_deadline_any_receipt_named() {
    let net = Net::new();
    let root = root_of(&net, &envelopes(), &salts());
    let store = |ttl_s: u64| {
        let service = RelayService::new(net.relay.clone(), MemberView::fixed(net.keys.clone()), net.dir.clone())
            .with_receipt_ttl(std::time::Duration::from_secs(ttl_s));
        let request = store_request(&net.bob, &net.bob, &root, envelopes(), &salts());
        async move {
            let (mut client, _serving) = serve_at(service).await;
            client.store(request).await.unwrap().into_inner().not_after
        }
    };
    let first = store(1_000).await;
    let later = store(5_000).await;
    assert!(later > first);
    assert_eq!(deadline_on_disk(&net, &root), Some(later));
    let earlier = store(10).await;
    assert!(earlier < later);
    assert_eq!(deadline_on_disk(&net, &root), Some(later), "an earlier deadline must not lower the record");
}

/// **A deadline stays ahead of the chain's record time, not just this host's clock**, so a relay
/// whose clock runs behind the cluster never signs a receipt that is already expired.
#[tokio::test]
async fn a_chain_ahead_of_the_relays_clock_lifts_the_deadline() {
    let net = Net::new();
    let observed = altcanton_sync::relay::ObservedRecordTime::default();
    let ahead = now_micros() + 3_600_000_000;
    observed.observe(ahead);
    observed.observe(ahead - 1); // record time never goes back, and neither does the observation
    let ttl = std::time::Duration::from_secs(60);
    let (mut client, _serving) = serve_at(RelayService::new(net.relay.clone(),
        MemberView::fixed(net.keys.clone()), net.dir.clone()).with_receipt_ttl(ttl).with_observed(observed)).await;
    let root = root_of(&net, &envelopes(), &salts());
    let stored = client.store(store_request(&net.bob, &net.bob, &root, envelopes(), &salts()))
        .await.unwrap().into_inner();
    assert_eq!(stored.not_after, ahead + 60_000_000);
}

/// **A batch stored before receipts carried a deadline gets one at start**, and a batch that has
/// one keeps it. Without adoption, no later sweep could ever delete the first kind.
#[tokio::test]
async fn a_batch_without_a_deadline_is_adopted_and_one_with_a_deadline_is_kept() {
    let net = Net::new();
    let root = store_fixture(&net, &mut net.serve().await.0).await;
    let dated = deadline_on_disk(&net, &root).unwrap();
    // A batch written by the relay before R1: its file, no deadline beside it.
    let undated = Hash([0xAB; 32]);
    std::fs::copy(net.dir.join(format!("{root}.batch")), net.dir.join(format!("{undated}.batch"))).unwrap();

    let ttl = std::time::Duration::from_secs(9_000);
    let service = RelayService::new(net.relay.clone(), MemberView::fixed(net.keys.clone()), net.dir.clone())
        .with_receipt_ttl(ttl);
    let before = now_micros();
    assert_eq!(service.adopt_undated().await.unwrap(), 1);
    let adopted = deadline_on_disk(&net, &undated).expect("adopted");
    assert!(adopted >= before + ttl.as_micros() as i64, "{adopted}");
    assert_eq!(deadline_on_disk(&net, &root), Some(dated), "a dated batch keeps its deadline");
    assert_eq!(service.adopt_undated().await.unwrap(), 0, "adoption happens once");
    // Only the two batches and their two deadlines: no temporary file left behind.
    assert_eq!(std::fs::read_dir(&net.dir).unwrap().count(), 4);

    // A deadline file that cannot be read is neither adopted over nor fatal.
    let torn = Hash([0xCD; 32]);
    std::fs::copy(net.dir.join(format!("{root}.batch")), net.dir.join(format!("{torn}.batch"))).unwrap();
    std::fs::write(net.dir.join(format!("{torn}.until")), [1, 2, 3]).unwrap();
    assert_eq!(service.adopt_undated().await.unwrap(), 0);
    assert_eq!(std::fs::read(net.dir.join(format!("{torn}.until"))).unwrap(), vec![1, 2, 3]);
}

/// **Concurrent stores of one root under different TTLs leave the largest deadline any of them
/// returned.** The raise is read-then-write, so without the deadline lock a store with an earlier
/// deadline can read the old value and land last.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_stores_with_different_deadlines_keep_the_latest() {
    let net = Net::new();
    let root = root_of(&net, &envelopes(), &salts());
    // Eight services over one directory, each with its own TTL, so the stores' deadlines differ.
    let mut clients = Vec::new();
    for i in 1..=8u64 {
        clients.push(serve_at(RelayService::new(net.relay.clone(), MemberView::fixed(net.keys.clone()),
            net.dir.clone()).with_receipt_ttl(std::time::Duration::from_secs(1_000 * i))).await);
    }
    // Twenty rounds: without the lock, three runs of five rounds failed two times in three.
    for round in 0..20 {
        let _ = std::fs::remove_file(net.dir.join(format!("{root}.until")));
        let stores = clients.iter().map(|(client, _)| {
            let mut client = client.clone();
            let request = store_request(&net.alice, &net.alice, &root, envelopes(), &salts());
            tokio::spawn(async move { client.store(request).await.unwrap().into_inner().not_after })
        }).collect::<Vec<_>>();
        let mut latest = i64::MIN;
        for store in stores { latest = latest.max(store.await.unwrap()); }
        assert_eq!(deadline_on_disk(&net, &root), Some(latest), "round {round}");
    }
}

// Issue #128, R2: a batch no order named is deleted once the chain passes its deadline.

/// A relay over `net`'s directory whose sweep compares with `observed`, and its tracker.
fn sweeper(net: &Net, observed: &altcanton_sync::relay::ObservedRecordTime)
    -> (RelayService, std::sync::Arc<altcanton_sync::relay::Orphans>)
{
    let service = RelayService::new(net.relay.clone(), MemberView::fixed(net.keys.clone()), net.dir.clone())
        .with_observed(observed.clone());
    let orphans = service.orphans();
    (service, orphans)
}

/// **An orphan goes once the chain's record time is strictly past its deadline, and not at it**
/// (a boundary row): an order stamped exactly at the deadline is still accepted by the program.
#[tokio::test]
async fn an_orphan_is_deleted_only_once_the_chain_is_past_its_deadline() {
    let net = Net::new();
    let observed = altcanton_sync::relay::ObservedRecordTime::default();
    let (service, orphans) = sweeper(&net, &observed);
    let (mut client, _serving) = serve_at(service).await;
    let root = store_fixture(&net, &mut client).await;
    let not_after = deadline_on_disk(&net, &root).unwrap();
    assert_eq!(orphans.candidates(), 1);

    assert!(orphans.sweep().await.is_empty(), "no record time seen yet");
    observed.observe(not_after);
    assert!(orphans.sweep().await.is_empty(), "an order stamped at the deadline still lands");
    assert!(net.dir.join(format!("{root}.batch")).exists());
    observed.observe(not_after + 1);
    assert_eq!(orphans.sweep().await, vec![root]);
    assert!(!net.dir.join(format!("{root}.batch")).exists());
    assert!(!net.dir.join(format!("{root}.until")).exists(), "its deadline goes with it");
    assert_eq!(orphans.candidates(), 0);
}

/// **An ordered batch is never swept**, also when it is stored again after it was ordered, which
/// makes it a fresh candidate by its store alone.
#[tokio::test]
async fn an_ordered_batch_is_never_swept_even_when_stored_again() {
    let net = Net::new();
    let observed = altcanton_sync::relay::ObservedRecordTime::default();
    let (service, orphans) = sweeper(&net, &observed);
    let (mut client, _serving) = serve_at(service).await;
    let root = store_fixture(&net, &mut client).await;
    let not_after = deadline_on_disk(&net, &root).unwrap();
    orphans.ordered(root, 0, not_after - 1);
    store_fixture(&net, &mut client).await;
    observed.observe(i64::MAX);
    assert!(orphans.sweep().await.is_empty());
    assert!(net.dir.join(format!("{root}.batch")).exists());
}

/// **`track` marks each delivered root ordered and moves the record time**, so a sweep past every
/// deadline deletes only the root no order named. Off the chain a delivery names no root and only
/// moves the time. (Which of the two it does first is not load-bearing, and no test pins it.)
#[tokio::test]
async fn the_tracked_stream_marks_each_delivered_root_and_moves_the_time() {
    use altcanton_chain::Delivery;
    use altcanton_proto::SequencedMessage;
    use tokio_stream::StreamExt;
    let net = Net::new();
    let observed = altcanton_sync::relay::ObservedRecordTime::default();
    let (service, orphans) = sweeper(&net, &observed);
    let (mut client, _serving) = serve_at(service).await;
    let ordered = store_fixture(&net, &mut client).await;
    let mut other = envelopes();
    other.push(Envelope::broadcast(b"another batch".to_vec()));
    let orphan = root_of(&net, &other, &salts());
    client.store(store_request(&net.bob, &net.bob, &orphan, other, &salts())).await.unwrap();
    let far = i64::MAX / 2;
    let delivery = |sequence: u64, root: Option<Hash>| Ok::<_, tonic::Status>(Delivery {
        message: SequencedMessage { sequence, sender: "p2".into(), envelopes: vec![], domain: "default".into(),
            nullifiers: vec![], release: None, record_time: far },
        cursor: None, root });
    let mut stream = altcanton_sync::relay::track(tokio_stream::iter(vec![delivery(0, Some(ordered))]),
        orphans.clone());
    stream.next().await.unwrap().unwrap();
    assert_eq!(observed.get(), far);
    assert_eq!(orphans.sweep().await, vec![orphan], "the unordered one goes, the ordered one stays");
    assert!(net.dir.join(format!("{ordered}.batch")).exists());

    let mut rootless = altcanton_sync::relay::track(tokio_stream::iter(vec![delivery(1, None)]), orphans.clone());
    rootless.next().await.unwrap().unwrap();
    assert_eq!(orphans.candidates(), 0);
}

/// **A batch on disk at start is a candidate, unless its deadline cannot be read**, in which case
/// it is never deleted; and a delete that fails is tried again at the next sweep.
#[tokio::test]
async fn a_scanned_batch_is_swept_an_unreadable_deadline_is_kept_and_a_failed_delete_retried() {
    let net = Net::new();
    let root = store_fixture(&net, &mut net.serve().await.0).await;
    let torn = Hash([0xCD; 32]);
    std::fs::copy(net.dir.join(format!("{root}.batch")), net.dir.join(format!("{torn}.batch"))).unwrap();
    std::fs::write(net.dir.join(format!("{torn}.until")), [1, 2, 3]).unwrap();
    // A delete that fails: a directory where the batch file should be.
    let stuck = Hash([0xEF; 32]);
    std::fs::create_dir(net.dir.join(format!("{stuck}.batch"))).unwrap();
    std::fs::write(net.dir.join(format!("{stuck}.until")), 5i64.to_le_bytes()).unwrap();

    let observed = altcanton_sync::relay::ObservedRecordTime::default();
    let (_service, orphans) = sweeper(&net, &observed);
    assert_eq!(orphans.scan().await.unwrap(), 3);
    observed.observe(i64::MAX);
    assert_eq!(orphans.sweep().await, vec![root]);
    assert!(net.dir.join(format!("{torn}.batch")).exists(), "an unreadable deadline keeps its batch");
    assert_eq!(orphans.candidates(), 2, "the stuck one stays a candidate");
    std::fs::remove_dir(net.dir.join(format!("{stuck}.batch"))).unwrap();
    std::fs::write(net.dir.join(format!("{stuck}.batch")), b"x").unwrap();
    assert_eq!(orphans.sweep().await, vec![stuck], "tried again, and gone");
}

/// **A batch swept and then stored again is written again**, with a fresh deadline, so the
/// receipt it gets names a batch the relay holds.
#[tokio::test]
async fn a_batch_stored_after_its_sweep_is_written_again() {
    let net = Net::new();
    let observed = altcanton_sync::relay::ObservedRecordTime::default();
    let (service, orphans) = sweeper(&net, &observed);
    let (mut client, _serving) = serve_at(service).await;
    let root = store_fixture(&net, &mut client).await;
    let first = deadline_on_disk(&net, &root).unwrap();
    observed.observe(first + 1);
    assert_eq!(orphans.sweep().await, vec![root]);
    store_fixture(&net, &mut client).await;
    assert!(net.dir.join(format!("{root}.batch")).exists());
    assert!(deadline_on_disk(&net, &root).unwrap() > first + 1, "the new deadline is past the chain's time");
    assert!(orphans.sweep().await.is_empty());
}

/// One relay per batch directory: a second claim is refused while the first is held.
#[test]
fn a_second_relay_cannot_claim_a_held_directory() {
    let net = Net::new();
    let first = altcanton_sync::relay::claim_dir(&net.dir).unwrap();
    let err = altcanton_sync::relay::claim_dir(&net.dir).unwrap_err();
    assert!(err.to_string().contains("another relay holds"), "{err}");
    drop(first);
    altcanton_sync::relay::claim_dir(&net.dir).expect("free again once the first is dropped");
}


// Issue #128, R4: compaction behind the prune point, and the `pruned` answer.

/// A reader's view of `fetched`, as `id` with `key`, for an order of `root` at `sequence`.
fn read_as(net: &Net, id: &str, key: &Keypair, root: Hash, sequence: u64, own_leaves_from: u64,
    fetched: altcanton_proto::relay_proto::FetchResponse)
    -> Result<Vec<Envelope>, altcanton_chain::reader::Refused>
{
    let config = altcanton_chain::reader::ReaderConfig { id: id.into(), keypair: key.insecure_clone(),
        relay_key: net.relay.pubkey(), members: MemberView::fixed(net.keys.clone()), relay_uri: String::new(), relay_tls: None,
        rpc_url: String::new(), poll_interval: std::time::Duration::from_millis(5),
        fetch_timeout: std::time::Duration::from_millis(5), domain: "default".into(), own_leaves_from };
    let order = altcanton_chain::reader::Ordered { sequence, root, submitter: net.bob.pubkey(), nullifiers: vec![],
        release: None, record_time: 0 };
    altcanton_chain::reader::verify_fetched(&config, &order, fetched)
}

fn broadcasts() -> Vec<Envelope> {
    envelopes().into_iter().filter(|e| e.recipients.is_empty()).collect()
}

/// **Behind the prune point and past its deadline, an ordered batch keeps its broadcast leaf
/// alone.** A non-member reads the broadcasts as before; a member is told its own leaf is pruned,
/// and its reader stops with `Pruned` unless the sequence is below `own_leaves_from`.
#[tokio::test]
async fn a_compacted_batch_serves_its_broadcasts_and_tells_a_member_it_is_pruned() {
    let net = Net::new();
    let observed = altcanton_sync::relay::ObservedRecordTime::default();
    let (service, orphans) = sweeper(&net, &observed);
    let (mut client, _serving) = serve_at(service).await;
    let root = store_fixture(&net, &mut client).await;
    let not_after = deadline_on_disk(&net, &root).unwrap();
    orphans.ordered(root, 0, not_after + 1);
    let members = MemberView::fixed(net.keys.clone());
    assert_eq!(orphans.compact(1, members).await, vec![root]);
    assert!(!net.dir.join(format!("{root}.batch")).exists());
    assert!(net.dir.join(format!("{root}.compact")).exists());
    assert_eq!(orphans.whole(), 0);

    let stranger = Keypair::new();
    let fetched = client.fetch(fetch_request(&stranger, &root, "p9")).await.unwrap().into_inner();
    assert!(!fetched.pruned && fetched.own.is_none());
    assert_eq!(read_as(&net, "p9", &stranger, root, 0, 0, fetched).unwrap(), broadcasts());

    let fetched = client.fetch(fetch_request(&net.alice, &root, "p1")).await.unwrap().into_inner();
    assert!(fetched.pruned && fetched.own.is_none());
    assert_eq!(read_as(&net, "p1", &net.alice, root, 0, 0, fetched.clone()),
        Err(altcanton_chain::reader::Refused::Pruned));
    assert_eq!(read_as(&net, "p1", &net.alice, root, 0, 1, fetched).unwrap(), broadcasts(),
        "below own_leaves_from the broadcasts are enough");

    // A member's key is still checked: a wrong signature is refused, not told it is pruned.
    let err = client.fetch(fetch_request(&net.bob, &root, "p1")).await.unwrap_err();
    assert_eq!(err.code(), Code::Unauthenticated);
}

/// **A batch is compacted only once every sequence naming it is behind the point, and the chain
/// is past its deadline.** At the point itself it stays whole.
#[tokio::test]
async fn a_batch_at_the_prune_point_or_before_its_deadline_stays_whole() {
    let net = Net::new();
    let observed = altcanton_sync::relay::ObservedRecordTime::default();
    let (service, orphans) = sweeper(&net, &observed);
    let (mut client, _serving) = serve_at(service).await;
    let root = store_fixture(&net, &mut client).await;
    let not_after = deadline_on_disk(&net, &root).unwrap();
    let members = MemberView::fixed(net.keys.clone());
    // Named at 2 and again at 5, at a record time not yet past the deadline.
    orphans.ordered(root, 2, not_after - 10);
    orphans.ordered(root, 5, not_after);
    assert!(orphans.compact(6, members.clone()).await.is_empty(), "the deadline is not passed");
    observed.observe(not_after + 1);
    assert!(orphans.compact(5, members.clone()).await.is_empty(), "sequence 5 names it");
    assert!(net.dir.join(format!("{root}.batch")).exists());
    assert_eq!(orphans.compact(6, members).await, vec![root]);
}

/// **A root stored again after it was compacted is whole again** (§4.4 item 4): the store
/// rewrites the batch and a member reads its own leaf. The tracker forgot the root at compaction,
/// so the whole copy is an orphan candidate, and the sweep past its new deadline deletes it and
/// its deadline while the compacted form stays.
#[tokio::test]
async fn a_batch_stored_again_after_compaction_is_whole_again() {
    let net = Net::new();
    let observed = altcanton_sync::relay::ObservedRecordTime::default();
    let (service, orphans) = sweeper(&net, &observed);
    let (mut client, _serving) = serve_at(service).await;
    let root = store_fixture(&net, &mut client).await;
    let not_after = deadline_on_disk(&net, &root).unwrap();
    let members = MemberView::fixed(net.keys.clone());
    orphans.ordered(root, 0, not_after + 1);
    assert_eq!(orphans.compact(1, members.clone()).await, vec![root]);
    assert_eq!(deadline_on_disk(&net, &root), None, "a compacted root's deadline goes with its batch");

    store_fixture(&net, &mut client).await;
    assert!(net.dir.join(format!("{root}.batch")).exists());
    assert_eq!((orphans.whole(), orphans.candidates()), (0, 1));
    let fetched = client.fetch(fetch_request(&net.alice, &root, "p1")).await.unwrap().into_inner();
    assert!(!fetched.pruned && fetched.own.is_some());

    let raised = deadline_on_disk(&net, &root).unwrap();
    assert!(orphans.sweep().await.is_empty(), "the new receipt's deadline is ahead");
    observed.observe(raised + 1);
    assert_eq!(orphans.sweep().await, vec![root]);
    assert!(!net.dir.join(format!("{root}.batch")).exists());
    assert!(net.dir.join(format!("{root}.compact")).exists());
    let fetched = client.fetch(fetch_request(&net.alice, &root, "p1")).await.unwrap().into_inner();
    assert!(fetched.pruned);
}

/// **A root whose whole and compacted files are both gone is not taken as compacted**: the
/// relay keeps it whole in its tracker and says so, rather than answer `NotFound` for ever.
#[tokio::test]
async fn a_batch_missing_from_disk_is_not_taken_as_compacted() {
    let net = Net::new();
    let observed = altcanton_sync::relay::ObservedRecordTime::default();
    let (service, orphans) = sweeper(&net, &observed);
    let (mut client, _serving) = serve_at(service).await;
    let root = store_fixture(&net, &mut client).await;
    let not_after = deadline_on_disk(&net, &root).unwrap();
    orphans.ordered(root, 0, not_after + 1);
    std::fs::remove_file(net.dir.join(format!("{root}.batch"))).unwrap();
    assert!(orphans.compact(1, MemberView::fixed(net.keys.clone())).await.is_empty());
    assert_eq!(orphans.whole(), 1);
}

/// **A restarted relay serves a compacted batch, and does not take it for an orphan.** Its scan
/// reads `.batch` files only.
#[tokio::test]
async fn a_restarted_relay_serves_a_compacted_batch_and_never_sweeps_it() {
    let net = Net::new();
    let observed = altcanton_sync::relay::ObservedRecordTime::default();
    let (service, orphans) = sweeper(&net, &observed);
    let (mut client, serving) = serve_at(service).await;
    let root = store_fixture(&net, &mut client).await;
    let not_after = deadline_on_disk(&net, &root).unwrap();
    orphans.ordered(root, 0, not_after + 1);
    orphans.compact(1, MemberView::fixed(net.keys.clone())).await;
    serving.abort();

    let observed = altcanton_sync::relay::ObservedRecordTime::default();
    let (service, orphans) = sweeper(&net, &observed);
    assert_eq!(orphans.scan().await.unwrap(), 0);
    let (mut client, _serving) = serve_at(service).await;
    observed.observe(i64::MAX);
    assert!(orphans.sweep().await.is_empty());
    let fetched = client.fetch(fetch_request(&net.alice, &root, "p1")).await.unwrap().into_inner();
    assert!(fetched.pruned);
}

/// **A compacted file that no longer proves its broadcast leaf is the relay's own fault**, not a
/// pruned batch.
#[tokio::test]
async fn a_damaged_compacted_batch_is_not_served() {
    use altcanton_proto::relay_proto::CompactedBatch;
    use prost::Message;
    let net = Net::new();
    let observed = altcanton_sync::relay::ObservedRecordTime::default();
    let (service, orphans) = sweeper(&net, &observed);
    let (mut client, _serving) = serve_at(service).await;
    let root = store_fixture(&net, &mut client).await;
    let not_after = deadline_on_disk(&net, &root).unwrap();
    orphans.ordered(root, 0, not_after + 1);
    orphans.compact(1, MemberView::fixed(net.keys.clone())).await;
    let path = net.dir.join(format!("{root}.compact"));
    let mut compact = CompactedBatch::decode(std::fs::read(&path).unwrap().as_slice()).unwrap();
    compact.broadcast.as_mut().unwrap().envelopes[0].payload.push(b'!');
    std::fs::write(&path, compact.encode_to_vec()).unwrap();
    let err = client.fetch(fetch_request(&net.alice, &root, "p1")).await.unwrap_err();
    assert_eq!(err.code(), Code::Internal, "{err}");
}
