//! TLS on every gRPC listener and client (issue #317's design, D1, stage A1).
//!
//! **Plaintext stays the default.** A listener given no `--tls-cert` serves plaintext, and a
//! client dials plaintext for an `http://` URL, as every node did before.
//!
//! A listener takes `--tls-cert <pem>` and `--tls-key <pem>`, and optionally
//! `--tls-client-ca <pem>`. What the client CA means depends on the listener
//! ([`ClientCertificates`]): on the participant's it requires a certificate signed by that CA on
//! every connection (Canton's `client-auth` `require`); on the synchronizer's it requires one only
//! for the `TopologyAdmin` service ([`AdminGate`]), because the sequencing service and the relay
//! on the same port take none, as Canton's public sequencer API takes none.
//!
//! **Two departures from Canton, named in the design (D1).** No `optional` client
//! authentication, Canton's default, as a flag: a certificate that is checked only when offered
//! adds nothing a token does not. And the server accepts **TLS 1.3 only**, where Canton's minimum
//! is 1.2 (`TlsServerConfig.defaultMinimumServerProtocol`), because every client is in this
//! repository and none needs 1.2.
//!
//! A client uses TLS for an `https://` URL and needs a CA for it ([`endpoint`]); there are no
//! built-in roots, because every server here presents a certificate its operator issued.

use rustls::server::WebPkiClientVerifier;
use rustls_pki_types::pem::PemObject;
use rustls_pki_types::{CertificateDer, PrivateKeyDer};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;
use tokio_rustls::server::TlsStream;
use tokio_rustls::TlsAcceptor;
use tokio_stream::wrappers::ReceiverStream;
use tonic::transport::server::{Router, TcpIncoming};
use tonic::transport::{Certificate, ClientTlsConfig, Endpoint, Identity};
use tonic::{Request, Status};

/// How long a connection may take to finish its handshake before it is dropped. A client that
/// opens a socket and says nothing would otherwise hold its task and descriptor forever.
pub const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// How many finished handshakes wait for the server to take them.
const READY: usize = 64;

/// The crypto provider, named rather than taken from the process default: `rustls` resolves
/// with both `ring` and `aws-lc-rs` in this workspace, and then has no default to take.
fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::aws_lc_rs::default_provider())
}

/// What a listener's `--tls-client-ca` asks of a client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClientCertificates {
    /// Every connection must present a certificate signed by the CA. The participant's listener.
    Required,
    /// A certificate a client offers must be signed by the CA, and only the admin service
    /// requires one ([`AdminGate`]). The synchronizer's listener, whose sequencing service and
    /// relay take none (D1).
    AdminOnly,
}

/// A listener's TLS, loaded and checked. Cheap to clone.
#[derive(Clone)]
pub struct ServerTls {
    acceptor: TlsAcceptor,
    /// [`HANDSHAKE_TIMEOUT`] unless a test shortens it.
    handshake_timeout: Duration,
    /// True when a client CA was given under [`ClientCertificates::AdminOnly`].
    admin_requires_certificate: bool,
}

impl std::fmt::Debug for ServerTls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ServerTls")
            .field("admin_requires_certificate", &self.admin_requires_certificate)
            .finish_non_exhaustive()
    }
}

fn read_certificates(path: &Path) -> Result<Vec<CertificateDer<'static>>, String> {
    let certs = CertificateDer::pem_file_iter(path)
        .map_err(|e| format!("{}: {e}", path.display()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if certs.is_empty() {
        return Err(format!("{}: no PEM certificate in the file", path.display()));
    }
    Ok(certs)
}

fn read_key(path: &Path) -> Result<PrivateKeyDer<'static>, String> {
    PrivateKeyDer::from_pem_file(path).map_err(|e| format!("{}: no PEM private key: {e}", path.display()))
}

