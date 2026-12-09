//! The auth layer in front of a node's gRPC services (issue #317's design, D8).
//!
//! **A tower layer, not a tonic interceptor**, because a JWKS verifier may have to fetch keys,
//! and an interceptor cannot await. It reads `authorization: Bearer <token>`, verifies it, and
//! puts the [`Authenticated`] result in the request's extensions, where the handler reads it;
//! a call without a valid token is answered `UNAUTHENTICATED` before any service sees it. A
//! service added to the server later is behind the layer too, so no call can forget it.
//!
//! The layer only authenticates. Each handler then reads the user's rights and runs
//! [`crate::rights::authorize`], because only the handler knows which parties a request names.

use crate::jwt::{now_secs, Claims, Verifier};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tonic::Status;

/// What the layer established about a call, in its extensions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Authenticated {
    /// `--auth none`: no token is read.
    Wildcard,
    /// A verified token.
    Token(Claims),
}

/// The layer. With no verifier (`--auth none`) it marks every call [`Authenticated::Wildcard`].
#[derive(Clone, Debug)]
pub struct AuthLayer {
    verifier: Option<Arc<Verifier>>,
}

impl AuthLayer {
    pub fn new(verifier: Option<Arc<Verifier>>) -> AuthLayer { AuthLayer { verifier } }
}

impl<S> tower_layer::Layer<S> for AuthLayer {
    type Service = AuthService<S>;
    fn layer(&self, inner: S) -> AuthService<S> { AuthService { inner, verifier: self.verifier.clone() } }
}

/// [`AuthLayer`]'s service.
#[derive(Clone, Debug)]
pub struct AuthService<S> {
    inner: S,
    verifier: Option<Arc<Verifier>>,
}

/// The token a call carries, or why it carries none that can be read.
pub fn bearer(headers: &http::HeaderMap) -> Result<&str, Status> {
    let value = headers.get(http::header::AUTHORIZATION)
        .ok_or_else(|| Status::unauthenticated("the call carries no authorization: Bearer <token> metadata"))?;
    let value = value.to_str().map_err(|_| Status::unauthenticated("the authorization metadata is not text"))?;
    // The scheme is case-insensitive (RFC 7235).
    let token = value.get(..7).filter(|scheme| scheme.eq_ignore_ascii_case("bearer ")).map(|_| &value[7..])
        .ok_or_else(|| Status::unauthenticated("the authorization metadata is not Bearer <token>"))?;
    Ok(token.trim())
}

impl<S, B> tower_service::Service<http::Request<B>> for AuthService<S>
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

    fn call(&mut self, mut request: http::Request<B>) -> Self::Future {
        // The clone that was polled ready serves this call; the fresh clone waits for the next.
        let clone = self.inner.clone();
        let mut inner = std::mem::replace(&mut self.inner, clone);
        let verifier = self.verifier.clone();
        Box::pin(async move {
            let authenticated = match &verifier {
                None => Ok(Authenticated::Wildcard),
                Some(v) => match bearer(request.headers()) {
                    Ok(token) => v.verify(token, now_secs()).await.map(Authenticated::Token),
                    Err(e) => Err(e),
                },
            };
            match authenticated {
                Ok(a) => {
                    request.extensions_mut().insert(a);
                    inner.call(request).await
                }
                Err(status) => Ok(status.into_http()),
            }
        })
    }
}

/// A client's bearer token (D2), put on every call as `authorization: Bearer <token>`. It is an
/// interceptor too, for a client built with `with_interceptor`.
#[derive(Clone)]
pub struct Bearer(tonic::metadata::MetadataValue<tonic::metadata::Ascii>);

impl std::fmt::Debug for Bearer {
    // Never print the token itself.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str("Bearer(..)") }
}

impl Bearer {
    pub fn new(token: &str) -> Result<Bearer, String> {
        let token = token.trim();
        if token.is_empty() { return Err("the token is empty".into()); }
        format!("Bearer {token}").parse().map(Bearer).map_err(|_| "the token is not printable ASCII".to_string())
    }

    /// The token in `path`, as `--token-file` names it; surrounding whitespace is ignored.
    pub fn from_file(path: &std::path::Path) -> Result<Bearer, String> {
        let raw = std::fs::read_to_string(path).map_err(|e| format!("--token-file {}: {e}", path.display()))?;
        Bearer::new(&raw).map_err(|e| format!("--token-file {}: {e}", path.display()))
    }

    /// Put the token on one request.
    pub fn apply<T>(&self, request: &mut tonic::Request<T>) {
        request.metadata_mut().insert("authorization", self.0.clone());
    }

    /// `message` as a request carrying the token, or none.
    pub fn request<T>(token: Option<&Bearer>, message: T) -> tonic::Request<T> {
        let mut r = tonic::Request::new(message);
        if let Some(t) = token { t.apply(&mut r); }
        r
    }
}

impl tonic::service::Interceptor for Bearer {
    fn call(&mut self, mut request: tonic::Request<()>) -> Result<tonic::Request<()>, Status> {
        self.apply(&mut request);
        Ok(request)
    }
}
