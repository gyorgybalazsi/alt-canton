//! Issue #315 at the process boundary: the participant binary serves its party management on
//! `--admin-listen`, and `altcanton-parties` allocates and lists through it. The synchronizer is
//! a real sequencer behind the real gRPC service in this process; the store is a `surreal`
//! server. Needs the `surreal` program and the WASM fixtures; run with `-- --test-threads=1`.

use altcanton_model::topology::{Mapping, Op, TopologyTransaction};
use altcanton_model::{DomainId, PartyId};
use altcanton_proto::topology::encode_topology_transaction_bytes;
use altcanton_proto::{Envelope, SequencerServer};
use altcanton_store::testing::TestServer;
use altcanton_sync::{SequencerHandle, SequencerService};
use altcanton_validation::signature::public_key;
use altcanton_validation::testing::{topology_key, topology_public};
use altcanton_validation::topology::{co_sign, sign};
use std::process::{Command, Stdio};
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;

/// Kills the child when the test ends, however it ends.
struct Killed(std::process::Child);
impl Drop for Killed {
    fn drop(&mut self) { let _ = self.0.kill(); let _ = self.0.wait(); }
}

fn parties(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_altcanton-parties")).args(args).output().expect("altcanton-parties runs")
}

#[tokio::test(flavor = "multi_thread")]
async fn the_binary_allocates_a_party_on_its_admin_address() {
    let server = TestServer::start().await;
    let store = server.database("p1").await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let sync_addr = listener.local_addr().unwrap();
    let handle = SequencerHandle::spawn_on(DomainId::default_domain(), "mediator", 64);
    tokio::spawn(tonic::transport::Server::builder()
        .add_service(SequencerServer::new(SequencerService::new(handle.clone())))
        .serve_with_incoming(TcpListenerStream::new(listener)));

    let dir = std::env::temp_dir().join(format!("altcanton-admin-binary-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let keypair = dir.join("p1.json");
    let p1_pair = solana_keypair::Keypair::new();
    let p1_key = altcanton_validation::signature::SigningKey::from_bytes(p1_pair.secret_bytes());
    solana_keypair::write_keypair_file(&p1_pair, &keypair)
        .unwrap();
    let admin_port = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
    let admin = format!("127.0.0.1:{admin_port}");
    let admin_url = format!("http://{admin}");
    let listen_port = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
    let listen = format!("127.0.0.1:{listen_port}");
    let topology = match topology_public().as_ed25519() {
        Some(k) => solana_address::Address::new_from_array(k).to_string(),
        None => unreachable!("the test topology key is Ed25519"),
    };
    let _child = Killed(Command::new(env!("CARGO_BIN_EXE_altcanton-participant"))
        .args(["--id", "p1", "--synchronizer", &format!("http://{sync_addr}"), "--topology-key", &topology,
            "--store-uri", &store.url, "--store-ns", &store.namespace, "--store-db", &store.database,
            "--store-user", &store.username, "--store-pass", &store.password,
            "--signing-keypair", keypair.to_str().unwrap(),
            "--component", &format!("counter={}", altcanton_execution::testing::fixture_path("counter")),
            "--listen", &listen, "--admin-listen", &admin, "--log-file", dir.join("p1.log").to_str().unwrap()])
        .stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().expect("the participant binary runs"));

    // The admin address answers once the node has subscribed, so what is ordered next reaches it.
    let mut ready = false;
    for _ in 0..600 {
        let out = parties(&["id", &admin_url]);
        if out.status.success() {
            assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "p1");
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(ready, "the admin address never answered");
    // R13: the ledger address serves no admin call.
    let out = tokio::task::spawn_blocking(move || parties(&["id", &format!("http://{listen}")])).await.unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("Unimplemented"), "{}", String::from_utf8_lossy(&out.stderr));

    // The domain admits p1, as `just topology ... add member` would: the topology key signs it.
    let member = TopologyTransaction { op: Op::Replace, serial: 1,
        mapping: Mapping::Member { id: "p1".into(), key: Some(public_key(&p1_key)) } };
    let mut signed = sign(&topology_key(), &DomainId::default_domain(), member.clone());
    signed.co_signatures.push(co_sign(&p1_key, &DomainId::default_domain(), &member));
    altcanton_chain::Orderer::submit(&handle, "synchronizer".into(),
        vec![Envelope::broadcast(encode_topology_transaction_bytes(&signed))]).await.unwrap();

    let out = tokio::task::spawn_blocking({ let url = admin_url.clone();
        move || parties(&["allocate", &url, "alice"]) }).await.unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let alice = PartyId::with_fingerprint("alice", &public_key(&p1_key));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), alice.0);

    let out = tokio::task::spawn_blocking({ let url = admin_url.clone();
        move || parties(&["list", &url]) }).await.unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), format!("{}\tlocal\tdefault", alice.0));

    let out = tokio::task::spawn_blocking(move || parties(&["allocate", &admin_url, "alice"])).await.unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("AlreadyExists"), "{}", String::from_utf8_lossy(&out.stderr));
}