impl ServerTls {
    /// Read the certificate chain, its key and the optional client CA, and build the listener's
    /// configuration. **Every file is read here**, so a node with a bad one fails at startup,
    /// naming it, rather than at its first connection.
    pub fn load(cert: &Path, key: &Path, client_ca: Option<&Path>, mode: ClientCertificates)
        -> Result<ServerTls, String>
    {
        let chain = read_certificates(cert)?;
        let key = read_key(key)?;
        let builder = rustls::ServerConfig::builder_with_provider(provider())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|e| format!("TLS 1.3: {e}"))?;
        let builder = match client_ca {
            None => builder.with_no_client_auth(),
            Some(ca) => {
                let mut roots = rustls::RootCertStore::empty();
                for c in read_certificates(ca)? {
                    roots.add(c).map_err(|e| format!("{}: {e}", ca.display()))?;
                }
                let verifier = WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider());
                // `allow_unauthenticated` still verifies any certificate a client offers; it
                // only lets a client offer none, which `AdminGate` then refuses for the admin
                // service.
                let verifier = match mode {
                    ClientCertificates::Required => verifier,
                    ClientCertificates::AdminOnly => verifier.allow_unauthenticated(),
                };
                builder.with_client_cert_verifier(verifier.build()
                    .map_err(|e| format!("{}: {e}", ca.display()))?)
            }
        };
        let mut config = builder.with_single_cert(chain, key)
            .map_err(|e| format!("{} and its key: {e}", cert.display()))?;
        // gRPC is HTTP/2, and tonic's client offers only `h2`.
        config.alpn_protocols = vec![b"h2".to_vec()];
        Ok(ServerTls {
            acceptor: TlsAcceptor::from(Arc::new(config)),
            handshake_timeout: HANDSHAKE_TIMEOUT,
            admin_requires_certificate: client_ca.is_some() && mode == ClientCertificates::AdminOnly,
        })
    }
}

impl ServerTls {
    /// The same listener with another handshake bound, for a test that cannot wait 10 s.
    pub fn with_handshake_timeout(mut self, timeout: Duration) -> ServerTls {
        self.handshake_timeout = timeout;
        self
    }
}

/// `--tls-cert`, `--tls-key` and `--tls-client-ca`, as read, before any file is.
#[derive(Debug, Default)]
pub struct ServerTlsFlags {
    pub cert: Option<PathBuf>,
    pub key: Option<PathBuf>,
    pub client_ca: Option<PathBuf>,
}

impl ServerTlsFlags {
    /// Read one flag. `Ok(false)` means the flag is not one of these.
    pub fn parse_arg(&mut self, flag: &str, it: &mut impl Iterator<Item = String>) -> Result<bool, String> {
        let slot = match flag {
            "--tls-cert" => &mut self.cert,
            "--tls-key" => &mut self.key,
            "--tls-client-ca" => &mut self.client_ca,
            _ => return Ok(false),
        };
        *slot = Some(PathBuf::from(it.next().ok_or(format!("{flag} needs a value"))?));
        Ok(true)
    }

    /// `None` when no flag was given, which is plaintext. A key without its certificate, or a
    /// client CA on a listener without TLS, is refused rather than ignored: either would leave
    /// the listener plaintext while its operator believes otherwise.
    pub fn resolve(self, mode: ClientCertificates) -> Result<Option<ServerTls>, String> {
        match (self.cert, self.key) {
            (None, None) => match self.client_ca {
                None => Ok(None),
                Some(_) => Err("--tls-client-ca needs --tls-cert and --tls-key: a listener without TLS \
                    checks no client certificate".into()),
            },
            (Some(_), None) => Err("--tls-cert needs --tls-key".into()),
            (None, Some(_)) => Err("--tls-key needs --tls-cert".into()),
            (Some(cert), Some(key)) => ServerTls::load(&cert, &key, self.client_ca.as_deref(), mode)
                .map(Some).map_err(|e| format!("--tls-cert: {e}")),
        }
    }
}

/// Accept TLS connections on `listener`. **Each handshake runs on its own task**, so one slow
/// client cannot hold up the next, and each is bounded by [`HANDSHAKE_TIMEOUT`]. A refused
/// handshake is logged and dropped; the stream never yields an error, so no client can stop the
/// server. It ends once the server drops it.
///
/// **No cap on handshakes in flight.** A cap that gated `accept` would let a few hundred silent
/// sockets, reopened every timeout, lock every real client out, on a port (the sequencer's) that
/// asks no certificate; both independent reviews found that in a first version. The plaintext
/// path has no cap either: the process's descriptor limit bounds both, and the timeout frees a
/// silent socket's descriptor.
pub fn incoming(listener: TcpListener, tls: &ServerTls, node: &str)
    -> ReceiverStream<Result<TlsStream<TcpStream>, std::io::Error>>
{
    let (tx, rx) = mpsc::channel(READY);
    let acceptor = tls.acceptor.clone();
    let timeout = tls.handshake_timeout;
    let node = node.to_string();
    tokio::spawn(async move {
        loop {
            let accepted = tokio::select! {
                _ = tx.closed() => return,
                a = listener.accept() => a,
            };
            let (tcp, peer) = match accepted {
                Ok(c) => c,
                Err(e) => {
                    // Out of descriptors, usually. Retrying at once would spin.
                    tracing::warn!(node = %node, error = %e, "accepting a connection failed");
                    tokio::time::sleep(Duration::from_millis(100)).await;
                    continue;
                }
            };
            // As `serve(addr)` sets by default; a gRPC exchange is many small writes.
            let _ = tcp.set_nodelay(true);
            let (acceptor, tx, node) = (acceptor.clone(), tx.clone(), node.clone());
            tokio::spawn(async move {
                match tokio::time::timeout(timeout, acceptor.accept(tcp)).await {
                    Ok(Ok(stream)) => { let _ = tx.send(Ok(stream)).await; }
                    Ok(Err(e)) => tracing::warn!(node = %node, %peer, error = %e, "TLS handshake refused"),
                    Err(_) => tracing::warn!(node = %node, %peer, "TLS handshake timed out"),
                }
            });
        }
    });
    ReceiverStream::new(rx)
}

