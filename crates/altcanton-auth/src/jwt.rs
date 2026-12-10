//! The bearer token: a JWT in Canton's audience-based format, and its verifiers (issue #317's
//! design, D2, D3 and D13).
//!
//! **Derived from Canton**, read 2026-12-09 at `digital-asset/canton` `3694e3f`:
//! `community/base/.../config/AuthServiceConfig.scala` (the verifier kinds),
//! `community/base/.../auth/AuthServiceJWT.scala` and `base/daml-jwt/.../AuthServiceJWTPayload.scala`
//! (`sub` is the user, `aud` names the participant), `base/daml-jwt/.../JwtVerifier.scala`
//! (`checkTokenLifeTime`: the time left to `exp` may not exceed the maximum lifetime, and with a
//! maximum set a token without `exp` is refused) and `JwksVerifier.scala` (a key set fetched from a
//! URL, cached, refetched for an unknown `kid`).
//!
//! **What a token carries.** Only standard claims (D13): `sub` names the participant's user,
//! `aud` must contain the target audience, and `exp` is required and at most
//! `--auth-max-token-lifetime` ahead, 24 h by default; `--auth-max-token-lifetime none` makes it
//! optional (Q8), as Canton's default is. `nbf` and `iat` must not lie in the future. Every other claim (`scope`, `azp`, `iss`,
//! `realm_access`) is ignored, so a plain Keycloak or Auth0 token works. We accept no scope-only
//! token and no custom-claims token (D2, D13).
//!
//! **The verifiers** (`--auth`, D3): `none` (Canton's `Wildcard`, the default),
//! `unsafe-hmac256=<secret file>`, `rs256-crt=<pem>`, `es256-crt=<pem>` and `jwks=<url>`. A `crt`
//! file holds a certificate, as Canton's does, or a bare public key.

use crate::rights::{check_user_id, expired};
use jsonwebtoken::jwk::{AlgorithmParameters, EllipticCurve, JwkSet};
use jsonwebtoken::{Algorithm, DecodingKey, Validation};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, RwLock};
use tonic::Status;

/// The audience a participant's tokens name by default (Canton's audience-based format,
/// `AuthServiceJWTPayload`'s `https://daml.com/jwt/aud/participant/<participant id>`).
pub fn participant_audience(participant: &str) -> String {
    format!("https://daml.com/jwt/aud/participant/{participant}")
}

/// How often a JWKS verifier refetches its key set, as Canton's `JwksVerifier` caches it.
pub const JWKS_REFRESH: Duration = Duration::from_secs(5 * 60);

/// The shortest time between two fetches a token's unknown `kid` causes, as Canton's
/// `minRefreshInterval`: without it, a caller sending tokens with random `kid`s makes this node
/// fetch the key set once per call.
pub const JWKS_MISS_INTERVAL: Duration = Duration::from_secs(10);

/// How long a key set stays usable without a successful fetch, as Canton's `cacheExpiration`,
/// "a safety catch for the case where a public key … is revoked": an identity server that stays
/// unreachable cannot keep a revoked key valid forever. Three refresh intervals, so one failed
/// refresh locks nobody out.
pub const JWKS_EXPIRY: Duration = Duration::from_secs(3 * 5 * 60);

/// What `--auth` names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthKind {
    /// Canton's `Wildcard`: no token is read, and every call holds every right.
    None,
    /// A shared secret, "for testing only", as Canton's `unsafe-jwt-hmac-256` says.
    UnsafeHmac256(PathBuf),
    Rs256Crt(PathBuf),
    Es256Crt(PathBuf),
    Jwks(String),
}

impl AuthKind {
    /// `--auth`'s value.
    pub fn parse(raw: &str) -> Result<AuthKind, String> {
        if raw == "none" { return Ok(AuthKind::None); }
        let (kind, value) = raw.split_once('=').ok_or_else(|| format!(
            "--auth {raw}: expected none, unsafe-hmac256=<secret file>, rs256-crt=<pem>, es256-crt=<pem> \
             or jwks=<url>"))?;
        if value.is_empty() { return Err(format!("--auth {kind}= needs a value")); }
        match kind {
            "unsafe-hmac256" => Ok(AuthKind::UnsafeHmac256(value.into())),
            "rs256-crt" => Ok(AuthKind::Rs256Crt(value.into())),
            "es256-crt" => Ok(AuthKind::Es256Crt(value.into())),
            "jwks" => {
                // Keys fetched in clear could be replaced by anyone on the path, so only a
                // loopback identity server may be plain http.
                let loopback = ["http://127.0.0.1", "http://localhost", "http://[::1]"].iter()
                    .any(|p| value.strip_prefix(p).is_some_and(|rest| rest.is_empty() || rest.starts_with([':', '/'])));
                if !value.starts_with("https://") && !loopback {
                    return Err(format!("--auth jwks={value}: the key set URL must be https:// (plain http only on loopback)"));
                }
                Ok(AuthKind::Jwks(value.to_string()))
            }
            other => Err(format!("--auth: unknown verifier {other:?}")),
        }
    }
}

