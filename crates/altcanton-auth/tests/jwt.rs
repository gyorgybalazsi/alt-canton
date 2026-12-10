//! Issue #317's design, section 8: the token edge cases, a boundary row for every comparison,
//! each verifier kind, and the provider-shaped tokens of D13 against a local JWKS endpoint.
//! Keys come from `rcgen` at test time, so none is committed.

use altcanton_auth::jwt::{AuthFlags, AuthKind, Claims, TokenLifetime, Verifier};
use base64::Engine;
use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tonic::Code;

const AUD: &str = "https://daml.com/jwt/aud/participant/p1";
const NOW: i64 = 1_800_000_000;

/// A P-256 key: rcgen's default under aws-lc-rs is P-384, which ES256 is not.
fn p256() -> rcgen::KeyPair {
    rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).unwrap()
}

fn hs(secret: &[u8], claims: serde_json::Value) -> String {
    encode(&Header::new(Algorithm::HS256), &claims, &EncodingKey::from_secret(secret).unwrap()).unwrap()
}

fn dir() -> PathBuf {
    let d = std::env::temp_dir().join(format!("altcanton-jwt-{}-{}", std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn write(dir: &Path, name: &str, contents: &[u8]) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, contents).unwrap();
    p
}

async fn hmac(secret: &[u8], max: Option<u64>, leeway: u64) -> Arc<Verifier> {
    let d = dir();
    let flags = AuthFlags { kind: AuthKind::UnsafeHmac256(write(&d, "secret", secret)),
        target_audience: None, max_token_lifetime: max.map_or(TokenLifetime::Unbounded, TokenLifetime::Max), leeway };
    flags.load(AUD.to_string()).await.unwrap().unwrap()
}

#[tokio::test]
async fn a_valid_token_names_its_user_and_expiry() {
    let v = hmac(b"s3cret", None, 0).await;
    let t = hs(b"s3cret", json!({"sub": "alice", "aud": AUD, "exp": NOW + 60}));
    assert_eq!(v.verify(&t, NOW).await.unwrap(), Claims { user: "alice".into(), exp: Some(NOW + 60) });
    // Q8: exp is optional by default.
    let t = hs(b"s3cret", json!({"sub": "alice", "aud": AUD}));
    assert_eq!(v.verify(&t, NOW).await.unwrap(), Claims { user: "alice".into(), exp: None });
}

#[tokio::test]
async fn the_secret_files_trailing_newline_is_not_part_of_the_secret() {
    let v = hmac(b"s3cret\n", None, 0).await;
    let t = hs(b"s3cret", json!({"sub": "alice", "aud": AUD}));
    assert!(v.verify(&t, NOW).await.is_ok());
}

#[tokio::test]
async fn every_refusal_is_unauthenticated() {
    let v = hmac(b"s3cret", None, 0).await;
    let refused = [
        ("wrong signature", hs(b"other", json!({"sub": "alice", "aud": AUD}))),
        ("wrong audience", hs(b"s3cret", json!({"sub": "alice", "aud": "https://daml.com/jwt/aud/participant/p2"}))),
        ("no audience", hs(b"s3cret", json!({"sub": "alice"}))),
        ("no sub", hs(b"s3cret", json!({"aud": AUD}))),
        ("a sub that is no user id", hs(b"s3cret", json!({"sub": "a b", "aud": AUD}))),
        ("expired", hs(b"s3cret", json!({"sub": "alice", "aud": AUD, "exp": NOW - 1}))),
        ("garbage", "not.a.token".to_string()),
    ];
    for (what, token) in refused {
        let e = v.verify(&token, NOW).await.unwrap_err();
        assert_eq!(e.code(), Code::Unauthenticated, "{what}: {e:?}");
    }
    // A scope-only token (Canton's older format, which main is removing) names no audience.
    let scope_only = hs(b"s3cret", json!({"sub": "alice", "scope": "daml_ledger_api"}));
    assert_eq!(v.verify(&scope_only, NOW).await.unwrap_err().code(), Code::Unauthenticated);
}

#[tokio::test]
async fn exp_exactly_now_is_expired_without_leeway_and_valid_with_it() {
    let t = hs(b"s3cret", json!({"sub": "alice", "aud": AUD, "exp": NOW}));
    assert_eq!(hmac(b"s3cret", None, 0).await.verify(&t, NOW).await.unwrap_err().code(), Code::Unauthenticated);
    assert!(hmac(b"s3cret", None, 1).await.verify(&t, NOW).await.is_ok());
    let t = hs(b"s3cret", json!({"sub": "alice", "aud": AUD, "exp": NOW - 1}));
    assert_eq!(hmac(b"s3cret", None, 1).await.verify(&t, NOW).await.unwrap_err().code(), Code::Unauthenticated);
}

#[tokio::test]
async fn a_maximum_lifetime_requires_exp_and_bounds_it_inclusively() {
    let v = hmac(b"s3cret", Some(300), 0).await;
    let at = |exp: i64| hs(b"s3cret", json!({"sub": "alice", "aud": AUD, "exp": exp}));
    assert!(v.verify(&at(NOW + 300), NOW).await.is_ok(), "exactly the maximum is allowed");
    assert_eq!(v.verify(&at(NOW + 301), NOW).await.unwrap_err().code(), Code::Unauthenticated);
    let no_exp = hs(b"s3cret", json!({"sub": "alice", "aud": AUD}));
    let e = v.verify(&no_exp, NOW).await.unwrap_err();
    assert!(e.message().contains("no exp"), "{e:?}");
}

#[tokio::test]
async fn a_target_audience_replaces_the_default() {
    let d = dir();
    let flags = AuthFlags { kind: AuthKind::UnsafeHmac256(write(&d, "secret", b"s")),
        target_audience: Some("altcanton-p1".into()), max_token_lifetime: TokenLifetime::Unbounded, leeway: 0 };
    let v = flags.load(AUD.to_string()).await.unwrap().unwrap();
    assert!(v.verify(&hs(b"s", json!({"sub": "a", "aud": "altcanton-p1"})), NOW).await.is_ok());
    assert!(v.verify(&hs(b"s", json!({"sub": "a", "aud": AUD})), NOW).await.is_err());
}

#[tokio::test]
async fn auth_none_loads_no_verifier_and_refuses_tuning_flags_alone() {
    assert!(AuthFlags::default().load(AUD.into()).await.unwrap().is_none());
    let lonely = AuthFlags { leeway: 5, ..AuthFlags::default() };
    assert!(lonely.load(AUD.into()).await.is_err());
}

#[tokio::test]
async fn the_flags_parse_and_refuse_what_they_should() {
    let parse = |args: &[&str]| -> Result<AuthFlags, String> {
        let mut f = AuthFlags::default();
        let mut it = args.iter().map(|s| s.to_string());
        while let Some(a) = it.next() {
            assert!(f.parse_arg(&a, &mut it)?, "{a} is an auth flag");
        }
        Ok(f)
    };
    let f = parse(&["--auth", "jwks=https://idp/certs", "--auth-leeway", "3", "--auth-max-token-lifetime", "60"]).unwrap();
    assert_eq!(f.kind, AuthKind::Jwks("https://idp/certs".into()));
    assert_eq!((f.leeway, f.max_token_lifetime), (3, TokenLifetime::Max(60)));
    assert!(parse(&["--auth", "hmac=x"]).is_err());
    assert!(parse(&["--auth", "rs256-crt="]).is_err());
    assert!(parse(&["--auth-max-token-lifetime", "0"]).is_err());
    assert!(parse(&["--auth-target-audience", ""]).is_err());
}

#[tokio::test]
async fn an_es256_certificate_verifies_its_keys_tokens_and_no_other() {
    let key = p256();
    let cert = rcgen::CertificateParams::new(vec!["idp".into()]).unwrap().self_signed(&key).unwrap();
    let d = dir();
    let flags = AuthFlags { kind: AuthKind::Es256Crt(write(&d, "idp.pem", cert.pem().as_bytes())),
        target_audience: None, max_token_lifetime: TokenLifetime::Unbounded, leeway: 0 };
    let v = flags.load(AUD.to_string()).await.unwrap().unwrap();
    let sign = |k: &rcgen::KeyPair| encode(&Header::new(Algorithm::ES256), &json!({"sub": "alice", "aud": AUD}),
        &EncodingKey::from_ec_der(&k.serialize_der())).unwrap();
    assert!(v.verify(&sign(&key), NOW).await.is_ok());
    let other = p256();
    assert_eq!(v.verify(&sign(&other), NOW).await.unwrap_err().code(), Code::Unauthenticated);
    // An HS256 token cannot pass as ES256 (the algorithm is the verifier's, not the token's).
    assert!(v.verify(&hs(b"anything", json!({"sub": "alice", "aud": AUD})), NOW).await.is_err());
}

#[tokio::test]
async fn an_rs256_certificate_verifies_its_keys_tokens() {
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_RSA_SHA256).unwrap();
    let cert = rcgen::CertificateParams::new(vec!["idp".into()]).unwrap().self_signed(&key).unwrap();
    let d = dir();
    let flags = AuthFlags { kind: AuthKind::Rs256Crt(write(&d, "idp.pem", cert.pem().as_bytes())),
        target_audience: None, max_token_lifetime: TokenLifetime::Unbounded, leeway: 0 };
    let v = flags.load(AUD.to_string()).await.unwrap().unwrap();
    let t = encode(&Header::new(Algorithm::RS256), &json!({"sub": "alice", "aud": AUD}),
        &EncodingKey::from_rsa_pem(key.serialize_pem().as_bytes()).unwrap()).unwrap();
    assert!(v.verify(&t, NOW).await.is_ok());
    // An ES256 certificate is refused for rs256-crt at load.
    let ec = p256();
    let ec_cert = rcgen::CertificateParams::new(vec!["idp".into()]).unwrap().self_signed(&ec).unwrap();
    let wrong = AuthFlags { kind: AuthKind::Rs256Crt(write(&d, "ec.pem", ec_cert.pem().as_bytes())),
        target_audience: None, max_token_lifetime: TokenLifetime::Unbounded, leeway: 0 };
    assert!(wrong.load(AUD.to_string()).await.is_err());
}

