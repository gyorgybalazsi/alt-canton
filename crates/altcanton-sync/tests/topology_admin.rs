//! Piece 3's admin call (T6), over a real gRPC service: it fills the serial, refuses what the
//! fold would refuse before ordering anything, and answers once the mediator has folded its
//! transaction. Piece 5 adds consent: each member co-signs its admission and every hosting on it.

use altcanton_model::topology::{Mapping, Op, TopologyTransaction};
use altcanton_model::{DomainId, PartyId, Topology};
use altcanton_proto::topology::encode_topology_transaction_bytes;
use altcanton_proto::topology_proto::topology_admin_server::TopologyAdminServer;
use altcanton_proto::Envelope;
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::topology::order_remote;
use altcanton_sync::{mediator, SequencerHandle, SharedTopology, TopologyAdminService, TopologyKey};
use altcanton_validation::topology::{signing_hash, SignedTopologyTransaction};
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::Server;

struct Domain {
    url: String,
    handle: SequencerHandle,
    state: SharedTopology,
    signer: Arc<Keypair>,
}

/// A sequencer, its mediator folding topology under a fresh key, and the admin call beside them.
async fn start() -> Domain { start_holding(&[]).await }

/// `start`, with the synchronizer holding `next` as keys its topology key may rotate to
/// (#306, A4a).
async fn start_holding(next: &[&Keypair]) -> Domain {
    let handle = SequencerHandle::spawn(1024);
    let signer = Arc::new(Keypair::new());
    let signers = altcanton_sync::TopologySigners::new(
        altcanton_validation::topology::SigningKey::from_bytes(signer.secret_bytes()),
        next.iter().map(|k| altcanton_validation::topology::SigningKey::from_bytes(k.secret_bytes())));
    let state = SharedTopology::new(Topology::genesis());
    let cfg = MediatorConfig {
        mediator: "mediator".into(),
        parties: state.clone(),
        confirmation_timeout_ms: 30_000,
        deadline_backstop_ms: 30_000,
        topology_key: Some(TopologyKey { domain: DomainId::default_domain(), key: altcanton_model::PublicKey::ed25519(signer.pubkey().to_bytes()) }),
        domain: DomainId::default_domain(),
        signers: signers.clone(),
        limits: altcanton_sync::MediatorLimits::default(),
    };
    let inbox = handle.subscribe("mediator".into()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));
    let admin = TopologyAdminService { orderer: handle.clone(), sender: "synchronizer".into(), signers,
        domain: DomainId::default_domain(), state: state.clone() };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(Server::builder().add_service(TopologyAdminServer::new(admin))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    Domain { url: format!("http://{addr}"), handle, state, signer }
}

/// A participant's own key, the same for the same id.
fn own(id: &str) -> Keypair {
    let mut seed = [7u8; 32];
    seed[..id.len()].copy_from_slice(id.as_bytes());
    Keypair::new_from_array(seed)
}

fn member(id: &str) -> Mapping { Mapping::Member { id: id.into(), key: Some(altcanton_model::PublicKey::ed25519(own(id).pubkey().to_bytes())) } }

/// `name::fingerprint` (K12), created by `creator`'s own key.
fn party(name: &str, creator: &str) -> PartyId { PartyId::with_fingerprint(name, &altcanton_model::PublicKey::ed25519(own(creator).pubkey().to_bytes())) }

/// A local party created on the participant that hosts it.
fn hosting(name: &str, participant: &str) -> Mapping {
    Mapping::single_host(party(name, participant), participant)
}

fn status(e: Box<dyn std::error::Error + Send + Sync>) -> tonic::Status {
    *e.downcast::<tonic::Status>().expect("the admin call answers with a status")
}

/// **The answer comes after the fold**, so a caller that reads the state straight after sees its
/// own transaction, from the sequence after the one it took (T2).
#[tokio::test]
async fn the_admin_call_orders_and_answers_once_folded() {
    let d = start().await;
    assert_eq!(order_remote(&d.url, None, None, Op::Replace, &member("p1"), &[&own("p1")]).await.unwrap(), (0, 1));
    let (seq, serial) = order_remote(&d.url, None, None, Op::Replace, &hosting("alice", "p1"), &[&own("p1")]).await.unwrap();
    assert_eq!((seq, serial), (1, 1), "each mapping has a serial of its own");
    let state = d.state.read();
    assert_eq!(state.topology.hosts(&party("alice", "p1"), seq), None);
    assert_eq!(state.topology.hosts(&party("alice", "p1"), seq + 1), Some("p1"));
}

