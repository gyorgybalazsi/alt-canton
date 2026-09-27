//! Piece 3's admin call (T6), over a real gRPC service: it fills the serial, refuses what the
//! fold would refuse before ordering anything, and answers once the mediator has folded its
//! transaction.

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
async fn start() -> Domain {
    let handle = SequencerHandle::spawn(1024);
    let signer = Arc::new(Keypair::new());
    let state = SharedTopology::new(Topology::genesis(false));
    let cfg = MediatorConfig {
        mediator: "mediator".into(),
        parties: state.clone(),
        deadline_offset: 20,
        deadline_backstop_ms: 30_000,
        topology_key: Some(TopologyKey { domain: DomainId::default_domain(), key: signer.pubkey().to_bytes() }),
    };
    let inbox = handle.subscribe("mediator".into()).await;
    tokio::spawn(mediator::run(handle.clone(), cfg, inbox));
    let admin = TopologyAdminService { orderer: handle.clone(), sender: "synchronizer".into(), signer: signer.clone(),
        domain: DomainId::default_domain(), state: state.clone() };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(Server::builder().add_service(TopologyAdminServer::new(admin))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    Domain { url: format!("http://{addr}"), handle, state, signer }
}

fn member(id: &str) -> Mapping { Mapping::Member { id: id.into(), key: None } }

fn hosting(party: &str, participant: &str) -> Mapping {
    Mapping::Hosting { party: PartyId(party.into()), participant: participant.into() }
}

fn status(e: Box<dyn std::error::Error + Send + Sync>) -> tonic::Status {
    *e.downcast::<tonic::Status>().expect("the admin call answers with a status")
}

/// **The answer comes after the fold**, so a caller that reads the state straight after sees its
/// own transaction, from the sequence after the one it took (T2).
#[tokio::test]
async fn the_admin_call_orders_and_answers_once_folded() {
    let d = start().await;
    assert_eq!(order_remote(&d.url, Op::Replace, &member("p1")).await.unwrap(), (0, 1));
    let (seq, serial) = order_remote(&d.url, Op::Replace, &hosting("alice", "p1")).await.unwrap();
    assert_eq!((seq, serial), (1, 1), "each mapping has a serial of its own");
    let state = d.state.read();
    assert_eq!(state.topology.hosts(&PartyId("alice".into()), seq), None);
    assert_eq!(state.topology.hosts(&PartyId("alice".into()), seq + 1), Some("p1"));
}

/// **A dry run refuses before ordering**, so an operator's mistake costs no sequence and the
/// answer names the rule. Three rules, one per call; the sequence after all three is still 1.
#[tokio::test]
async fn the_admin_call_refuses_what_the_fold_would_refuse_without_ordering_it() {
    let d = start().await;
    order_remote(&d.url, Op::Replace, &member("p1")).await.unwrap();
    order_remote(&d.url, Op::Replace, &hosting("alice", "p1")).await.unwrap();

    let e = status(order_remote(&d.url, Op::Replace, &hosting("bob", "p9")).await.unwrap_err());
    assert_eq!(e.code(), tonic::Code::FailedPrecondition, "{e}");
    assert!(e.message().contains("p9"), "{e}");
    let e = status(order_remote(&d.url, Op::Remove, &member("p1")).await.unwrap_err());
    assert_eq!(e.code(), tonic::Code::FailedPrecondition, "{e}");
    assert!(e.message().contains("alice"), "{e}");
    order_remote(&d.url, Op::Replace, &member("p2")).await.unwrap();
    let e = status(order_remote(&d.url, Op::Replace, &hosting("alice", "p2")).await.unwrap_err());
    assert_eq!(e.code(), tonic::Code::FailedPrecondition, "{e}");

    assert_eq!(d.state.read().seen, Some(2), "three refusals ordered nothing");
}

/// **The mediator folds only what the topology key signed, and only from a broadcast** (T11).
/// Both arrive through the sequencer as any member's batch would, and each moves `seen` and
/// nothing else.
#[tokio::test]
async fn the_mediator_folds_nothing_another_key_signed_or_that_was_addressed() {
    let d = start().await;
    order_remote(&d.url, Op::Replace, &member("p1")).await.unwrap();
    let tx = TopologyTransaction { op: Op::Replace, serial: 1, mapping: hosting("alice", "p1") };
    let sign = |key: &Keypair| encode_topology_transaction_bytes(&SignedTopologyTransaction {
        signature: key.sign_message(&signing_hash(&DomainId::default_domain(), &tx).0).into(),
        tx: tx.clone() });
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
    assert_eq!(state.topology.hosts(&PartyId("alice".into()), u64::MAX), None);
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
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let mut sync = std::process::Command::new(env!("CARGO_BIN_EXE_altcanton-sync"))
        .args(["--listen", &format!("127.0.0.1:{port}"), "--topology-keypair", keypair.to_str().unwrap()])
        .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null())
        .spawn().unwrap();
    let url = format!("http://127.0.0.1:{port}");
    let client = |args: &[&str]| std::process::Command::new(env!("CARGO_BIN_EXE_altcanton-topology"))
        .arg(&url).args(args).output().unwrap();

    // The synchronizer may still be binding; the first call is retried until it answers.
    let mut first = client(&["add", "member", "p1"]);
    for _ in 0..100 {
        if first.status.success() { break; }
        std::thread::sleep(std::time::Duration::from_millis(100));
        first = client(&["add", "member", "p1"]);
    }
    let refused = client(&["add", "hosting", "alice", "p9"]);
    let hosted = client(&["add", "hosting", "alice", "p1"]);
    sync.kill().unwrap();
    let _ = sync.wait();

    assert!(first.status.success(), "{}", String::from_utf8_lossy(&first.stderr));
    assert_eq!(String::from_utf8_lossy(&first.stdout), "replace member p1: sequence 0, serial 1\n");
    assert!(!refused.status.success(), "p9 is no member");
    assert!(String::from_utf8_lossy(&refused.stderr).contains("p9"),
        "{}", String::from_utf8_lossy(&refused.stderr));
    assert_eq!(String::from_utf8_lossy(&hosted.stdout), "replace alice on p1: sequence 1, serial 1\n");
}