// ---------------------------------------------------------------------------------------------
// JWKS

/// A local JWKS endpoint answering every request with the set it currently holds, and counting
/// the requests.
struct JwksServer { url: String, body: Arc<Mutex<String>>, hits: Arc<Mutex<usize>> }

async fn jwks_server(initial: serde_json::Value) -> JwksServer {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/certs", listener.local_addr().unwrap());
    let body = Arc::new(Mutex::new(initial.to_string()));
    let hits = Arc::new(Mutex::new(0));
    let (b, h) = (body.clone(), hits.clone());
    tokio::spawn(async move {
        loop {
            let Ok((mut s, _)) = listener.accept().await else { return };
            let (b, h) = (b.clone(), h.clone());
            tokio::spawn(async move {
                let mut buf = vec![0u8; 4096];
                let _ = s.read(&mut buf).await;
                *h.lock().unwrap() += 1;
                let body = b.lock().unwrap().clone();
                let resp = format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
                let _ = s.write_all(resp.as_bytes()).await;
            });
        }
    });
    JwksServer { url, body, hits }
}

/// An ES256 key's JWK, as Keycloak publishes one.
fn es_jwk(key: &rcgen::KeyPair, kid: &str) -> serde_json::Value {
    let raw = key.public_key_raw();
    assert_eq!(raw[0], 4, "an uncompressed point");
    let b64 = |b: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b);
    json!({"kty": "EC", "crv": "P-256", "kid": kid, "use": "sig", "alg": "ES256",
        "x": b64(&raw[1..33]), "y": b64(&raw[33..65])})
}