/// **A dry run refuses before ordering**, so an operator's mistake costs no sequence and the
/// answer names the rule. Four rules, one per call, consent among them; the sequence after all
/// four is still 2.
#[tokio::test]
async fn the_admin_call_refuses_what_the_fold_would_refuse_without_ordering_it() {
    let d = start().await;
    order_remote(&d.url, None, None, Op::Replace, &member("p1"), &[&own("p1")]).await.unwrap();
    order_remote(&d.url, None, None, Op::Replace, &hosting("alice", "p1"), &[&own("p1")]).await.unwrap();

    let e = status(order_remote(&d.url, None, None, Op::Replace, &hosting("bob", "p9"), &[&own("p9")]).await.unwrap_err());
    assert_eq!(e.code(), tonic::Code::FailedPrecondition, "{e}");
    assert!(e.message().contains("p9"), "{e}");
    let e = status(order_remote(&d.url, None, None, Op::Remove, &member("p1"), &[]).await.unwrap_err());
    assert_eq!(e.code(), tonic::Code::FailedPrecondition, "{e}");
    assert!(e.message().contains("alice"), "{e}");
    let e = status(order_remote(&d.url, None, None, Op::Replace, &hosting("bob", "p1"), &[]).await.unwrap_err());
    assert_eq!(e.code(), tonic::Code::FailedPrecondition, "{e}");
    assert!(e.message().contains("did not co-sign"), "{e}");
    order_remote(&d.url, None, None, Op::Replace, &member("p2"), &[&own("p2")]).await.unwrap();
    // Alice, created on p1, moving to p2 (T5, and H6 since piece 6).
    let moved = Mapping::single_host(party("alice", "p1"), "p2");
    // Piece 6, H7: the owner, p1, and the added host, p2, both consent, so only the fold refuses it.
    let e = status(order_remote(&d.url, None, None, Op::Replace, &moved, &[&own("p1"), &own("p2")]).await.unwrap_err());
    assert_eq!(e.code(), tonic::Code::FailedPrecondition, "{e}");
    assert!(e.message().contains("cannot gain host p2"), "{e}");

    assert_eq!(d.state.read().seen, Some(2), "four refusals ordered nothing");
}

/// #306 A4a: the admin call refuses a rotation to a key the synchronizer does not hold,
/// before ordering it, because it could not sign with that key afterwards. With the key held,
/// the rotation folds, and the next transaction goes out under the new key and folds too.
#[tokio::test]
async fn the_topology_key_rotates_to_a_key_the_synchronizer_holds() {
    let next = own("topology-2");
    let rotation = Mapping::DomainKey { key: altcanton_model::PublicKey::ed25519(next.pubkey().to_bytes()) };
    let d = start().await;
    let e = status(order_remote(&d.url, None, None, Op::Replace, &rotation, &[]).await.unwrap_err());
    assert_eq!(e.code(), tonic::Code::FailedPrecondition, "{e}");
    assert!(e.message().contains("does not hold"), "{e}");
    assert_eq!(d.state.read().seen, None, "nothing was ordered");

    let d = start_holding(&[&next]).await;
    let genesis = altcanton_model::PublicKey::ed25519(d.signer.pubkey().to_bytes());
    let rotated = altcanton_model::PublicKey::ed25519(next.pubkey().to_bytes());
    // The synchronizer co-signs with the new key itself.
    assert_eq!(order_remote(&d.url, None, None, Op::Replace, &rotation, &[]).await.unwrap(), (0, 1));
    assert_eq!(d.state.read().topology.topology_key(&genesis, 1), rotated);
    // Signed by the rotated key, which the mediator checks from sequence 1.
    assert_eq!(order_remote(&d.url, None, None, Op::Replace, &member("p1"), &[&own("p1")]).await.unwrap(), (1, 1));
    assert!(d.state.read().topology.members(2).contains_key("p1"));
    // A topology key is never removed.
    let e = status(order_remote(&d.url, None, None, Op::Remove, &rotation, &[]).await.unwrap_err());
    assert_eq!(e.code(), tonic::Code::FailedPrecondition, "{e}");
    assert!(e.message().contains("never removed"), "{e}");
}

