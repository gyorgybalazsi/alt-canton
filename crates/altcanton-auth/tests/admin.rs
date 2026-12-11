//! Issue #317's stage A3: the synchronizer's admin token (D10), checked without a server.

use altcanton_auth::admin::{synchronizer_audience, AdminAuth};
use altcanton_auth::jwt::Verifier;
use std::sync::Arc;

const SECRET: &[u8] = b"a test secret of thirty-two bytes!";

fn headers(token: Option<&str>) -> http::HeaderMap {
    let mut h = http::HeaderMap::new();
    if let Some(t) = token { h.insert(http::header::AUTHORIZATION, format!("Bearer {t}").parse().unwrap()); }
    h
}

fn auth() -> AdminAuth {
    let aud = synchronizer_audience("default");
    AdminAuth::users(Arc::new(Verifier::hmac_for_tests(SECRET, &aud)), ["ops".to_string()])
}

fn token(user: &str) -> String {
    Verifier::hmac_token_for_tests(SECRET, user, &synchronizer_audience("default"), None)
}

#[tokio::test]
async fn a_listed_user_passes_and_anyone_else_is_refused() {
    let a = auth();
    assert_eq!(a.check(&headers(Some(&token("ops"))), 0).await.unwrap(), "ops");
    let e = a.check(&headers(Some(&token("bob"))), 0).await.unwrap_err();
    assert_eq!(e.code(), tonic::Code::PermissionDenied, "{e:?}");
    let e = a.check(&headers(None), 0).await.unwrap_err();
    assert_eq!(e.code(), tonic::Code::Unauthenticated, "{e:?}");
    // A participant's audience is not the synchronizer's: a token minted for a participant
    // cannot order topology.
    let participant = Verifier::hmac_token_for_tests(SECRET, "ops", &altcanton_auth::jwt::participant_audience("default"), None);
    let e = a.check(&headers(Some(&participant)), 0).await.unwrap_err();
    assert_eq!(e.code(), tonic::Code::Unauthenticated, "{e:?}");
    let forged = Verifier::hmac_token_for_tests(b"another secret, also 32 bytes long", "ops",
        &synchronizer_audience("default"), None);
    assert_eq!(a.check(&headers(Some(&forged)), 0).await.unwrap_err().code(), tonic::Code::Unauthenticated);
}

#[tokio::test]
async fn open_admits_every_call_without_reading_a_token() {
    assert_eq!(AdminAuth::open().check(&headers(None), 0).await.unwrap(), "");
    assert_eq!(AdminAuth::open().check(&headers(Some("not a jwt")), 0).await.unwrap(), "");
}