/// Serve `router` on `listener`: plaintext without `tls`, TLS with it. `node` names the process
/// in the handshake events.
///
/// Generic over the router's layer, so a router built with `Server::builder().layer(..)`, such as
/// stage A2's [`crate::layer::AuthLayer`], serves through it as a plain one does.
pub async fn serve<L>(router: Router<L>, listener: TcpListener, tls: Option<ServerTls>, node: String)
    -> Result<(), tonic::transport::Error>
where
    L: tower_layer::Layer<tonic::service::Routes>,
    L::Service: tower_service::Service<http::Request<tonic::body::Body>,
        Response = http::Response<tonic::body::Body>> + Clone + Send + 'static,
    <L::Service as tower_service::Service<http::Request<tonic::body::Body>>>::Future: Send,
    <L::Service as tower_service::Service<http::Request<tonic::body::Body>>>::Error:
        Into<Box<dyn std::error::Error + Send + Sync>> + Send,
{
    match tls {
        // `serve_with_incoming` ignores the builder's TCP options, so the stream sets
        // TCP_NODELAY itself, as `serve(addr)` does by default.
        None => router.serve_with_incoming(TcpIncoming::from(listener).with_nodelay(Some(true))).await,
        Some(tls) => router.serve_with_incoming(incoming(listener, &tls, &node)).await,
    }
}

/// The synchronizer's admin service's interceptor: under `--tls-client-ca`, a call without a
/// verified client certificate is refused `UNAUTHENTICATED`. Without it, every call passes, as
/// before.
///
/// **The certificate is verified by the handshake, not here.** The listener's verifier refuses
/// any certificate the CA did not sign, so a certificate present on the connection is one the CA
/// signed, and its presence is the whole check.
#[derive(Clone, Copy, Debug)]
pub struct AdminGate {
    required: bool,
}

impl AdminGate {
    /// The gate for a listener with this TLS, or with none.
    pub fn for_listener(tls: Option<&ServerTls>) -> AdminGate {
        AdminGate { required: tls.is_some_and(|t| t.admin_requires_certificate) }
    }
}

impl tonic::service::Interceptor for AdminGate {
    fn call(&mut self, req: Request<()>) -> Result<Request<()>, Status> {
        if self.required && req.peer_certs().is_none_or(|c| c.is_empty()) {
            return Err(Status::unauthenticated(
                "the admin service requires a client certificate signed by the synchronizer's --tls-client-ca"));
        }
        Ok(req)
    }
}

/// A client's TLS, loaded and checked. Cheap to clone.
#[derive(Clone)]
pub struct ClientTls {
    config: ClientTlsConfig,
}

impl std::fmt::Debug for ClientTls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientTls").finish_non_exhaustive()
    }
}

impl ClientTls {
    /// Read the CA that signs the server's certificate, and the client's own certificate and key
    /// when given. Parsed here, so a bad file fails at startup and names itself.
    pub fn load(ca: &Path, identity: Option<(&Path, &Path)>) -> Result<ClientTls, String> {
        read_certificates(ca)?;
        let pem = std::fs::read(ca).map_err(|e| format!("{}: {e}", ca.display()))?;
        let mut config = ClientTlsConfig::new().ca_certificate(Certificate::from_pem(pem));
        if let Some((cert, key)) = identity {
            read_certificates(cert)?;
            read_key(key)?;
            let cert_pem = std::fs::read(cert).map_err(|e| format!("{}: {e}", cert.display()))?;
            let key_pem = std::fs::read(key).map_err(|e| format!("{}: {e}", key.display()))?;
            config = config.identity(Identity::from_pem(cert_pem, key_pem));
        }
        Ok(ClientTls { config })
    }
}