/// **A co-signer signs the serial**, so an order whose serial is not the next one is refused
/// before anything is ordered, rather than ordered and refused by the fold.
#[tokio::test]
async fn an_order_with_a_stale_serial_is_refused() {
    use altcanton_proto::topology::{co_signatures_to_wire, member_to_wire, op_to_wire};
    use altcanton_proto::topology_proto::{order_topology_request, topology_admin_client::TopologyAdminClient,
        OrderTopologyRequest};
    let d = start().await;
    let mut client = TopologyAdminClient::connect(d.url.clone()).await.unwrap();
    let tx = TopologyTransaction { op: Op::Replace, serial: 2, mapping: member("p1") };
    let hash = signing_hash(&DomainId::default_domain(), &tx);
    let co = [altcanton_validation::signature::sign(&altcanton_validation::topology::SigningKey::from_bytes(own("p1").secret_bytes()), &hash)];
    let key = Some(altcanton_model::PublicKey::ed25519(own("p1").pubkey().to_bytes()));
    let e = client.order(OrderTopologyRequest { op: op_to_wire(Op::Replace),
        mapping: Some(order_topology_request::Mapping::Member(member_to_wire("p1", &key))),
        co_signatures: co_signatures_to_wire(&co), serial: 2 }).await.unwrap_err();
    assert_eq!(e.code(), tonic::Code::FailedPrecondition, "{e}");
    assert!(e.message().contains("next one on this mapping is 1"), "{e}");
    assert_eq!(d.state.read().seen, None, "nothing was ordered");
}