fn es_token(key: &rcgen::KeyPair, kid: &str, claims: serde_json::Value) -> String {
    let mut h = Header::new(Algorithm::ES256);
    h.kid = Some(kid.to_string());
    encode(&h, &claims, &EncodingKey::from_ec_der(&key.serialize_der())).unwrap()
}

async fn jwks_verifier(url: &str, audience: Option<&str>) -> Arc<Verifier> {
    let flags = AuthFlags { kind: AuthKind::Jwks(url.to_string()),
        target_audience: audience.map(str::to_string), max_token_lifetime: TokenLifetime::Unbounded, leeway: 0 };
    flags.load(AUD.to_string()).await.unwrap().unwrap()
}

#[tokio::test]
async fn provider_shaped_tokens_pass_against_a_local_jwks_endpoint() {
    let key = p256();
    let server = jwks_server(json!({"keys": [es_jwk(&key, "k1")]})).await;
    let v = jwks_verifier(&server.url, Some("altcanton-p1")).await;
    // Keycloak: a UUID sub, azp, realm_access, an OpenID scope, iss and iat; all but sub, aud
    // and exp are ignored (D13).
    let keycloak = es_token(&key, "k1", json!({
        "sub": "6f1c0b52-4e2a-4c55-9a43-0d1e7c9f2b10", "aud": "altcanton-p1", "azp": "ledger-client",
        "realm_access": {"roles": ["offline_access"]}, "scope": "openid profile",
        "iss": "https://kc/realms/r", "iat": NOW - 10, "exp": NOW + 300}));
    assert_eq!(v.verify(&keycloak, NOW).await.unwrap().user, "6f1c0b52-4e2a-4c55-9a43-0d1e7c9f2b10");
    // Auth0: a machine client's sub, and aud a list of two.
    let auth0 = es_token(&key, "k1", json!({"sub": "abc@clients", "aud": ["altcanton-p1", "https://t/userinfo"],
        "exp": NOW + 300}));
    assert_eq!(v.verify(&auth0, NOW).await.unwrap().user, "abc@clients");
    // An audience it does not name is still refused.
    let elsewhere = es_token(&key, "k1", json!({"sub": "abc@clients", "aud": ["other"]}));
    assert_eq!(v.verify(&elsewhere, NOW).await.unwrap_err().code(), Code::Unauthenticated);
}