/// The flag names one client's TLS takes: a CA, and optionally a certificate and key of its own.
#[derive(Clone, Copy, Debug)]
pub struct ClientTlsNames {
    pub ca: &'static str,
    pub identity: Option<(&'static str, &'static str)>,
}

/// A participant's flags for one domain's synchronizer, inside its `--domain` block.
pub const SYNCHRONIZER_FLAGS: ClientTlsNames = ClientTlsNames {
    ca: "--synchronizer-ca",
    identity: Some(("--synchronizer-client-cert", "--synchronizer-client-key")),
};

/// The flag for a chain domain's relay. The relay asks no client certificate, so there is none.
pub const RELAY_FLAGS: ClientTlsNames = ClientTlsNames { ca: "--relay-ca", identity: None };

/// The command-line tools' flags: `altcanton-wallet` and `altcanton-topology`.
pub const TOOL_FLAGS: ClientTlsNames = ClientTlsNames {
    ca: "--ca",
    identity: Some(("--client-cert", "--client-key")),
};

/// One client's TLS flags, as read.
#[derive(Debug)]
pub struct ClientTlsFlags {
    names: ClientTlsNames,
    ca: Option<PathBuf>,
    cert: Option<PathBuf>,
    key: Option<PathBuf>,
}

impl ClientTlsFlags {
    pub fn new(names: ClientTlsNames) -> ClientTlsFlags {
        ClientTlsFlags { names, ca: None, cert: None, key: None }
    }

    /// The first of these flags that was given, if any.
    pub fn given(&self) -> Option<&'static str> {
        let (cert, key) = self.names.identity.unwrap_or(("", ""));
        [(self.names.ca, self.ca.is_some()), (cert, self.cert.is_some()), (key, self.key.is_some())]
            .into_iter().find_map(|(f, g)| g.then_some(f))
    }

    /// Read one flag. `Ok(false)` means the flag is not one of these.
    pub fn parse_arg(&mut self, flag: &str, it: &mut impl Iterator<Item = String>) -> Result<bool, String> {
        let slot = if flag == self.names.ca {
            &mut self.ca
        } else if self.names.identity.is_some_and(|(c, _)| c == flag) {
            &mut self.cert
        } else if self.names.identity.is_some_and(|(_, k)| k == flag) {
            &mut self.key
        } else {
            return Ok(false);
        };
        *slot = Some(PathBuf::from(it.next().ok_or(format!("{flag} needs a value"))?));
        Ok(true)
    }

    /// `None` when no flag was given. A certificate without its key, or either without the CA,
    /// is refused: the client would dial plaintext, or fail at its first call, either way far
    /// from the flag that caused it.
    pub fn resolve(self) -> Result<Option<ClientTls>, String> {
        let n = self.names;
        let identity = match (self.cert, self.key, n.identity) {
            (None, None, _) => None,
            (Some(c), Some(k), _) => Some((c, k)),
            (Some(_), None, Some((cf, kf))) => return Err(format!("{cf} needs {kf}")),
            (None, Some(_), Some((cf, kf))) => return Err(format!("{kf} needs {cf}")),
            (_, _, None) => unreachable!("no identity flag was parsed"),
        };
        let Some(ca) = self.ca else {
            return match identity {
                None => Ok(None),
                Some(_) => Err(format!("{} needs {}: a client certificate is sent only over TLS",
                    n.identity.expect("an identity was parsed").0, n.ca)),
            };
        };
        ClientTls::load(&ca, identity.as_ref().map(|(c, k)| (c.as_path(), k.as_path())))
            .map(Some).map_err(|e| format!("{}: {e}", n.ca))
    }
}

/// A command-line tool's client TLS: its flags taken out of `args` wherever they stand, and the
/// rest returned in order for the tool's own parser.
pub fn take_client_flags(args: impl IntoIterator<Item = String>, names: ClientTlsNames)
    -> Result<(Vec<String>, Option<ClientTls>), String>
{
    let mut flags = ClientTlsFlags::new(names);
    let mut rest = Vec::new();
    let mut args = args.into_iter();
    while let Some(a) = args.next() {
        if !flags.parse_arg(&a, &mut args)? {
            rest.push(a);
        }
    }
    Ok((rest, flags.resolve()?))
}

