//! Issue #317, A1: `--relay-ca` reaches the relay client. A chain node built from the flags dials
//! an `https://` relay over TLS, checked by the CA it names, and is refused without the CA.

use altcanton_auth::tls::{ClientCertificates, ServerTls};
use altcanton_chain::config::ChainOptions;
use altcanton_proto::relay_proto::relay_server::{Relay, RelayServer};
use altcanton_proto::relay_proto::{AcknowledgeRequest, AcknowledgeResponse, FetchRequest, FetchResponse,
    StoreRequest, StoreResponse};
use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair};
use tonic::{Code, Request, Response, Status};

struct Stub;

#[tonic::async_trait]
impl Relay for Stub {
    async fn store(&self, _: Request<StoreRequest>) -> Result<Response<StoreResponse>, Status> {
        Err(Status::unimplemented("reached"))
    }
    async fn fetch(&self, _: Request<FetchRequest>) -> Result<Response<FetchResponse>, Status> {
        Err(Status::unimplemented("reached"))
    }
    async fn acknowledge(&self, _: Request<AcknowledgeRequest>) -> Result<Response<AcknowledgeResponse>, Status> {
        Err(Status::unimplemented("reached"))
    }
}

fn flags(extra: &[String]) -> ChainOptions {
    let mut o = ChainOptions::default();
    let mut it = extra.iter().cloned();
    while let Some(f) = it.next() {
        assert!(o.parse_arg(&f, &mut it).unwrap(), "{f}");
    }
    o
}

#[tokio::test]
async fn relay_ca_dials_an_https_relay_over_tls() {
    let dir = std::env::temp_dir().join(format!("altcanton-relay-tls-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut ca = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca = CertifiedIssuer::self_signed(ca, KeyPair::generate().unwrap()).unwrap();
    std::fs::write(dir.join("ca.pem"), ca.pem()).unwrap();
    let key = KeyPair::generate().unwrap();
    let cert = CertificateParams::new(vec!["localhost".to_string()]).unwrap().signed_by(&key, &ca).unwrap();
    std::fs::write(dir.join("cert.pem"), cert.pem()).unwrap();
    std::fs::write(dir.join("key.pem"), key.serialize_pem()).unwrap();
    let keypair = dir.join("node.json");
    solana_keypair::write_keypair_file(&solana_keypair::Keypair::new(), &keypair).unwrap();

    let tls = ServerTls::load(&dir.join("cert.pem"), &dir.join("key.pem"), None, ClientCertificates::Required)
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let router = tonic::transport::Server::builder().add_service(RelayServer::new(Stub));
    tokio::spawn(altcanton_auth::tls::serve(router, listener, Some(tls), "relay".into()));

    let p = |n: &str| dir.join(n).to_str().unwrap().to_string();
    let base: Vec<String> = ["--ordering", "solana", "--rpc-url", "http://127.0.0.1:9",
        "--relay-key", "11111111111111111111111111111111", "--keypair", &p("node.json")]
        .iter().map(|s| s.to_string()).collect();
    let https = format!("https://localhost:{port}");

    let mut args = base.clone();
    args.extend(["--relay".to_string(), https.clone(), "--relay-ca".to_string(), p("ca.pem")]);
    let chain = flags(&args).resolve().unwrap().unwrap();
    let status = chain.relay_client().unwrap().acknowledge(AcknowledgeRequest::default()).await.unwrap_err();
    assert_eq!((status.code(), status.message()), (Code::Unimplemented, "reached"));

    // Without the CA, an https relay is refused at startup, naming the flag.
    let mut args = base.clone();
    args.extend(["--relay".to_string(), https]);
    let e = flags(&args).resolve().unwrap_err();
    assert!(e.starts_with("--relay ") && e.contains("needs a CA certificate"), "{e}");
    // And a plaintext client of the same port never reaches the relay.
    let mut args = base;
    args.extend(["--relay".to_string(), format!("http://127.0.0.1:{port}")]);
    let chain = flags(&args).resolve().unwrap().unwrap();
    let status = chain.relay_client().unwrap().acknowledge(AcknowledgeRequest::default()).await.unwrap_err();
    assert_ne!(status.message(), "reached");
    let _ = std::fs::remove_dir_all(&dir);
}
