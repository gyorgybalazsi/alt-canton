//! Issue #317's stage A1, through the binaries: a synchronizer with `--tls-cert`, `--tls-key` and
//! `--tls-client-ca`, the admin tool dialing it, and the participant's sequencer client. The admin call requires a
//! client certificate; the sequencer does not; a plaintext client reaches neither.
//!
//! Certificates come from `rcgen` at test time, so no key is committed.

use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair};
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

/// A CA, a server certificate for 127.0.0.1 and a client certificate, as PEM files in `dir`.
fn pki(dir: &Path) {
    let mut ca = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    let ca = CertifiedIssuer::self_signed(ca, KeyPair::generate().unwrap()).unwrap();
    std::fs::write(dir.join("ca.pem"), ca.pem()).unwrap();
    for (name, san) in [("server", "127.0.0.1"), ("client", "admin")] {
        let key = KeyPair::generate().unwrap();
        let cert = CertificateParams::new(vec![san.to_string()]).unwrap().signed_by(&key, &ca).unwrap();
        std::fs::write(dir.join(format!("{name}.pem")), cert.pem()).unwrap();
        std::fs::write(dir.join(format!("{name}.key")), key.serialize_pem()).unwrap();
    }
}

struct Killed(Child);

impl Drop for Killed {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn s(p: &Path) -> &str { p.to_str().unwrap() }

#[tokio::test]
async fn a_tls_synchronizer_gates_its_admin_call_and_serves_its_sequencer() {
    let dir: PathBuf = std::env::temp_dir().join(format!("altcanton-tls-binaries-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    pki(&dir);
    let keypair = dir.join("topology.json");
    solana_keypair::write_keypair_file(&Keypair::new(), &keypair).unwrap();
    let p1 = Keypair::new();
    let p1_file = dir.join("p1.json");
    solana_keypair::write_keypair_file(&p1, &p1_file).unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let sync = Killed(Command::new(env!("CARGO_BIN_EXE_altcanton-sync"))
        .args(["--listen", &format!("127.0.0.1:{port}"), "--topology-keypair", s(&keypair),
            "--tls-cert", s(&dir.join("server.pem")), "--tls-key", s(&dir.join("server.key")),
            "--tls-client-ca", s(&dir.join("ca.pem")),
            // Issue #403: without it the node writes `log/synchronizer.log` in the crate's folder.
            "--log-file", s(&dir.join("sync.log"))])
        .stdout(Stdio::null()).stderr(Stdio::null())
        .spawn().unwrap());
    let https = format!("https://127.0.0.1:{port}");
    let admin = |url: &str, tls: &[&str]| -> Output {
        Command::new(env!("CARGO_BIN_EXE_altcanton-topology"))
            .arg(url).args(["add", "member", "p1", &p1.pubkey().to_string(), "--sign", s(&p1_file)])
            .args(tls).output().unwrap()
    };
    let ca = s(&dir.join("ca.pem")).to_string();
    let (cert, key) = (s(&dir.join("client.pem")).to_string(), s(&dir.join("client.key")).to_string());
    let with_cert = ["--ca", &ca, "--client-cert", &cert, "--client-key", &key];

    // The synchronizer may still be binding: the first call that should pass is retried.
    let deadline = Instant::now() + Duration::from_secs(20);
    let ordered = loop {
        let out = admin(&https, &with_cert);
        if out.status.success() || Instant::now() > deadline { break out; }
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(ordered.status.success(), "{}", String::from_utf8_lossy(&ordered.stderr));

    // Over TLS without a client certificate, the admin call is refused.
    let refused = admin(&https, &["--ca", &ca]);
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("client certificate"),
        "{}", String::from_utf8_lossy(&refused.stderr));
    // Plaintext reaches nothing.
    let plain = admin(&format!("http://127.0.0.1:{port}"), &[]);
    assert!(!plain.status.success());
    // An https URL without a CA is refused before anything is dialed.
    let no_ca = admin(&https, &[]);
    assert!(String::from_utf8_lossy(&no_ca.stderr).contains("needs a CA certificate"),
        "{}", String::from_utf8_lossy(&no_ca.stderr));

    // The sequencer takes no client certificate: a participant's client subscribes over TLS with
    // the CA alone, through the client the participant binary dials with. **It authenticates as
    // p1 with p1's member key** (issue #387): the binary requires a member token by default.
    let tls = altcanton_auth::tls::ClientTls::load(&dir.join("ca.pem"), None).unwrap();
    let signer = std::sync::Arc::new(altcanton_validation::signature::SigningKey::from_bytes(p1.secret_bytes()));
    let mut member = altcanton_participant::client::MemberClient::connect(&https, Some(&tls), "p1".into(),
        altcanton_model::DomainId::default_domain(), signer.clone()).await.unwrap();
    member.subscribe().await.unwrap();
    // Without a token, the same subscription is refused.
    let mut bare = altcanton_participant::client::connect_with(&https, Some(&tls)).await.unwrap();
    let refused = bare.subscribe(altcanton_proto::SubscribeRequest { subscriber: "p1".into() }).await.unwrap_err();
    assert_eq!(refused.code(), tonic::Code::Unauthenticated, "{refused}");
    // The same client without TLS cannot.
    let plain = altcanton_participant::client::MemberClient::connect(&format!("http://127.0.0.1:{port}"), None,
        "p1".into(), altcanton_model::DomainId::default_domain(), signer).await;
    match plain {
        Err(_) => {}
        Ok(mut c) => assert!(c.subscribe().await.is_err()),
    }
    // Stop the node before its log folder goes.
    drop(sync);
    let _ = std::fs::remove_dir_all(&dir);
}
