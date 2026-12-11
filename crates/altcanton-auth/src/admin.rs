//! The synchronizer's admin token (issue #317's design, D10, stage A3).
//!
//! A synchronizer serves two things on `--listen`: its members' ordering service (the sequencer,
//! or the relay on a chain domain) and `TopologyAdmin`, which orders topology transactions the
//! synchronizer signs with the domain's topology key. Under `--auth` the admin service alone
//! requires a bearer token whose `sub` is one of the `--admin-user`s. The ordering service takes
//! none: members authenticate by their own signatures today, and by Canton's challenge once #387
//! builds it.
//!
//! **Derived from Canton**: the Admin API's authorization service "with user list", read
//! 2026-12-10 at
//! <https://docs.canton.network/global-synchronizer/reference/security-configuration.md>
//! (section "Configure authorization service with user list"): a JWT verifier of the same kinds as
//! the Ledger API's, a `users` list of `{ user-id, allowed-services }`, and users that need not
//! exist in any user store, "an arbitrary choice of the … operator". Here `allowed-services` is
//! fixed to the one admin service a synchronizer has, so the list is a list of ids.
//!
//! **Departures.** The default audience is ours, `https://daml.com/jwt/aud/synchronizer/<domain>`:
//! Canton's Admin API has no standard audience (the design, D10). Canton's privileged tokens
//! (`privileged = true`) are left out: with one admin service and no Ledger API, a privileged
//! token would grant exactly what a listed user holds. A scope-only token (Canton's
//! `daml_ledger_api` scope, which its Admin API requires when no target audience or scope is
//! configured) is not accepted: a token must name the audience, as on the participant (D2).
//!
//! **The codes are the participant's** (the design, D6, after Canton's Ledger API): a missing,
//! malformed, unverifiable or expired token is `UNAUTHENTICATED`; a good token whose user is not
//! on the list is `PERMISSION_DENIED`. A call that carries no token is refused and logged at INFO,
//! since anyone who reaches the port can cause one; a refused token, forged, expired, for another
//! audience or for a user not on the list, is logged at WARN.

use crate::jwt::{now_secs, Verifier};
use crate::layer::bearer;
use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tonic::Status;

/// The audience a synchronizer's admin tokens name by default (D10). Our own string, in the shape
/// of Canton's participant audience, since Canton's Admin API defines none.
pub fn synchronizer_audience(domain: &str) -> String {
    format!("https://daml.com/jwt/aud/synchronizer/{domain}")
}

/// Who may call the admin service: under `--auth none` anyone, as before; otherwise the holder of
/// a token the verifier accepts whose user is on the list. Cheap to clone.
#[derive(Clone, Debug)]
pub struct AdminAuth {
    mode: Option<(Arc<Verifier>, Arc<BTreeSet<String>>)>,
    /// The node whose admin service this is, the `node` field of every event it logs.
    node: Arc<str>,
}

impl AdminAuth {
    /// `--auth none`: every call passes and no token is read.
    pub fn open() -> AdminAuth { AdminAuth { mode: None, node: Arc::from("") } }

    /// Tokens checked by `verifier`, and only `users` admitted. An empty list admits nobody;
    /// the synchronizer's config refuses that before it gets here.
    pub fn users(verifier: Arc<Verifier>, users: impl IntoIterator<Item = String>) -> AdminAuth {
        AdminAuth { mode: Some((verifier, Arc::new(users.into_iter().collect()))), node: Arc::from("") }
    }

    /// The same check, logging as `node`.
    pub fn for_node(mut self, node: &str) -> AdminAuth {
        self.node = Arc::from(node);
        self
    }

    /// Whether tokens are checked at all.
    pub fn is_on(&self) -> bool { self.mode.is_some() }

    /// Check one call's metadata at `now` (seconds since the epoch). `Ok` with the user's id, or
    /// the empty string under `--auth none`.
    pub async fn check(&self, headers: &http::HeaderMap, now: i64) -> Result<String, Status> {
        let Some((verifier, users)) = &self.mode else { return Ok(String::new()) };
        let claims = verifier.verify(bearer(headers)?, now).await?;
        if !users.contains(&claims.user) {
            return Err(Status::permission_denied(format!(
                "user {:?} is not an --admin-user of this synchronizer", claims.user)));
        }
        Ok(claims.user)
    }

    /// `inner` behind this check. Wrap the admin service alone, never the whole server: the
    /// ordering service on the same port takes no token.
    pub fn wrap<S>(&self, inner: S) -> AdminTokenService<S> {
        AdminTokenService { inner, auth: self.clone() }
    }
}

/// [`AdminAuth::wrap`]'s service. It keeps the wrapped service's gRPC name, so a router serves
/// it under the same path.
#[derive(Clone, Debug)]
pub struct AdminTokenService<S> {
    inner: S,
    auth: AdminAuth,
}

impl<S: tonic::server::NamedService> tonic::server::NamedService for AdminTokenService<S> {
    const NAME: &'static str = S::NAME;
}

impl<S, B> tower_service::Service<http::Request<B>> for AdminTokenService<S>
where
    S: tower_service::Service<http::Request<B>, Response = http::Response<tonic::body::Body>> + Clone + Send + 'static,
    S::Future: Send + 'static,
    B: Send + 'static,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = Pin<Box<dyn Future<Output = Result<Self::Response, Self::Error>> + Send>>;

    fn poll_ready(&mut self, cx: &mut Context<'_>) -> Poll<Result<(), Self::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, request: http::Request<B>) -> Self::Future {
        // The clone that was polled ready serves this call; the fresh clone waits for the next.
        let clone = self.inner.clone();
        let mut inner = std::mem::replace(&mut self.inner, clone);
        let auth = self.auth.clone();
        Box::pin(async move {
            let carries_token = request.headers().contains_key(http::header::AUTHORIZATION);
            match auth.check(request.headers(), now_secs()).await {
                Ok(user) => {
                    if auth.is_on() {
                        tracing::info!(node = %auth.node, user = %user, path = %request.uri().path(),
                            "admin call authenticated");
                    }
                    inner.call(request).await
                }
                Err(status) => {
                    let path = request.uri().path();
                    if carries_token {
                        tracing::warn!(node = %auth.node, path, code = ?status.code(), reason = status.message(),
                            "admin call refused");
                    } else {
                        tracing::info!(node = %auth.node, path, code = ?status.code(), reason = status.message(),
                            "admin call refused");
                    }
                    Ok(status.into_http())
                }
            }
        })
    }
}