/// The endpoint for `url`. **TLS follows the scheme**: an `https://` URL needs `tls`, and an
/// `http://` one refuses it, so a CA given for a plaintext URL fails here rather than going
/// unused while its operator believes the connection is encrypted.
pub fn endpoint(url: &str, tls: Option<&ClientTls>) -> Result<Endpoint, String> {
    let secure = url.get(..8).is_some_and(|s| s.eq_ignore_ascii_case("https://"));
    let endpoint = Endpoint::from_shared(url.to_string()).map_err(|e| format!("{url}: {e}"))?;
    match (secure, tls) {
        (false, None) => Ok(endpoint),
        (true, Some(tls)) => endpoint.tls_config(tls.config.clone()).map_err(|e| format!("{url}: {e}")),
        (true, None) => Err(format!("{url} is https:// and needs a CA certificate to check the server by")),
        (false, Some(_)) => Err(format!("a CA certificate is given, but {url} is not https://, so it would go unused")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> impl Iterator<Item = String> {
        v.iter().map(|s| s.to_string()).collect::<Vec<_>>().into_iter()
    }

    #[test]
    fn no_server_flag_is_plaintext() {
        assert!(ServerTlsFlags::default().resolve(ClientCertificates::Required).unwrap().is_none());
    }

    #[test]
    fn a_server_flag_without_its_pair_is_refused() {
        let f = ServerTlsFlags { cert: Some("c".into()), ..Default::default() };
        assert_eq!(f.resolve(ClientCertificates::Required).unwrap_err(), "--tls-cert needs --tls-key");
        let f = ServerTlsFlags { key: Some("k".into()), ..Default::default() };
        assert_eq!(f.resolve(ClientCertificates::Required).unwrap_err(), "--tls-key needs --tls-cert");
        let f = ServerTlsFlags { client_ca: Some("ca".into()), ..Default::default() };
        assert!(f.resolve(ClientCertificates::AdminOnly).unwrap_err().starts_with("--tls-client-ca needs"));
    }

    #[test]
    fn server_flags_parse_and_leave_others() {
        let mut f = ServerTlsFlags::default();
        assert!(f.parse_arg("--tls-cert", &mut args(&["a"])).unwrap());
        assert!(f.parse_arg("--tls-key", &mut args(&["b"])).unwrap());
        assert!(f.parse_arg("--tls-client-ca", &mut args(&["c"])).unwrap());
        assert!(!f.parse_arg("--listen", &mut args(&["x"])).unwrap());
        assert_eq!(f.parse_arg("--tls-cert", &mut args(&[])).unwrap_err(), "--tls-cert needs a value");
        assert_eq!((f.cert.unwrap(), f.key.unwrap(), f.client_ca.unwrap()),
            ("a".into(), "b".into(), "c".into()));
    }

    #[test]
    fn client_flags_pair_up() {
        let mut f = ClientTlsFlags::new(SYNCHRONIZER_FLAGS);
        assert_eq!(f.given(), None);
        assert!(f.parse_arg("--synchronizer-client-cert", &mut args(&["c"])).unwrap());
        assert_eq!(f.given(), Some("--synchronizer-client-cert"));
        assert_eq!(f.resolve().unwrap_err(), "--synchronizer-client-cert needs --synchronizer-client-key");

        let mut f = ClientTlsFlags::new(SYNCHRONIZER_FLAGS);
        f.parse_arg("--synchronizer-client-cert", &mut args(&["c"])).unwrap();
        f.parse_arg("--synchronizer-client-key", &mut args(&["k"])).unwrap();
        assert!(f.resolve().unwrap_err().starts_with("--synchronizer-client-cert needs --synchronizer-ca"));

        let mut f = ClientTlsFlags::new(RELAY_FLAGS);
        assert!(!f.parse_arg("--relay-client-cert", &mut args(&["c"])).unwrap());
        assert!(f.resolve().unwrap().is_none());
    }

    #[test]
    fn a_tool_takes_its_flags_from_anywhere() {
        let (rest, tls) = take_client_flags(args(&["http://x", "--sign", "k"]), TOOL_FLAGS).unwrap();
        assert_eq!(rest, ["http://x", "--sign", "k"]);
        assert!(tls.is_none());
        let e = take_client_flags(args(&["http://x", "--client-cert", "c"]), TOOL_FLAGS).unwrap_err();
        assert_eq!(e, "--client-cert needs --client-key");
        assert_eq!(take_client_flags(args(&["--ca"]), TOOL_FLAGS).unwrap_err(), "--ca needs a value");
    }

    #[test]
    fn the_scheme_decides_tls() {
        assert!(endpoint("http://127.0.0.1:1", None).is_ok());
        assert!(endpoint("https://127.0.0.1:1", None).unwrap_err().contains("needs a CA certificate"));
        assert!(endpoint("HTTPS://127.0.0.1:1", None).unwrap_err().contains("needs a CA certificate"));
    }
}