#[tokio::test]
async fn a_kid_that_appears_after_startup_is_fetched_once() {
    let first = p256();
    let server = jwks_server(json!({"keys": [es_jwk(&first, "k1")]})).await;
    let v = jwks_verifier(&server.url, None).await;
    assert_eq!(*server.hits.lock().unwrap(), 1, "fetched once at load");
    let rotated = p256();
    *server.body.lock().unwrap() = json!({"keys": [es_jwk(&first, "k1"), es_jwk(&rotated, "k2")]}).to_string();
    let t = es_token(&rotated, "k2", json!({"sub": "alice", "aud": AUD}));
    assert!(v.verify(&t, NOW).await.is_ok());
    assert_eq!(*server.hits.lock().unwrap(), 2, "the unknown kid fetched the set once");
    // A random kid right after costs no fetch: misses are spaced by JWKS_MISS_INTERVAL.
    let t = es_token(&rotated, "k3", json!({"sub": "alice", "aud": AUD}));
    assert_eq!(v.verify(&t, NOW).await.unwrap_err().code(), Code::Unauthenticated);
    assert_eq!(*server.hits.lock().unwrap(), 2);
    // A token without a kid is refused: a key set is looked up by kid.
    let mut h = Header::new(Algorithm::ES256);
    h.kid = None;
    let t = encode(&h, &json!({"sub": "alice", "aud": AUD}),
        &EncodingKey::from_ec_der(&first.serialize_der())).unwrap();
    assert_eq!(v.verify(&t, NOW).await.unwrap_err().code(), Code::Unauthenticated);
}

