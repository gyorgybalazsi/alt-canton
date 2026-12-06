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
        assert!(receipt.verify(net.relay.pubkey().as_ref(), &relay::receipt_message(&root, &submitter.pubkey())),
            "the receipt must be the relay's signature over root and this submitter");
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
    let names: Vec<_> = std::fs::read_dir(&net.dir).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(names.len(), 1, "no temporary file may remain: {names:?}");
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
    assert_eq!(names.len(), 1, "one batch file and no temporary file: {names:?}");
    let fetched = client.clone().fetch(fetch_request(&net.alice, &root, "p1")).await.unwrap().into_inner();
    batch::verify(&root, &net.keys.members(), "p1", &relay::leaf_from_wire(fetched.own.unwrap()).unwrap()).unwrap();
}

/// Issue #128's orphans. A second batch of the fixture's envelopes under other salts, so it has
/// another root.
fn other_salts() -> Vec<Salt> { (0..4).map(|i| [i as u8 + 40; 32]).collect() }

async fn store_other(net: &Net, client: &mut RelayClient<Channel>) -> Hash {
    let root = root_of(net, &envelopes(), &other_salts());
    client.store(store_request(&net.bob, &net.bob, &root, envelopes(), &other_salts())).await.unwrap();
    root
}

/// Now, in the chain's unit: microseconds since the epoch.
fn now_micros() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_micros() as i64
}

const MINUTE: i64 = 60_000_000;

fn on_disk(net: &Net, root: &Hash) -> bool { net.dir.join(format!("{root}.batch")).exists() }

/// A root no batch has, which moves the chain time the way an order of someone else's batch does.
fn elsewhere() -> Hash { Hash([0xee; 32]) }

#[tokio::test]
async fn a_batch_no_order_names_is_deleted_once_the_chain_time_passes_it() {
    let net = Net::new();
    let svc = RelayService::new(net.relay.clone(), MemberView::fixed(net.keys.clone()), net.dir.clone())
        .with_orphan_after(std::time::Duration::from_secs(60));
    let orphans = svc.orphans();
    let (mut client, _serving) = serve_at(svc).await;
    let orphan = store_fixture(&net, &mut client).await;
    let ordered = store_other(&net, &mut client).await;
    assert_eq!(orphans.pending(), 2);

    orphans.ordered(ordered, now_micros());
    assert!(orphans.sweep().await.is_empty(), "the chain is not a minute past either store yet");
    assert_eq!(orphans.pending(), 1, "an ordered batch is no longer tracked");

    orphans.ordered(elsewhere(), now_micros() + 2 * MINUTE);
    assert_eq!(orphans.sweep().await, vec![orphan]);
    assert!(!on_disk(&net, &orphan), "the orphan's file is gone");
    assert!(on_disk(&net, &ordered), "the ordered batch's file stays");
    let fetched = client.fetch(fetch_request(&net.alice, &ordered, "p1")).await.unwrap().into_inner();
    batch::verify(&ordered, &net.keys.members(), "p1", &relay::leaf_from_wire(fetched.own.unwrap()).unwrap())
        .unwrap();
    assert_eq!(orphans.pending(), 0);
}

#[tokio::test]
async fn a_relay_whose_reader_delivered_nothing_deletes_nothing() {
    let net = Net::new();
    let svc = RelayService::new(net.relay.clone(), MemberView::fixed(net.keys.clone()), net.dir.clone())
        .with_orphan_after(std::time::Duration::ZERO);
    let orphans = svc.orphans();
    let (mut client, _serving) = serve_at(svc).await;
    let root = store_fixture(&net, &mut client).await;
    assert!(orphans.sweep().await.is_empty(), "no chain time, so no batch can be an orphan");
    assert!(on_disk(&net, &root));
}

/// **A repeated store of an ordered batch must not make it a candidate again**, or a member that
/// replays its own old store request could get a batch others still fetch deleted.
#[tokio::test]
async fn a_repeated_store_of_an_ordered_batch_does_not_make_it_an_orphan() {
    let net = Net::new();
    let svc = RelayService::new(net.relay.clone(), MemberView::fixed(net.keys.clone()), net.dir.clone())
        .with_orphan_after(std::time::Duration::from_secs(60));
    let orphans = svc.orphans();
    let (mut client, _serving) = serve_at(svc).await;
    let root = store_fixture(&net, &mut client).await;
    orphans.ordered(root, now_micros());
    store_fixture(&net, &mut client).await;
    orphans.ordered(elsewhere(), now_micros() + 2 * MINUTE);
    assert!(orphans.sweep().await.is_empty());
    assert!(on_disk(&net, &root));
}

/// A restarted relay remembers nothing but its directory, so every batch there is a candidate
/// until the synchronizer's reader, which starts from genesis, names it again.
#[tokio::test]
async fn a_restarted_relay_tracks_its_stored_batches_until_the_chain_names_them() {
    let net = Net::new();
    let (mut first, serving) = net.serve().await;
    let orphan = store_fixture(&net, &mut first).await;
    let ordered = store_other(&net, &mut first).await;
    serving.abort();
    let _ = serving.await;
    // A leftover temporary file is no batch, and the scan must not take it for one.
    std::fs::write(net.dir.join(format!("{orphan}.1.2.tmp")), b"partial").unwrap();

    let svc = RelayService::new(net.relay.clone(), MemberView::fixed(net.keys.clone()), net.dir.clone())
        .with_orphan_after(std::time::Duration::from_secs(60));
    let orphans = svc.orphans();
    assert_eq!(orphans.pending(), 2, "both batches on disk, and not the temporary file");
    orphans.ordered(ordered, now_micros());
    orphans.ordered(elsewhere(), now_micros() + 2 * MINUTE);
    assert_eq!(orphans.sweep().await, vec![orphan]);
    assert!(!on_disk(&net, &orphan));
    assert!(on_disk(&net, &ordered));
}