/// The `--auth*` flags as read, before anything is loaded. The node's own config parser hands
/// every argument here first, as it does with [`crate::tls::ServerTlsFlags`].
#[derive(Clone, Debug)]
pub struct AuthFlags {
    pub kind: AuthKind,
    pub target_audience: Option<String>,
    /// `--auth-max-token-lifetime <seconds>|none`: `exp` is required, and may lie at most this far
    /// ahead (Canton's `max-token-lifetime`). [`TokenLifetime::Default`] when the flag is absent.
    pub max_token_lifetime: TokenLifetime,
    /// `--auth-leeway <seconds>`: tolerated clock skew (Canton's `jwt-timestamp-leeway`).
    pub leeway: u64,
}

impl Default for AuthFlags {
    fn default() -> Self {
        AuthFlags { kind: AuthKind::None, target_audience: None, max_token_lifetime: TokenLifetime::Default, leeway: 0 }
    }
}

/// The longest a token may live when `--auth-max-token-lifetime` is not given: 24 h. **A
/// departure**: Canton sets no maximum by default, so a token minted without `exp` never expires
/// there (György, 2026-12-10). Keycloak and Auth0 tokens carry `exp` well inside it.
pub const DEFAULT_MAX_TOKEN_LIFETIME: u64 = 24 * 60 * 60;

/// `--auth-max-token-lifetime`'s three states.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenLifetime {
    /// Not given: [`DEFAULT_MAX_TOKEN_LIFETIME`].
    Default,
    /// `none`: no maximum, and `exp` optional (Q8), as Canton's default.
    Unbounded,
    /// At most this many seconds.
    Max(u64),
}

impl TokenLifetime {
    /// The maximum in seconds, or `None` for no maximum.
    pub fn seconds(self) -> Option<u64> {
        match self {
            TokenLifetime::Default => Some(DEFAULT_MAX_TOKEN_LIFETIME),
            TokenLifetime::Unbounded => None,
            TokenLifetime::Max(s) => Some(s),
        }
    }
}