#[tokio::test]
async fn a_jwks_url_without_a_usable_key_stops_the_load() {
    let server = jwks_server(json!({"keys": []})).await;
    let flags = AuthFlags { kind: AuthKind::Jwks(server.url.clone()), target_audience: None,
        max_token_lifetime: TokenLifetime::Unbounded, leeway: 0 };
    assert!(flags.load(AUD.to_string()).await.is_err());
    let flags = AuthFlags { kind: AuthKind::Jwks("http://127.0.0.1:1/certs".into()), target_audience: None,
        max_token_lifetime: TokenLifetime::Unbounded, leeway: 0 };
    assert!(flags.load(AUD.to_string()).await.is_err());
}

#[tokio::test]
async fn the_test_verifier_checks_its_audience() {
    let v = Verifier::hmac_for_tests(b"k", "aud-x");
    assert!(v.verify(&hs(b"k", json!({"sub": "u", "aud": "aud-x"})), NOW).await.is_ok());
    assert!(v.verify(&hs(b"k", json!({"sub": "u", "aud": "aud-y"})), NOW).await.is_err());
}


/// `nbf`, at the same boundary as `exp` and against the same clock: a token not yet valid is
/// refused, valid from the second it names, and the leeway admits it early.
#[tokio::test]
async fn a_token_before_its_nbf_is_refused_within_the_leeway() {
    let t = hs(b"k", json!({"sub": "alice", "aud": AUD, "nbf": NOW + 1}));
    assert_eq!(hmac(b"k", None, 0).await.verify(&t, NOW).await.unwrap_err().code(), Code::Unauthenticated);
    assert!(hmac(b"k", None, 0).await.verify(&t, NOW + 1).await.is_ok(), "valid from the second nbf names");
    assert!(hmac(b"k", None, 1).await.verify(&t, NOW).await.is_ok(), "the leeway admits it a second early");
}

/// Algorithm confusion, pinned so widening the accepted algorithms cannot pass unnoticed: an
/// unsigned `alg: none` token, an HS256 token keyed with the RSA certificate's own bytes, and an
/// RS384 token from the right key are all refused by `rs256-crt`.
#[tokio::test]
async fn a_token_in_another_algorithm_is_refused() {
    let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_RSA_SHA256).unwrap();
    let cert = rcgen::CertificateParams::new(vec!["idp".into()]).unwrap().self_signed(&key).unwrap();
    let d = dir();
    let pem = cert.pem();
    let v = AuthFlags { kind: AuthKind::Rs256Crt(write(&d, "idp.pem", pem.as_bytes())), target_audience: None,
        max_token_lifetime: TokenLifetime::Unbounded, leeway: 0 }.load(AUD.to_string()).await.unwrap().unwrap();
    let b64 = |v: serde_json::Value| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string());
    let none = format!("{}.{}.", b64(json!({"alg": "none", "typ": "JWT"})), b64(json!({"sub": "alice", "aud": AUD})));
    assert_eq!(v.verify(&none, NOW).await.unwrap_err().code(), Code::Unauthenticated);
    let confused = hs(pem.as_bytes(), json!({"sub": "alice", "aud": AUD}));
    assert_eq!(v.verify(&confused, NOW).await.unwrap_err().code(), Code::Unauthenticated);
    let rs384 = encode(&Header::new(Algorithm::RS384), &json!({"sub": "alice", "aud": AUD}),
        &EncodingKey::from_rsa_pem(key.serialize_pem().as_bytes()).unwrap()).unwrap();
    assert_eq!(v.verify(&rs384, NOW).await.unwrap_err().code(), Code::Unauthenticated);
    // The control: the same claims, RS256.
    let rs256 = encode(&Header::new(Algorithm::RS256), &json!({"sub": "alice", "aud": AUD}),
        &EncodingKey::from_rsa_pem(key.serialize_pem().as_bytes()).unwrap()).unwrap();
    assert!(v.verify(&rs256, NOW).await.is_ok());
}

/// A key set fetched in clear could be replaced on the path, so only loopback may be http.
#[test]
fn a_jwks_url_must_be_https_unless_it_is_loopback() {
    assert!(AuthKind::parse("jwks=https://idp.example/certs").is_ok());
    assert!(AuthKind::parse("jwks=http://127.0.0.1:8080/certs").is_ok());
    assert!(AuthKind::parse("jwks=http://localhost/certs").is_ok());
    let e = AuthKind::parse("jwks=http://idp.example/certs").unwrap_err();
    assert!(e.contains("https://"), "{e}");
    assert!(AuthKind::parse("jwks=http://localhost.evil.example/certs").is_err());
}

