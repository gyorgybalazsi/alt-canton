//! TLS on a real listener (issue #317's design, section 8): a plaintext client against a TLS
//! listener fails, a client without a certificate fails under `--tls-client-ca`, and so does one
//! with a certificate from another CA. Certificates come from `rcgen` at test time, so no key is
//! committed.
//!
//! Two stub services stand in for the real ones: a call that reaches either is answered
//! `UNIMPLEMENTED` with the message `reached`, so a test tells a refused connection from a
//! served call by that answer alone.

use altcanton_auth::tls::{self, AdminGate, ClientCertificates, ClientTls, ServerTls};
use altcanton_proto::relay_proto::relay_client::RelayClient;
use altcanton_proto::relay_proto::relay_server::{Relay, RelayServer};
use altcanton_proto::relay_proto::{AcknowledgeRequest, AcknowledgeResponse, FetchRequest, FetchResponse,
    StoreRequest, StoreResponse};
use altcanton_proto::topology_proto::topology_admin_client::TopologyAdminClient;
use altcanton_proto::topology_proto::topology_admin_server::{TopologyAdmin, TopologyAdminServer};
use altcanton_proto::topology_proto::{LineageRequest, LineageResponse, OrderTopologyRequest,
    OrderTopologyResponse, PrepareTopologyRequest, PrepareTopologyResponse};
use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use tonic::transport::Server;
use tonic::{Code, Request, Response, Status};

fn reached<T>() -> Result<Response<T>, Status> {
    Err(Status::unimplemented("reached"))
}

struct Stub;

#[tonic::async_trait]
impl TopologyAdmin for Stub {
    async fn prepare(&self, _: Request<PrepareTopologyRequest>) -> Result<Response<PrepareTopologyResponse>, Status> { reached() }
    async fn order(&self, _: Request<OrderTopologyRequest>) -> Result<Response<OrderTopologyResponse>, Status> { reached() }
    async fn lineage(&self, _: Request<LineageRequest>) -> Result<Response<LineageResponse>, Status> { reached() }
}

#[tonic::async_trait]
impl Relay for Stub {
    async fn store(&self, _: Request<StoreRequest>) -> Result<Response<StoreResponse>, Status> { reached() }
    async fn fetch(&self, _: Request<FetchRequest>) -> Result<Response<FetchResponse>, Status> { reached() }
    async fn acknowledge(&self, _: Request<AcknowledgeRequest>) -> Result<Response<AcknowledgeResponse>, Status> { reached() }
}

/// A CA, a server certificate for `localhost` and 127.0.0.1, and a client certificate, all PEM
/// files in a directory of their own.
struct Pki {
    dir: PathBuf,
}

static NEXT: AtomicUsize = AtomicUsize::new(0);