impl AuthFlags {
    /// Consume `arg` (and its value) if it is an `--auth*` flag.
    pub fn parse_arg(&mut self, arg: &str, rest: &mut impl Iterator<Item = String>) -> Result<bool, String> {
        let mut value = || rest.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg {
            "--auth" => self.kind = AuthKind::parse(&value()?)?,
            "--auth-target-audience" => {
                let v = value()?;
                if v.is_empty() { return Err("--auth-target-audience must not be empty".into()); }
                self.target_audience = Some(v);
            }
            "--auth-max-token-lifetime" => {
                let v = value()?;
                self.max_token_lifetime = if v == "none" {
                    TokenLifetime::Unbounded
                } else {
                    let secs: u64 = v.parse().map_err(|_| format!(
                        "--auth-max-token-lifetime: not a number of seconds, nor none: {v}"))?;
                    if secs == 0 { return Err("--auth-max-token-lifetime must be above 0".into()); }
                    TokenLifetime::Max(secs)
                };
            }
            "--auth-leeway" => {
                let v = value()?;
                self.leeway = v.parse().map_err(|_| format!("--auth-leeway: not a number of seconds: {v}"))?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Whether any flag beyond `--auth none` was given, which needs a verifier to mean anything.
    pub fn tuning_without_verifier(&self) -> bool {
        self.kind == AuthKind::None
            && (self.target_audience.is_some() || self.max_token_lifetime != TokenLifetime::Default
                || self.leeway != 0)
    }

    /// The verifier, loaded, or `None` under `--auth none`. `default_audience` applies when
    /// `--auth-target-audience` is not given. A JWKS verifier fetches its keys here, so a wrong URL
    /// stops the node at startup, and starts its refresh task.
    pub async fn load(&self, default_audience: String) -> Result<Option<Arc<Verifier>>, String> {
        if self.tuning_without_verifier() {
            return Err("--auth-target-audience, --auth-max-token-lifetime and --auth-leeway need --auth".into());
        }
        let keys = match &self.kind {
            AuthKind::None => return Ok(None),
            AuthKind::UnsafeHmac256(path) => {
                let raw = std::fs::read(path).map_err(|e| format!("--auth unsafe-hmac256={}: {e}", path.display()))?;
                // A file written by `echo` ends in a newline that is not part of the secret.
                let secret = raw.strip_suffix(b"\n").unwrap_or(&raw);
                let secret = secret.strip_suffix(b"\r").unwrap_or(secret);
                if secret.len() < 32 && !secret.is_empty() {
                    tracing::warn!(file = %path.display(), bytes = secret.len(),
                        "the --auth unsafe-hmac256 secret is shorter than 32 bytes; anyone who guesses it can mint tokens");
                }
                if secret.is_empty() {
                    return Err(format!("--auth unsafe-hmac256={}: the secret is empty", path.display()));
                }
                Keys::Static(DecodingKey::from_secret(secret)
                    .map_err(|e| format!("--auth unsafe-hmac256={}: {e}", path.display()))?, Algorithm::HS256)
            }
            AuthKind::Rs256Crt(path) => {
                let pem = std::fs::read(path).map_err(|e| format!("--auth rs256-crt={}: {e}", path.display()))?;
                Keys::Static(DecodingKey::from_rsa_pem(&pem)
                    .map_err(|e| format!("--auth rs256-crt={}: not an RSA certificate or key: {e}", path.display()))?,
                    Algorithm::RS256)
            }
            AuthKind::Es256Crt(path) => {
                let pem = std::fs::read(path).map_err(|e| format!("--auth es256-crt={}: {e}", path.display()))?;
                Keys::Static(DecodingKey::from_ec_pem(&pem)
                    .map_err(|e| format!("--auth es256-crt={}: not an EC certificate or key: {e}", path.display()))?,
                    Algorithm::ES256)
            }
            AuthKind::Jwks(url) => {
                let jwks = Arc::new(Jwks::new(url.clone()));
                jwks.refresh().await.map_err(|e| format!("--auth jwks={url}: {e}"))?;
                tokio::spawn(Jwks::refresh_every(Arc::downgrade(&jwks), JWKS_REFRESH));
                Keys::Jwks(jwks)
            }
        };
        Ok(Some(Arc::new(Verifier {
            keys,
            audience: self.target_audience.clone().unwrap_or(default_audience),
            max_token_lifetime: self.max_token_lifetime.seconds().map(|s| s as i64),
            leeway: self.leeway as i64,
        })))
    }
}

/// What a verified token says (D2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Claims {
    /// `sub`: the participant's user id.
    pub user: String,
    /// `exp`, seconds since the epoch, when present.
    pub exp: Option<i64>,
}

enum Keys {
    Static(DecodingKey, Algorithm),
    Jwks(Arc<Jwks>),
}

/// A token an `--auth unsafe-hmac256` verifier over the same `secret` accepts: HS256, `sub` =
/// `user`, `aud` = `audience`, and `exp` when given. For demos and `just token` (issue #317's
/// design, section 6): anyone who holds the secret can mint any user's token, which is why the
/// verifier's name says `unsafe`, as Canton's does.
pub fn mint_unsafe_hmac256(secret: &[u8], user: &str, audience: &str, exp: Option<i64>) -> Result<String, String> {
    #[derive(serde::Serialize)]
    struct Minted<'a> {
        sub: &'a str,
        aud: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        exp: Option<i64>,
    }
    let key = jsonwebtoken::EncodingKey::from_secret(secret).map_err(|_| "the secret is empty".to_string())?;
    jsonwebtoken::encode(&jsonwebtoken::Header::new(Algorithm::HS256), &Minted { sub: user, aud: audience, exp }, &key)
        .map_err(|e| e.to_string())
}

/// A loaded verifier: its keys, the audience it requires, and its lifetime rules.
pub struct Verifier {
    keys: Keys,
    audience: String,
    max_token_lifetime: Option<i64>,
    leeway: i64,
}

impl std::fmt::Debug for Verifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Verifier").field("audience", &self.audience)
            .field("max_token_lifetime", &self.max_token_lifetime).field("leeway", &self.leeway)
            .finish_non_exhaustive()
    }
}

