//! Issue #315 at the process boundary: the participant binary serves its party management on
//! `--admin-listen`, and `altcanton-parties` allocates and lists through it. The synchronizer is
//! a real sequencer behind the real gRPC service in this process; the store is a `surreal`
//! server. Needs the `surreal` program and the WASM fixtures; run with `-- --test-threads=1`.

use altcanton_model::topology::{Mapping, Op, TopologyTransaction};
use altcanton_model::{DomainId, PartyId};
use altcanton_proto::topology::encode_topology_transaction_bytes;
use altcanton_proto::{Envelope, SequencerAuthenticationServer, SequencerServer};
use altcanton_store::testing::TestServer;
use altcanton_sync::topology::TopologyKey;
use altcanton_sync::{MemberAuth, MemberAuthMode, MemberAuthService, SequencerHandle, SequencerService, SharedTopology};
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

/// A running participant binary, its admin and ledger addresses, and what it needs kept alive.
struct Node {
    _child: Killed,
    _server: TestServer,
    handle: SequencerHandle,
    dir: std::path::PathBuf,
    p1_key: altcanton_validation::signature::SigningKey,
    admin_url: String,
    listen: String,
}

/// `p1` with `extra` on its command line; returns once its admin address answers `id`, with
/// `ready_args` (a token, under `--auth`) on that call.
async fn start(tag: &str, extra: &[String], ready_args: &[String]) -> Node {
    let server = TestServer::start().await;
    let store = server.database("p1").await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let sync_addr = listener.local_addr().unwrap();
    let handle = SequencerHandle::spawn_on(DomainId::default_domain(), "mediator", 64);
    // Issue #387: the sequencer authenticates its members, against a topology folded from its own
    // stream as the synchronizer's mediator folds it. The binary subscribes before `admit`
    // orders its member transaction, so it connects as a candidate, the onboarding path.
    let topology = SharedTopology::new(altcanton_model::Topology::genesis());
    let mut inbox = handle.subscribe("mediator".into()).await;
    let folding = topology.clone();
    tokio::spawn(async move {
        let key = TopologyKey { domain: DomainId::default_domain(), key: topology_public() };
        while let Some(m) = inbox.recv().await {
            folding.fold_message("synchronizer", Some(&key), &m);
        }
    });
    let auth = MemberAuth::new(MemberAuthMode::On, DomainId::default_domain(), "mediator", topology,
        altcanton_sync::member_auth::Limits::default());
    tokio::spawn(tonic::transport::Server::builder()
        .add_service(SequencerServer::new(SequencerService::with_member_auth(handle.clone(), auth.clone())))
        .add_service(SequencerAuthenticationServer::new(MemberAuthService::new(auth)))
        .serve_with_incoming(TcpListenerStream::new(listener)));

    let dir = std::env::temp_dir().join(format!("altcanton-admin-binary-{tag}-{}", std::process::id()));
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
    let child = Killed(Command::new(env!("CARGO_BIN_EXE_altcanton-participant"))
        .args(["--id", "p1", "--synchronizer", &format!("http://{sync_addr}"), "--topology-key", &topology,
            "--store-uri", &store.url, "--store-ns", &store.namespace, "--store-db", &store.database,
            "--store-user", &store.username, "--store-pass", &store.password,
            "--signing-keypair", keypair.to_str().unwrap(),
            "--component", &format!("counter={}", altcanton_execution::testing::fixture_path("counter")),
            "--listen", &listen, "--admin-listen", &admin, "--log-file", dir.join("p1.log").to_str().unwrap()])
        .args(extra)
        .stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().expect("the participant binary runs"));

    // The admin address answers once the node has subscribed, so what is ordered next reaches it.
    let mut ready = false;
    for _ in 0..600 {
        let mut args = vec!["id".to_string(), admin_url.clone()];
        args.extend_from_slice(ready_args);
        let out = parties(&args.iter().map(String::as_str).collect::<Vec<_>>());
        if out.status.success() {
            assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "p1");
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(ready, "the admin address never answered");
    Node { _child: child, _server: server, handle, dir, p1_key, admin_url, listen }
}

/// The domain admits p1, as `just topology ... add member` would: the topology key signs it.
async fn admit(n: &Node) {
    let member = TopologyTransaction { op: Op::Replace, serial: 1,
        mapping: Mapping::Member { id: "p1".into(), key: Some(public_key(&n.p1_key)) } };
    let mut signed = sign(&topology_key(), &DomainId::default_domain(), member.clone());
    signed.co_signatures.push(co_sign(&n.p1_key, &DomainId::default_domain(), &member));
    altcanton_chain::Orderer::submit(&n.handle, "synchronizer".into(),
        vec![Envelope::broadcast(encode_topology_transaction_bytes(&signed))]).await.unwrap();
}

async fn parties_async(args: Vec<String>) -> std::process::Output {
    tokio::task::spawn_blocking(move || parties(&args.iter().map(String::as_str).collect::<Vec<_>>())).await.unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn the_binary_allocates_a_party_on_its_admin_address() {
    let n = start("open", &[], &[]).await;
    let (admin_url, listen) = (n.admin_url.clone(), n.listen.clone());
    // R13: the ledger address serves no admin call.
    let out = tokio::task::spawn_blocking(move || parties(&["id", &format!("http://{listen}")])).await.unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("Unimplemented"), "{}", String::from_utf8_lossy(&out.stderr));

    admit(&n).await;

    let out = tokio::task::spawn_blocking({ let url = admin_url.clone();
        move || parties(&["allocate", &url, "alice"]) }).await.unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let alice = PartyId::with_fingerprint("alice", &public_key(&n.p1_key));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), alice.0);

    let out = tokio::task::spawn_blocking({ let url = admin_url.clone();
        move || parties(&["list", &url]) }).await.unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), format!("{}\tlocal\tdefault", alice.0));

    let out = tokio::task::spawn_blocking(move || parties(&["allocate", &admin_url, "alice"])).await.unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("AlreadyExists"), "{}", String::from_utf8_lossy(&out.stderr));
}