impl Pki {
    fn new() -> Pki {
        let dir = std::env::temp_dir().join(format!("altcanton-auth-tls-{}-{}",
            std::process::id(), NEXT.fetch_add(1, Ordering::SeqCst)));
        std::fs::create_dir_all(&dir).unwrap();
        let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let ca = CertifiedIssuer::self_signed(ca_params, KeyPair::generate().unwrap()).unwrap();
        std::fs::write(dir.join("ca.pem"), ca.pem()).unwrap();
        for (name, sans) in [("server", vec!["localhost".to_string(), "127.0.0.1".to_string()]),
                             ("client", vec!["client".to_string()])] {
            let key = KeyPair::generate().unwrap();
            let cert = CertificateParams::new(sans).unwrap().signed_by(&key, &ca).unwrap();
            std::fs::write(dir.join(format!("{name}.pem")), cert.pem()).unwrap();
            std::fs::write(dir.join(format!("{name}.key")), key.serialize_pem()).unwrap();
        }
        Pki { dir }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn server(&self, client_ca: Option<&Path>, mode: ClientCertificates) -> ServerTls {
        ServerTls::load(&self.path("server.pem"), &self.path("server.key"), client_ca, mode).unwrap()
    }

    /// A client trusting this CA, with this PKI's client certificate or none.
    fn client(&self, with_cert: bool) -> ClientTls {
        let (c, k) = (self.path("client.pem"), self.path("client.key"));
        ClientTls::load(&self.path("ca.pem"), with_cert.then_some((c.as_path(), k.as_path()))).unwrap()
    }

    /// A client trusting this CA but presenting `other`'s client certificate.
    fn client_with_foreign_cert(&self, other: &Pki) -> ClientTls {
        let (c, k) = (other.path("client.pem"), other.path("client.key"));
        ClientTls::load(&self.path("ca.pem"), Some((c.as_path(), k.as_path()))).unwrap()
    }
}

impl Drop for Pki {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Serve both stubs on a fresh port, the admin one behind the gate, and return the port.
async fn serve(tls: Option<ServerTls>) -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let gate = AdminGate::for_listener(tls.as_ref());
    let router = Server::builder()
        .add_service(RelayServer::new(Stub))
        .add_service(TopologyAdminServer::with_interceptor(Stub, gate));
    tokio::spawn(tls::serve(router, listener, tls, "test".into()));
    port
}

/// What one call on each service answers: `Ok(code)` once a call got a gRPC answer, `Err` when
/// the connection itself failed.
async fn call(url: &str, tls: Option<&ClientTls>) -> (Result<Code, String>, Result<Code, String>) {
    let channel = match tls::endpoint(url, tls).unwrap().connect().await {
        Ok(c) => c,
        Err(e) => return (Err(format!("{e:?}")), Err(format!("{e:?}"))),
    };
    let relay = RelayClient::new(channel.clone()).acknowledge(AcknowledgeRequest::default()).await
        .map(|_| ());
    let admin = TopologyAdminClient::new(channel).lineage(LineageRequest::default()).await.map(|_| ());
    let code = |r: Result<(), Status>| -> Result<Code, String> {
        match r {
            Ok(()) => Ok(Code::Ok),
            // A transport failure surfaces as a status too; `reached` tells them apart.
            Err(s) if s.code() == Code::Unimplemented && s.message() != "reached" => Err(s.to_string()),
            Err(s) if s.code() == Code::Unavailable || s.code() == Code::Unknown => Err(s.to_string()),
            Err(s) => Ok(s.code()),
        }
    };
    (code(relay), code(admin))
}

const SERVED: Result<Code, String> = Ok(Code::Unimplemented);

#[tokio::test]
async fn plaintext_stays_the_default() {
    let port = serve(None).await;
    let (relay, admin) = call(&format!("http://127.0.0.1:{port}"), None).await;
    assert_eq!((relay, admin), (SERVED, SERVED));
}

#[tokio::test]
async fn a_tls_listener_serves_a_client_that_trusts_its_ca() {
    let pki = Pki::new();
    let port = serve(Some(pki.server(None, ClientCertificates::Required))).await;
    let (relay, admin) = call(&format!("https://localhost:{port}"), Some(&pki.client(false))).await;
    assert_eq!((relay, admin), (SERVED, SERVED));
    // An IP address works too: the server certificate names 127.0.0.1.
    let (relay, _) = call(&format!("https://127.0.0.1:{port}"), Some(&pki.client(false))).await;
    assert_eq!(relay, SERVED);
}

#[tokio::test]
async fn a_plaintext_client_cannot_reach_a_tls_listener() {
    let pki = Pki::new();
    let port = serve(Some(pki.server(None, ClientCertificates::Required))).await;
    let (relay, admin) = call(&format!("http://127.0.0.1:{port}"), None).await;
    assert!(relay.is_err() && admin.is_err(), "{relay:?} {admin:?}");
}

#[tokio::test]
async fn a_client_that_trusts_another_ca_refuses_the_server() {
    let (pki, other) = (Pki::new(), Pki::new());
    let port = serve(Some(pki.server(None, ClientCertificates::Required))).await;
    let (relay, admin) = call(&format!("https://localhost:{port}"), Some(&other.client(false))).await;
    assert!(relay.is_err() && admin.is_err(), "{relay:?} {admin:?}");
}

#[tokio::test]
async fn a_required_client_ca_refuses_a_client_without_a_certificate() {
    let pki = Pki::new();
    let port = serve(Some(pki.server(Some(&pki.path("ca.pem")), ClientCertificates::Required))).await;
    let url = format!("https://localhost:{port}");
    let (relay, admin) = call(&url, Some(&pki.client(false))).await;
    assert!(relay.is_err() && admin.is_err(), "{relay:?} {admin:?}");
    assert_eq!(call(&url, Some(&pki.client(true))).await, (SERVED, SERVED));
}

#[tokio::test]
async fn a_required_client_ca_refuses_a_certificate_from_another_ca() {
    let (pki, other) = (Pki::new(), Pki::new());
    let port = serve(Some(pki.server(Some(&pki.path("ca.pem")), ClientCertificates::Required))).await;
    let (relay, admin) = call(&format!("https://localhost:{port}"), Some(&pki.client_with_foreign_cert(&other))).await;
    assert!(relay.is_err() && admin.is_err(), "{relay:?} {admin:?}");
}

/// The synchronizer's listener: the sequencing side (the relay here) takes no certificate, and
/// the admin service takes only one the CA signed.
#[tokio::test]
async fn an_admin_only_client_ca_gates_the_admin_service_alone() {
    let (pki, other) = (Pki::new(), Pki::new());
    let port = serve(Some(pki.server(Some(&pki.path("ca.pem")), ClientCertificates::AdminOnly))).await;
    let url = format!("https://localhost:{port}");
    assert_eq!(call(&url, Some(&pki.client(false))).await, (SERVED, Ok(Code::Unauthenticated)));
    assert_eq!(call(&url, Some(&pki.client(true))).await, (SERVED, SERVED));
    // A certificate from another CA fails the handshake, so not even the relay is reached.
    let (relay, admin) = call(&url, Some(&pki.client_with_foreign_cert(&other))).await;
    assert!(relay.is_err() && admin.is_err(), "{relay:?} {admin:?}");
}

/// Without a client CA the gate is open, so a TLS listener alone changes nothing for the admin.
#[tokio::test]
async fn without_a_client_ca_the_admin_service_needs_no_certificate() {
    let pki = Pki::new();
    let port = serve(Some(pki.server(None, ClientCertificates::AdminOnly))).await;
    assert_eq!(call(&format!("https://localhost:{port}"), Some(&pki.client(false))).await, (SERVED, SERVED));
}

/// D1's departure: the server accepts TLS 1.3 only. A client that offers 1.2 alone is refused at
/// the handshake.
#[tokio::test]
async fn a_tls_1_2_client_is_refused() {
    use rustls::pki_types::{pem::PemObject, CertificateDer, ServerName};
    let pki = Pki::new();
    let port = serve(Some(pki.server(None, ClientCertificates::Required))).await;
    let mut roots = rustls::RootCertStore::empty();
    for c in CertificateDer::pem_file_iter(pki.path("ca.pem")).unwrap() {
        roots.add(c.unwrap()).unwrap();
    }
    let connect = |versions: &'static [&'static rustls::SupportedProtocolVersion]| {
        let config = rustls::ClientConfig::builder_with_provider(
            std::sync::Arc::new(rustls::crypto::aws_lc_rs::default_provider()))
            .with_protocol_versions(versions).unwrap()
            .with_root_certificates(roots.clone())
            .with_no_client_auth();
        async move {
            let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
            tokio_rustls::TlsConnector::from(std::sync::Arc::new(config))
                .connect(ServerName::try_from("localhost").unwrap(), tcp).await
        }
    };
    static TLS12: &[&rustls::SupportedProtocolVersion] = &[&rustls::version::TLS12];
    static TLS13: &[&rustls::SupportedProtocolVersion] = &[&rustls::version::TLS13];
    assert!(connect(TLS12).await.is_err());
    // The control: the same client at 1.3 completes its handshake.
    assert!(connect(TLS13).await.is_ok());
}

