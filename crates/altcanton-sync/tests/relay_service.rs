//! The relay service over a real gRPC connection, with no chain. A submitter's store and a
//! member's fetch are built by hand here, so every refusal can be aimed at one field.
//!
//! **Every fixture value differs from what a dropped field decodes to.** The salts are distinct and
//! non-zero, one envelope has two recipients, and the broadcasts-before counts are not all zero.

use altcanton_chain::relay::{self, MemberKeys};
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
use std::sync::Arc;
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
        serve_at(RelayService::new(self.relay.clone(), self.keys.clone(), self.dir.clone())).await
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
    let (mut client, _serving) = serve_at(RelayService::new(net.relay.clone(), net.keys.clone(), missing)).await;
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

#[tokio::test]
async fn a_fetch_for_a_non_member_or_the_broadcast_key_is_refused() {
    let net = Net::new();
    let (mut client, _serving) = net.serve().await;
    let root = store_fixture(&net, &mut client).await;
    for member in ["p9", BROADCAST] {
        let err = client.fetch(fetch_request(&net.alice, &root, member)).await.unwrap_err();
        assert_eq!(err.code(), Code::PermissionDenied, "{member:?}: {err}");
    }
}

#[tokio::test]
async fn a_fetch_for_a_root_never_stored_is_not_found() {
    let net = Net::new();
    let (mut client, _serving) = net.serve().await;
    let err = client.fetch(fetch_request(&net.alice, &Hash([5; 32]), "p1")).await.unwrap_err();
    assert_eq!(err.code(), Code::NotFound, "{err}");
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

#[tokio::test]
async fn a_batch_stored_under_another_member_map_is_the_relays_fault() {
    let net = Net::new();
    let (mut client, _serving) = net.serve().await;
    let root = store_fixture(&net, &mut client).await;
    // The same directory under a map with a fourth member: the stored salts no longer fit.
    let keys = MemberKeys::new([("p1", net.alice.pubkey()), ("p2", net.bob.pubkey()),
        ("mediator", net.mediator.pubkey()), ("p3", Keypair::new().pubkey())]).unwrap();
    let (mut grown, _grown) = serve_at(RelayService::new(net.relay.clone(), keys, net.dir.clone())).await;
    let err = grown.fetch(fetch_request(&net.alice, &root, "p1")).await.unwrap_err();
    assert_eq!(err.code(), Code::Internal, "{err}");
    assert!(err.message().contains("no longer forms a batch"), "{err}");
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
