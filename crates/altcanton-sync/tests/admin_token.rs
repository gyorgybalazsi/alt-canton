//! Issue #317's stage A3 (D10): under `--auth`, `TopologyAdmin` admits only an `--admin-user`'s
//! token, while the sequencer on the same port takes none. In process, over real gRPC, and then
//! through the two binaries.

use altcanton_auth::admin::{synchronizer_audience, AdminAuth};
use altcanton_auth::jwt::Verifier;
use altcanton_auth::layer::Bearer;
use altcanton_model::topology::{Mapping, Op};
use altcanton_model::{DomainId, Topology};
use altcanton_proto::{SequencerServer, SubscribeRequest};
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::topology::{admin_service, lineage_remote, order_remote};
use altcanton_sync::{mediator, SequencerHandle, SequencerService, SharedTopology, TopologyAdminService, TopologyKey};
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::Server;

const SECRET: &[u8] = b"a test secret of thirty-two bytes!";

/// A sequencer and its mediator, with `TopologyAdmin` behind `auth`, both on one port, through
/// `admin_service`, the function both ordering paths of the binary serve it with.
async fn start(auth: AdminAuth) -> (String, SharedTopology) {
    let handle = SequencerHandle::spawn(1024);
    let signer = Keypair::new();
    let signers: altcanton_sync::TopologySigners =
        altcanton_validation::topology::SigningKey::from_bytes(signer.secret_bytes()).into();
    let state = SharedTopology::new(Topology::genesis());
    let cfg = MediatorConfig {
        mediator: "mediator".into(),
        parties: state.clone(),
        confirmation_timeout_ms: 30_000,
        deadline_backstop_ms: 30_000,
        topology_key: Some(TopologyKey { domain: DomainId::default_domain(),
            key: altcanton_model::PublicKey::ed25519(signer.pubkey().to_bytes()) }),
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
    tokio::spawn(Server::builder().add_service(SequencerServer::new(SequencerService::new(handle)))
        .add_service(admin_service(admin, None, &auth))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    (format!("http://{addr}"), state)
}

fn own(id: &str) -> Keypair {
    let mut seed = [9u8; 32];
    seed[..id.len()].copy_from_slice(id.as_bytes());
    Keypair::new_from_array(seed)
}

fn member(id: &str) -> Mapping {
    Mapping::Member { id: id.into(), key: Some(altcanton_model::PublicKey::ed25519(own(id).pubkey().to_bytes())) }
}

fn token(user: &str, audience: &str) -> Bearer {
    Bearer::new(&Verifier::hmac_token_for_tests(SECRET, user, audience, None)).unwrap()
}

fn status(e: Box<dyn std::error::Error + Send + Sync>) -> tonic::Status {
    *e.downcast::<tonic::Status>().expect("the admin call answers with a status")
}

#[tokio::test]
async fn only_an_admin_users_token_orders_topology() {
    let aud = synchronizer_audience("default");
    let auth = AdminAuth::users(Arc::new(Verifier::hmac_for_tests(SECRET, &aud)), ["ops".to_string()]);
    let (url, state) = start(auth).await;
    let ops = token("ops", &aud);

    // No token, a token for a user not on the list, and an admin's token minted for a
    // participant's audience: each refused before anything is prepared or ordered.
    let e = status(order_remote(&url, None, None, Op::Replace, &member("p1"), &[&own("p1")]).await.unwrap_err());
    assert_eq!(e.code(), tonic::Code::Unauthenticated, "{e}");
    let e = status(order_remote(&url, None, Some(&token("bob", &aud)), Op::Replace, &member("p1"), &[&own("p1")])
        .await.unwrap_err());
    assert_eq!(e.code(), tonic::Code::PermissionDenied, "{e}");
    assert!(e.message().contains("bob"), "{e}");
    let elsewhere = token("ops", &altcanton_auth::jwt::participant_audience("default"));
    let e = status(order_remote(&url, None, Some(&elsewhere), Op::Replace, &member("p1"), &[&own("p1")])
        .await.unwrap_err());
    assert_eq!(e.code(), tonic::Code::Unauthenticated, "{e}");
    // The read-only call is behind the same check.
    let e = status(lineage_remote(&url, None, None, "p1", "counter").await.unwrap_err());
    assert_eq!(e.code(), tonic::Code::Unauthenticated, "{e}");
    assert_eq!(state.read().seen, None, "nothing was ordered");

    // The admin's token prepares, orders and reads.
    assert_eq!(order_remote(&url, None, Some(&ops), Op::Replace, &member("p1"), &[&own("p1")]).await.unwrap(), (0, 1));
    assert_eq!(lineage_remote(&url, None, Some(&ops), "p1", "counter").await.unwrap(), vec![]);

    // The sequencer on the same port takes no token: members authenticate otherwise (#387).
    let mut client = altcanton_participant::client::connect_with(&url, None).await.unwrap();
    client.subscribe(SubscribeRequest { subscriber: "p1".into() }).await.unwrap();
}

/// `--auth none`, the default, keeps every call open, a token or not.
#[tokio::test]
async fn an_open_admin_service_reads_no_token() {
    let (url, _) = start(AdminAuth::open()).await;
    order_remote(&url, None, None, Op::Replace, &member("p1"), &[&own("p1")]).await.unwrap();
    let junk = Bearer::new("not.a.jwt").unwrap();
    order_remote(&url, None, Some(&junk), Op::Replace, &member("p2"), &[&own("p2")]).await.unwrap();
}

struct Killed(Child);

impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn s(p: &Path) -> &str { p.to_str().unwrap() }

/// The binaries: `altcanton-sync --auth unsafe-hmac256=<file> --admin-user ops`, and
/// `altcanton-topology --token-file`. The audience defaults to the synchronizer's, under its
/// `--domain`.
#[tokio::test]
async fn the_synchronizer_binary_requires_an_admin_token_under_auth() {
    let dir: PathBuf = std::env::temp_dir().join(format!("altcanton-admin-token-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let keypair = dir.join("topology.json");
    solana_keypair::write_keypair_file(&Keypair::new(), &keypair).unwrap();
    let p1 = Keypair::new();
    let p1_file = dir.join("p1.json");
    solana_keypair::write_keypair_file(&p1, &p1_file).unwrap();
    let secret = dir.join("secret");
    std::fs::write(&secret, SECRET).unwrap();
    let aud = synchronizer_audience("east");
    for (name, user, audience) in [("ops", "ops", aud.as_str()), ("bob", "bob", aud.as_str()),
        ("default-domain", "ops", &synchronizer_audience("default"))]
    {
        // The binary bounds a token's lifetime at 24 h by default, so it needs an `exp`.
        let exp = altcanton_auth::jwt::now_secs() + 3600;
        std::fs::write(dir.join(name), Verifier::hmac_token_for_tests(SECRET, user, audience, Some(exp))).unwrap();
    }
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let sync = Killed(Command::new(env!("CARGO_BIN_EXE_altcanton-sync"))
        .args(["--listen", &format!("127.0.0.1:{port}"), "--topology-keypair", s(&keypair), "--domain", "east",
            "--auth", &format!("unsafe-hmac256={}", s(&secret)), "--admin-user", "ops",
            "--log-file", s(&dir.join("sync.log"))])
        .stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().unwrap());
    let url = format!("http://127.0.0.1:{port}");
    let admin = |extra: &[&str]| -> Output {
        Command::new(env!("CARGO_BIN_EXE_altcanton-topology"))
            .arg(&url).args(["add", "member", "p1", &p1.pubkey().to_string(), "--sign", s(&p1_file)])
            .args(extra).output().unwrap()
    };
    let err = |o: &Output| String::from_utf8_lossy(&o.stderr).to_string();

    // The synchronizer may still be binding: wait until a call is answered at all.
    let deadline = Instant::now() + Duration::from_secs(20);
    let without = loop {
        let out = admin(&[]);
        if err(&out).contains("Unauthenticated") || Instant::now() > deadline { break out; }
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(!without.status.success());
    assert!(err(&without).contains("Unauthenticated"), "{}", err(&without));
    let bob = admin(&["--token-file", s(&dir.join("bob"))]);
    assert!(err(&bob).contains("PermissionDenied"), "{}", err(&bob));
    let wrong_domain = admin(&["--token-file", s(&dir.join("default-domain"))]);
    assert!(err(&wrong_domain).contains("Unauthenticated"), "{}", err(&wrong_domain));
    let no_exp = dir.join("no-exp");
    std::fs::write(&no_exp, Verifier::hmac_token_for_tests(SECRET, "ops", &aud, None)).unwrap();
    let no_exp = admin(&["--token-file", s(&no_exp)]);
    assert!(err(&no_exp).contains("no exp"), "{}", err(&no_exp));
    let ordered = admin(&["--token-file", s(&dir.join("ops"))]);
    assert!(ordered.status.success(), "{}", err(&ordered));
    // The admin token gates the admin service alone. The sequencer asks for a member's token
    // instead (issue #387), on by default, so a bare subscription is refused for that reason.
    let mut client = altcanton_participant::client::connect_with(&url, None).await.unwrap();
    let refused = client.subscribe(SubscribeRequest { subscriber: "p1".into() }).await.unwrap_err();
    assert_eq!(refused.code(), tonic::Code::Unauthenticated, "{refused}");
    assert!(refused.message().contains("altcanton-member-token"), "{refused}");
    drop(sync);
    let _ = std::fs::remove_dir_all(&dir);
}