/// The handshake loop: silent sockets, more than any cap a first version had, do not keep a real
/// client out, because each handshake runs on its own task and nothing gates `accept`.
#[tokio::test]
async fn silent_sockets_do_not_keep_a_real_client_out() {
    let pki = Pki::new();
    let port = serve(Some(pki.server(None, ClientCertificates::Required))).await;
    let mut silent = Vec::new();
    // Above the 256 a first version capped at, and no more: each costs two descriptors here.
    for _ in 0..260 {
        silent.push(tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap());
    }
    let served = tokio::time::timeout(std::time::Duration::from_secs(5),
        call(&format!("https://localhost:{port}"), Some(&pki.client(false)))).await;
    assert_eq!(served.expect("a real client waited behind silent sockets"), (SERVED, SERVED));
    drop(silent);
}

/// The handshake bound: a socket that says nothing is closed once it passes.
#[tokio::test]
async fn a_silent_socket_is_closed_at_the_handshake_timeout() {
    use tokio::io::AsyncReadExt;
    let pki = Pki::new();
    let tls = pki.server(None, ClientCertificates::Required)
        .with_handshake_timeout(std::time::Duration::from_millis(200));
    let port = serve(Some(tls)).await;
    let mut silent = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let mut buf = [0u8; 16];
    let read = tokio::time::timeout(std::time::Duration::from_secs(3), silent.read(&mut buf)).await;
    // Closed: an end of stream, or a reset, but within the bound rather than never.
    assert!(matches!(read, Ok(Ok(0)) | Ok(Err(_))), "{read:?}");
}

/// A bad file fails at load and names itself.
#[test]
fn a_bad_file_fails_at_load_and_names_itself() {
    let pki = Pki::new();
    let missing = pki.path("missing.pem");
    let e = ServerTls::load(&missing, &pki.path("server.key"), None, ClientCertificates::Required).unwrap_err();
    assert!(e.contains("missing.pem"), "{e}");
    // A key file given as the certificate holds no certificate.
    let e = ServerTls::load(&pki.path("server.key"), &pki.path("server.key"), None, ClientCertificates::Required)
        .unwrap_err();
    assert!(e.contains("no PEM certificate"), "{e}");
    let (cert, not_a_key) = (pki.path("client.pem"), pki.path("ca.pem"));
    let e = ClientTls::load(&pki.path("ca.pem"), Some((&cert, &not_a_key))).unwrap_err();
    assert!(e.contains("no PEM private key"), "{e}");
    // A certificate whose key does not match.
    let e = ServerTls::load(&pki.path("server.pem"), &pki.path("client.key"), None, ClientCertificates::Required)
        .unwrap_err();
    assert!(e.contains("server.pem"), "{e}");
}