/// Issue #415 at the process boundary: under `--auth`, the admin address verifies tokens, and
/// `altcanton-parties --token-file` carries one. No token is `Unauthenticated`; a user without
/// `ParticipantAdmin` is `PermissionDenied`; `participant_admin`, which the binary creates at
/// startup, allocates. The package service beside it, and the pruning service on `--listen`, are
/// checked the same way.
#[tokio::test(flavor = "multi_thread")]
async fn under_auth_the_admin_address_needs_an_admin_token() {
    use altcanton_auth::jwt::{now_secs, participant_audience, Verifier};
    use altcanton_auth::layer::Bearer;
    use altcanton_proto::user_management::{self as um, user_management_service_client::UserManagementServiceClient};
    const SECRET: &[u8] = b"a test secret for #415";
    let dir = std::env::temp_dir().join(format!("altcanton-admin-binary-secret-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let secret = dir.join("secret");
    std::fs::write(&secret, SECRET).unwrap();
    let token_file = |user: &str| {
        let path = dir.join(format!("{user}.jwt"));
        std::fs::write(&path, Verifier::hmac_token_for_tests(SECRET, user, &participant_audience("p1"),
            Some(now_secs() + 3600))).unwrap();
        path.to_str().unwrap().to_string()
    };
    let admin_token = token_file("participant_admin");
    let n = start("auth", &["--auth".into(), format!("unsafe-hmac256={}", secret.display())],
        &["--token-file".into(), admin_token.clone()]).await;
    admit(&n).await;

    // A user holding no ParticipantAdmin, created through the user service on --listen.
    let bearer = Bearer::from_file(std::path::Path::new(&admin_token)).unwrap();
    let mut users = UserManagementServiceClient::connect(format!("http://{}", n.listen)).await.unwrap();
    users.create_user(Bearer::request(Some(&bearer), um::CreateUserRequest {
        user: Some(um::User { id: "operator".into(), primary_party: String::new(), is_deactivated: false }),
        rights: vec![um::Right { kind: Some(um::right::Kind::CanReadAsAnyParty(um::right::CanReadAsAnyParty {})) }],
    })).await.unwrap();
    let operator = token_file("operator");

    // The binary's pruning service on --listen needs the same right.
    {
        use altcanton_proto::pruning::{pruning_service_client::PruningServiceClient, GetNoWaitCommitmentsFromRequest};
        let mut pruning = PruningServiceClient::connect(format!("http://{}", n.listen)).await.unwrap();
        let get = || GetNoWaitCommitmentsFromRequest { synchronizer_ids: vec![], participant_uids: vec![] };
        let op = Bearer::from_file(std::path::Path::new(&operator)).unwrap();
        let e = pruning.get_no_wait_commitments_from(get()).await.unwrap_err();
        assert_eq!(e.code(), tonic::Code::Unauthenticated, "{e}");
        let e = pruning.get_no_wait_commitments_from(Bearer::request(Some(&op), get())).await.unwrap_err();
        assert_eq!(e.code(), tonic::Code::PermissionDenied, "{e}");
        pruning.get_no_wait_commitments_from(Bearer::request(Some(&bearer), get())).await
            .expect("the admin reads the no-wait list");
    }

    let url = n.admin_url.clone();
    // #315 P3's package service, on the same address, takes the same rule.
    for (args, want) in [(vec![], Some("Unauthenticated")), (vec!["--token-file", operator.as_str()], Some("PermissionDenied")),
        (vec!["--token-file", admin_token.as_str()], None)]
    {
        let mut line = vec!["list".to_string(), url.clone()];
        line.extend(args.iter().map(|a| a.to_string()));
        let out = tokio::task::spawn_blocking(move || Command::new(env!("CARGO_BIN_EXE_altcanton-packages"))
            .args(&line).output().expect("altcanton-packages runs")).await.unwrap();
        let err = String::from_utf8_lossy(&out.stderr).to_string();
        match want {
            Some(w) => assert!(!out.status.success() && err.contains(w), "{w}: {err}"),
            None => assert!(out.status.success(), "the admin lists packages: {err}"),
        }
    }
    for (args, want) in [
        (vec![], "Unauthenticated"),
        (vec!["--token-file".to_string(), operator.clone()], "PermissionDenied"),
    ] {
        for verb in [vec!["id", &url], vec!["list", &url], vec!["get", &url, "alice"], vec!["allocate", &url, "alice"]] {
            let mut line: Vec<String> = verb.iter().map(|s| s.to_string()).collect();
            line.extend(args.clone());
            let out = parties_async(line.clone()).await;
            assert!(!out.status.success(), "{line:?}");
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(err.contains(want), "{line:?}: {err}");
        }
    }

    let out = parties_async(vec!["allocate".into(), url.clone(), "alice".into(), "--token-file".into(), admin_token.clone()]).await;
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let alice = PartyId::with_fingerprint("alice", &public_key(&n.p1_key));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), alice.0);
    let out = parties_async(vec!["list".into(), url, "--token-file".into(), admin_token]).await;
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), format!("{}\tlocal\tdefault", alice.0));
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&n.dir);
}