/// Seconds since the Unix epoch, on this node's clock.
pub fn now_secs() -> i64 {
    // A clock before 1970 would make every token unexpired; stop rather than accept them.
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
        .expect("the system clock reads after 1970").as_secs() as i64
}

fn unauthenticated(why: impl std::fmt::Display) -> Status {
    Status::unauthenticated(format!("the token was refused: {why}"))
}

#[derive(serde::Deserialize)]
struct Payload {
    sub: Option<String>,
    exp: Option<i64>,
    nbf: Option<i64>,
    iat: Option<i64>,
}

impl Verifier {
    /// A verifier over one fixed key, for a test that mints its own tokens.
    #[cfg(feature = "testing")]
    pub fn hmac_for_tests(secret: &[u8], audience: &str) -> Verifier {
        Verifier { keys: Keys::Static(DecodingKey::from_secret(secret).expect("a test secret is not empty"),
            Algorithm::HS256),
            audience: audience.to_string(), max_token_lifetime: None, leeway: 0 }
    }

    /// A token [`Verifier::hmac_for_tests`] over the same `secret` accepts: [`mint_unsafe_hmac256`].
    #[cfg(feature = "testing")]
    pub fn hmac_token_for_tests(secret: &[u8], user: &str, audience: &str, exp: Option<i64>) -> String {
        mint_unsafe_hmac256(secret, user, audience, exp).expect("a test secret is not empty")
    }

    /// The leeway a stream's expiry check applies (D9).
    pub fn leeway(&self) -> i64 { self.leeway }

    /// The audience every token must name.
    pub fn audience(&self) -> &str { &self.audience }

    /// Verify `token` at `now` (seconds since the epoch): its signature, its audience, its expiry
    /// and its lifetime, and that `sub` is a user id. Every refusal is `UNAUTHENTICATED`, as
    /// Canton's are.
    pub async fn verify(&self, token: &str, now: i64) -> Result<Claims, Status> {
        let (key, algorithm) = match &self.keys {
            Keys::Static(key, alg) => (key.clone(), *alg),
            Keys::Jwks(jwks) => {
                let header = jsonwebtoken::decode_header(token).map_err(unauthenticated)?;
                let kid = header.kid.ok_or_else(|| unauthenticated("its header names no kid, and the key set needs one"))?;
                let (key, alg) = jwks.key(&kid).await.map_err(unauthenticated)?;
                if header.alg != alg {
                    return Err(unauthenticated(format!("it is signed {:?}, and key {kid} is {alg:?}", header.alg)));
                }
                (key, alg)
            }
        };
        let mut validation = Validation::new(algorithm);
        // Expiry is Canton's boundary (`notExpired`), not the library's, which keeps a token valid
        // through the second its `exp` names. Checked below with `expired`.
        validation.validate_exp = false;
        validation.required_spec_claims = HashSet::from(["sub".to_string(), "aud".to_string()]);
        validation.set_audience(&[self.audience.as_str()]);
        let data = jsonwebtoken::decode::<Payload>(token, &key, &validation).map_err(unauthenticated)?;
        let Payload { sub, exp, nbf, iat } = data.claims;
        let user = sub.ok_or_else(|| unauthenticated("it has no sub"))?;
        check_user_id(&user).map_err(unauthenticated)?;
        // `nbf` and `iat`, when present, within the leeway, as Canton's verifier (auth0's
        // java-jwt) checks them, against the same clock as `exp`: a token not yet valid, or
        // issued in the future, is refused.
        if let Some(nbf) = nbf
            && now.saturating_add(self.leeway) < nbf
        {
            return Err(unauthenticated(format!("it is not valid before {nbf}")));
        }
        if let Some(iat) = iat
            && now.saturating_add(self.leeway) < iat
        {
            return Err(unauthenticated(format!("it was issued in the future, at {iat}")));
        }
        if expired(exp, now, self.leeway) {
            return Err(unauthenticated(format!("it expired at {}", exp.unwrap_or_default())));
        }
        if let Some(max) = self.max_token_lifetime {
            let exp = exp.ok_or_else(|| unauthenticated("it has no exp, and this node requires one"))?;
            if exp.saturating_sub(now) > max {
                return Err(unauthenticated(format!("its lifetime ({} s left) is longer than the {max} s allowed",
                    exp.saturating_sub(now))));
            }
        }
        Ok(Claims { user, exp })
    }
}