/// **The mediator folds only what the topology key signed, and only from a broadcast** (T11).
/// Both arrive through the sequencer as any member's batch would, and each moves `seen` and
/// nothing else.
#[tokio::test]
async fn the_mediator_folds_nothing_another_key_signed_or_that_was_addressed() {
    let d = start().await;
    order_remote(&d.url, None, None, Op::Replace, &member("p1"), &[&own("p1")]).await.unwrap();
    let tx = TopologyTransaction { op: Op::Replace, serial: 1, mapping: hosting("alice", "p1") };
    let hash = signing_hash(&DomainId::default_domain(), &tx);
    // p1's consent is present and right either way, so only the topology signature differs.
    let sign = |key: &Keypair| encode_topology_transaction_bytes(&SignedTopologyTransaction {
        signature: Some(altcanton_validation::signature::sign(&altcanton_validation::topology::SigningKey::from_bytes(key.secret_bytes()), &hash)), tx: tx.clone(),
        co_signatures: vec![altcanton_validation::signature::sign(&altcanton_validation::topology::SigningKey::from_bytes(own("p1").secret_bytes()), &hash)] });
    // Otherwise valid: the right serial, a member that exists. Only the signer is wrong.
    d.handle.submit("p1".into(), vec![Envelope::broadcast(sign(&Keypair::new()))]).await.unwrap();
    // The topology key's own signature, addressed to the mediator alone.
    d.handle.submit("p1".into(), vec![Envelope::to(vec!["mediator".into()], sign(&d.signer))])
        .await.unwrap();
    for _ in 0..500 {
        if d.state.read().seen == Some(2) { break; }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let state = d.state.read();
    assert_eq!(state.seen, Some(2));
    assert_eq!(state.topology.hosts(&party("alice", "p1"), u64::MAX), None);
}

/// **The binaries, end to end** (T6): `altcanton-sync --topology-keypair` serves the admin call,
/// and `altcanton-topology` orders through it. The synchronizer starts with an empty topology,
/// so the hosting succeeds only after the member it names.
#[tokio::test]
async fn the_admin_client_orders_through_the_synchronizer_binary() {
    let dir = std::env::temp_dir().join(format!("altcanton-topology-admin-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let keypair = dir.join("topology.json");
    solana_keypair::write_keypair_file(&Keypair::new(), &keypair).unwrap();
    // Piece 5: p1's own key, which signs its consent to its admission and to alice's hosting.
    let p1_file = dir.join("p1.json");
    solana_keypair::write_keypair_file(&own("p1"), &p1_file).unwrap();
    let p1_file = p1_file.to_str().unwrap();
    let p1_key = own("p1").pubkey().to_string();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut sync = std::process::Command::new(env!("CARGO_BIN_EXE_altcanton-sync"))
        .args(["--listen", &format!("127.0.0.1:{port}"), "--topology-keypair", keypair.to_str().unwrap()])
        // Its log beside its keypair, not in this crate's folder.
        .args(["--log-file", keypair.with_file_name("sync.log").to_str().unwrap()])
        .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
        .spawn().unwrap();
    let url = format!("http://127.0.0.1:{port}");
    let client = |args: &[&str]| std::process::Command::new(env!("CARGO_BIN_EXE_altcanton-topology"))
        .arg(&url).args(args).output().unwrap();

    // The synchronizer may still be binding; the first call is retried until it answers.
    let admit = ["add", "member", "p1", &p1_key, "--sign", p1_file];
    let mut first = client(&admit);
    for _ in 0..100 {
        if first.status.success() { break; }
        std::thread::sleep(std::time::Duration::from_millis(100));
        first = client(&admit);
    }
    let refused = client(&["add", "hosting", "alice", "p9", "--sign", p1_file]);
    let unsigned = client(&["add", "hosting", "alice", "p1"]);
    let hosted = client(&["add", "hosting", "alice", "p1", "--sign", p1_file]);
    sync.kill().unwrap();
    let _ = sync.wait();

    assert!(first.status.success(), "{}", String::from_utf8_lossy(&first.stderr));
    assert_eq!(String::from_utf8_lossy(&first.stdout), "replace member p1 (keyed): sequence 0, serial 1\n");
    assert!(!refused.status.success(), "p9 is no member");
    assert!(String::from_utf8_lossy(&refused.stderr).contains("p9"),
        "{}", String::from_utf8_lossy(&refused.stderr));
    assert!(String::from_utf8_lossy(&unsigned.stderr).contains("did not co-sign"),
        "{}", String::from_utf8_lossy(&unsigned.stderr));
    // K12: the client completes a plain name with the fingerprint of the key that creates it.
    assert_eq!(String::from_utf8_lossy(&hosted.stdout),
        format!("replace {} on p1: sequence 1, serial 1\n", party("alice", "p1").0));
}

/// U3: the admin call answers the builds a participant vets for a module, which `vet` checks a
/// new build against: active vettings of that participant and module only.
#[tokio::test]
async fn the_admin_call_answers_a_participants_lineage_of_a_module() {
    use altcanton_model::schema::Version;
    use altcanton_model::{PackageId, SourceId};
    let d = start().await;
    for p in ["p1", "p2"] {
        order_remote(&d.url, None, None, Op::Replace, &member(p), &[&own(p)]).await.unwrap();
    }
    let vet = |participant: &str, module: &str, n: u8, version: &str| Mapping::VettedPackage {
        participant: participant.into(), module: module.into(), package: PackageId([n; 32]),
        version: Version::parse(version).unwrap(), source: SourceId([9; 32]) };
    for (p, m, n, v) in [("p1", "counter", 1, "1.0.0"), ("p1", "counter", 2, "1.1.0"), ("p1", "token", 3, "1.0.0"),
        ("p2", "counter", 4, "2.0.0")] {
        order_remote(&d.url, None, None, Op::Replace, &vet(p, m, n, v), &[&own(p)]).await.unwrap();
    }
    let lineage = |participant: &'static str| {
        let url = d.url.clone();
        async move {
            let mut l = altcanton_sync::topology::lineage_remote(&url, None, None, participant, "counter").await.unwrap();
            l.sort();
            l
        }
    };
    let v = |s| Version::parse(s).unwrap();
    assert_eq!(lineage("p1").await, vec![(PackageId([1; 32]), v("1.0.0")), (PackageId([2; 32]), v("1.1.0"))]);
    assert_eq!(lineage("p2").await, vec![(PackageId([4; 32]), v("2.0.0"))]);
    order_remote(&d.url, None, None, Op::Remove, &vet("p1", "counter", 1, "1.0.0"), &[&own("p1")]).await.unwrap();
    assert_eq!(lineage("p1").await, vec![(PackageId([2; 32]), v("1.1.0"))]);
    assert_eq!(lineage("p3").await, vec![]);
}

/// **#315 R1: the admin call signs only the domain's own mappings.** A member it orders carries
/// the topology key's signature; a hosting carries only its owner's co-signature, and folds.
#[tokio::test]
async fn the_admin_call_orders_an_owners_mapping_without_the_topology_key() {
    let d = start().await;
    let mut watch = d.handle.subscribe("observer".into()).await;
    order_remote(&d.url, None, None, Op::Replace, &member("p1"), &[&own("p1")]).await.unwrap();
    order_remote(&d.url, None, None, Op::Replace, &hosting("alice", "p1"), &[&own("p1")]).await.unwrap();
    let mut signed = Vec::new();
    for _ in 0..2 {
        let m = watch.recv().await.unwrap();
        signed.push(altcanton_proto::topology::decode_topology_transaction_bytes(&m.envelopes[0].payload).unwrap());
    }
    assert!(matches!(signed[0].tx.mapping, Mapping::Member { .. }) && signed[0].signature.is_some());
    assert!(matches!(signed[1].tx.mapping, Mapping::Hosting { .. }) && signed[1].signature.is_none());
    assert_eq!(signed[1].co_signatures.len(), 1);
    assert!(d.state.read().topology.hosts(&party("alice", "p1"), u64::MAX).is_some());
}