/// Two calls carrying a newly rotated `kid` at once both pass: the second waits for the first's
/// fetch and reads the key it brought, rather than being refused by the miss interval.
#[tokio::test]
async fn concurrent_calls_with_a_new_kid_share_one_fetch() {
    let first = p256();
    let server = jwks_server(json!({"keys": [es_jwk(&first, "k1")]})).await;
    let v = jwks_verifier(&server.url, None).await;
    let rotated = p256();
    *server.body.lock().unwrap() = json!({"keys": [es_jwk(&first, "k1"), es_jwk(&rotated, "k2")]}).to_string();
    let t = es_token(&rotated, "k2", json!({"sub": "alice", "aud": AUD}));
    let (a, b) = tokio::join!(v.verify(&t, NOW), v.verify(&t, NOW));
    assert!(a.is_ok() && b.is_ok(), "{a:?} {b:?}");
    assert_eq!(*server.hits.lock().unwrap(), 2, "one fetch at load, one for k2");
}

/// `iat`, as `nbf`: a token issued in the future is refused, at the same boundary and leeway.
#[tokio::test]
async fn a_token_issued_in_the_future_is_refused_within_the_leeway() {
    let t = hs(b"k", json!({"sub": "alice", "aud": AUD, "iat": NOW + 1}));
    assert_eq!(hmac(b"k", None, 0).await.verify(&t, NOW).await.unwrap_err().code(), Code::Unauthenticated);
    assert!(hmac(b"k", None, 0).await.verify(&t, NOW + 1).await.is_ok(), "issued now is fine");
    assert!(hmac(b"k", None, 1).await.verify(&t, NOW).await.is_ok(), "the leeway admits a second of skew");
}

/// Without `--auth-max-token-lifetime`, a token needs `exp` within 24 h (György, 2026-12-10);
/// `none` lifts both, as Canton's default does.
#[tokio::test]
async fn by_default_a_token_needs_exp_within_a_day() {
    let d = dir();
    let flags = |max| AuthFlags { kind: AuthKind::UnsafeHmac256(write(&d, "secret", b"k")), target_audience: None,
        max_token_lifetime: max, leeway: 0 };
    let v = flags(AuthFlags::default().max_token_lifetime).load(AUD.to_string()).await.unwrap().unwrap();
    let day = altcanton_auth::jwt::DEFAULT_MAX_TOKEN_LIFETIME as i64;
    assert_eq!(day, 86_400);
    let no_exp = hs(b"k", json!({"sub": "alice", "aud": AUD}));
    assert_eq!(v.verify(&no_exp, NOW).await.unwrap_err().code(), Code::Unauthenticated);
    assert!(v.verify(&hs(b"k", json!({"sub": "alice", "aud": AUD, "exp": NOW + day})), NOW).await.is_ok());
    let long = hs(b"k", json!({"sub": "alice", "aud": AUD, "exp": NOW + day + 1}));
    assert_eq!(v.verify(&long, NOW).await.unwrap_err().code(), Code::Unauthenticated);
    let v = flags(TokenLifetime::Unbounded).load(AUD.to_string()).await.unwrap().unwrap();
    assert!(v.verify(&no_exp, NOW).await.is_ok());
    assert!(v.verify(&long, NOW).await.is_ok());
    let mut f = AuthFlags::default();
    assert!(f.parse_arg("--auth-max-token-lifetime", &mut ["none".to_string()].into_iter()).unwrap());
    assert_eq!(f.max_token_lifetime, TokenLifetime::Unbounded);
    let e = f.parse_arg("--auth-max-token-lifetime", &mut ["never".to_string()].into_iter()).unwrap_err();
    assert!(e.contains("nor none"), "{e}");
}