/// A key set fetched from a URL (`--auth jwks=<url>`, Q1), as Keycloak and Auth0 publish theirs.
pub struct Jwks {
    url: String,
    client: reqwest::Client,
    keys: RwLock<HashMap<String, (DecodingKey, Algorithm)>>,
    /// When an unknown `kid` last caused a fetch.
    last_miss: Mutex<Option<Instant>>,
    /// When the key set was last fetched successfully.
    fetched: std::sync::Mutex<Option<Instant>>,
}

impl Jwks {
    fn new(url: String) -> Jwks {
        Jwks { url, client: reqwest::Client::builder().timeout(Duration::from_secs(10)).build()
            .expect("a default reqwest client builds"), keys: RwLock::new(HashMap::new()), last_miss: Mutex::new(None),
            fetched: std::sync::Mutex::new(None) }
    }

    /// Fetch the key set and replace the cached one. Keys this node cannot use (another
    /// algorithm, no `kid`) are skipped; a set with none it can use is an error.
    async fn refresh(&self) -> Result<(), String> {
        let set: JwkSet = self.client.get(&self.url).send().await.map_err(|e| e.to_string())?
            .error_for_status().map_err(|e| e.to_string())?
            .json().await.map_err(|e| format!("not a JWK set: {e}"))?;
        let mut keys = HashMap::new();
        for jwk in &set.keys {
            let Some(kid) = jwk.common.key_id.clone() else { continue };
            let alg = match &jwk.algorithm {
                AlgorithmParameters::RSA(_) => Algorithm::RS256,
                AlgorithmParameters::EllipticCurve(ec) if ec.curve == EllipticCurve::P256 => Algorithm::ES256,
                _ => continue,
            };
            // A key that declares another algorithm than its type implies is not ours to use.
            if let Some(declared) = jwk.common.key_algorithm
                && format!("{declared:?}") != format!("{alg:?}")
            {
                continue;
            }
            let Ok(key) = DecodingKey::from_jwk(jwk) else { continue };
            keys.insert(kid, (key, alg));
        }
        if keys.is_empty() {
            return Err("the key set holds no RS256 or ES256 key with a kid".into());
        }
        *self.keys.write().await = keys;
        *self.fetched.lock().expect("not poisoned") = Some(Instant::now());
        Ok(())
    }

    async fn refresh_every(this: std::sync::Weak<Jwks>, every: Duration) {
        loop {
            tokio::time::sleep(every).await;
            let Some(jwks) = this.upgrade() else { return };
            if let Err(e) = jwks.refresh().await {
                // The old keys stay: an identity server that is briefly down must not lock
                // every user out.
                tracing::warn!(url = %jwks.url, error = %e, "the JWKS refresh failed; keeping the previous keys");
            }
        }
    }

    /// The key `kid` names, fetching the set again once when it is unknown, at most once per
    /// [`JWKS_MISS_INTERVAL`].
    async fn key(&self, kid: &str) -> Result<(DecodingKey, Algorithm), String> {
        self.key_within(kid, JWKS_EXPIRY).await
    }

    /// [`Self::key`], with the key set usable for `expiry` after its last successful fetch.
    async fn key_within(&self, kid: &str, expiry: Duration) -> Result<(DecodingKey, Algorithm), String> {
        let fresh = || self.fetched.lock().expect("not poisoned").is_some_and(|t| t.elapsed() < expiry);
        if !fresh() {
            // Expired: one fetch, rate-limited as a miss, and no key until it succeeds.
            let mut last = self.last_miss.lock().await;
            if !fresh() && last.is_none_or(|t| t.elapsed() >= JWKS_MISS_INTERVAL) {
                *last = Some(Instant::now());
                if let Err(e) = self.refresh().await {
                    tracing::warn!(url = %self.url, error = %e, "the JWKS fetch failed");
                }
            }
            if !fresh() {
                return Err(format!("the key set has not been fetched for {} s", expiry.as_secs()));
            }
        }
        if let Some(k) = self.keys.read().await.get(kid) { return Ok(k.clone()); }
        {
            let mut last = self.last_miss.lock().await;
            // Another caller may have fetched it while this one waited for the lock.
            if let Some(k) = self.keys.read().await.get(kid) { return Ok(k.clone()); }
            if last.is_some_and(|t| t.elapsed() < JWKS_MISS_INTERVAL) {
                return Err(format!("key {kid} is not in the key set"));
            }
            *last = Some(Instant::now());
            self.refresh().await?;
        }
        self.keys.read().await.get(kid).cloned().ok_or_else(|| format!("key {kid} is not in the key set"))
    }
}
