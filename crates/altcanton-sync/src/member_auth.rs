//! Issue #387: **the sequencer authenticates its members**, after Canton's
//! `MemberAuthenticationService` (`synchronizer/.../authentication/MemberAuthenticationService.scala`,
//! canton 3694e3f, read 2026-12-11).
//!
//! A member asks for a challenge, a 32-byte nonce, signs `member_auth_hash(domain, nonce)` with
//! its topology key, and gets an opaque 32-byte token for one hour. `Submit` requires the token and
//! refuses a `sender` other than its member; `Subscribe` requires it when the stream opens.
//!
//! **What follows Canton.**
//! - One nonce per member and key, handed to every caller until it is consumed or [`NONCE_TTL`]
//!   passes, and consumed only by a valid signature, so junk signatures cannot knock a member's
//!   nonce out (Canton's `fetchOrGenerateNonce` and its deferred `removeNonceIfMatches`). The
//!   signature is checked outside the state's lock, and the nonce taken only if it is still the
//!   one stored, as Canton's `removeNonceIfMatches` is.
//! - A member authenticates only while the topology holds it with a key (`isActive`); the
//!   standing is read again after the signature check, as Canton re-checks mid-flight.
//! - A token is dropped, and the member's streams closed, when the topology removes the member or
//!   replaces its key (`observed`, cases 8 and 9, and `invalidateMemberCallback`).
//! - Expired nonces and tokens are swept on a timer as well as on use (`expireNoncesAndTokens`).
//! - The token is random, kept in memory only, and lost with the process (Canton keeps it in
//!   memory too, `InMemoryMemberAuthenticationStore`).
//!
//! **What departs from it, and why.**
//! - **A running stream is not cut when its token expires.** Canton closes the subscription and
//!   the member resubscribes from its last counter; our delivery is live-only and a participant
//!   stops when its stream ends, so every participant would stop after an hour. A submit after
//!   expiry is refused, and the client authenticates again.
//! - **A candidate** (a name the topology has never held) may authenticate with the key its
//!   member transaction will name, and subscribe. Canton onboards a member before it connects and
//!   serves it the topology it missed (`DownloadTopologyStateForInit`); our delivery is live-only,
//!   so a participant must subscribe before the transaction that admits it is ordered, or it never
//!   folds it. The candidate's stream and tokens stay while the name is absent, become a member's
//!   once the topology admits the name under that key, and are dropped, stream closed, the moment
//!   it admits the name under any other key. A candidate may not submit. **A name the topology
//!   ever held is never a candidate again**, so removal cannot be undone by reconnecting. A
//!   candidate keeps one stream per name and key, and that stream ends when its token expires,
//!   because before admission the client can resubscribe. At most [`Limits::max_candidates`]
//!   live candidate nonces, tokens and streams each.
//! - **`Challenge` names the key and answers no fingerprints**: one key per member, so Canton's
//!   fingerprint hint and its key usage `SequencerAuthentication` have no counterpart.
//! - **A member holds at most [`MAX_TOKENS_PER_MEMBER`] tokens per key**, and a further
//!   authentication evicts its oldest. Canton keeps every token until it expires.
//! - **The token's lifetime is fixed at one hour**, not drawn from Canton's truncated exponential
//!   (`useExponentialRandomTokenExpiration`), which spreads reconnections out over a fleet.
//! - **No `Logout`**, and no member id beside the token: the token names its member.
//!
//! **What the tests cannot catch.** Revocation follows the mediator's fold, which runs beside the
//! sequencer's fan-out rather than inside it, so a member removed at sequence `s` may still be
//! delivered a few sequences after `s` before its stream closes. Canton's revocation is
//! asynchronous in the same way (`observed` runs after the topology processor).

use crate::sequencer::SYNCHRONIZER;
use crate::topology::SharedTopology;
use altcanton_model::{DomainId, PublicKey};
use altcanton_proto::crypto::{decode_present_key, decode_present_signature};
use altcanton_proto::{AuthenticateRequest, AuthenticateResponse, ChallengeRequest, ChallengeResponse,
    SequencedMessage, MEMBER_TOKEN_METADATA};
use altcanton_validation::signature::{member_auth_hash, verify};
use std::collections::{BTreeSet, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;
use tokio_stream::Stream;
use tonic::metadata::MetadataMap;
use tonic::{Request, Response, Status};

/// How long a nonce answers challenges before a fresh one replaces it: Canton's default
/// `nonce-expiration-interval`, 1 minute.
pub const NONCE_TTL: Duration = Duration::from_secs(60);
/// How long a token is valid: Canton's default `maximum-token-expiration-interval`, 1 hour.
pub const TOKEN_TTL: Duration = Duration::from_secs(3600);
/// Live candidate tokens, nonces and streams at most, each counted alone. A candidate costs the
/// synchronizer memory before anyone admitted it, so its number is bounded; a member's is
/// bounded by the topology.
pub const MAX_CANDIDATES: usize = 256;
/// Tokens one member holds at most under one key. A member that authenticates again past it
/// loses its oldest token under that key, so a loop of authentications cannot grow the map, and
/// an impostor candidate under another key cannot evict the real one's.
pub const MAX_TOKENS_PER_MEMBER: usize = 16;
/// How long a candidate's submit waits for the mediator to fold the transaction that admits
/// it. The participant folds the same transaction from its own stream, and may get there first.
pub const ADMISSION_WAIT: Duration = Duration::from_secs(5);
/// How often expired nonces, tokens and candidate streams are swept when nothing else happens.
pub const SWEEP_INTERVAL: Duration = Duration::from_secs(60);
/// The longest member name the authentication stores. Names are keys of every map here and are
/// logged, so an unbounded one is a memory attack; a participant id is far shorter.
pub const MAX_NAME_BYTES: usize = 255;

/// `--member-auth`: on by default. `Off` trusts every `sender` and `subscriber`, as before
/// issue #387, for tests that drive the sequencer with a bare client.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberAuthMode { On, Off }

impl MemberAuthMode {
    pub fn parse(s: &str) -> Result<MemberAuthMode, String> {
        match s {
            "on" => Ok(MemberAuthMode::On),
            "off" => Ok(MemberAuthMode::Off),
            other => Err(format!("--member-auth {other}: expected `on` or `off`")),
        }
    }
}

/// The bounds, separate so a test can shorten them.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub nonce_ttl: Duration,
    pub token_ttl: Duration,
    pub max_candidates: usize,
    pub max_tokens_per_member: usize,
    pub admission_wait: Duration,
    pub sweep_interval: Duration,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits { nonce_ttl: NONCE_TTL, token_ttl: TOKEN_TTL, max_candidates: MAX_CANDIDATES,
            max_tokens_per_member: MAX_TOKENS_PER_MEMBER, admission_wait: ADMISSION_WAIT,
            sweep_interval: SWEEP_INTERVAL }
    }
}

/// The authentication state, shared by the `SequencerAuthentication` service and the
/// `Sequencer` service. Cheap to clone.
#[derive(Clone)]
pub struct MemberAuth {
    inner: Arc<Inner>,
}

struct Inner {
    mode: MemberAuthMode,
    domain: DomainId,
    topology: SharedTopology,
    /// The mediator's name and [`SYNCHRONIZER`]: nobody authenticates as either over gRPC.
    /// Both order in-process, through the sequencer's handle.
    reserved: BTreeSet<String>,
    limits: Limits,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    /// Keyed by member and the key that will sign, so an impostor candidate's challenge never
    /// hands out, or consumes, the real one's nonce.
    nonces: HashMap<(String, PublicKey), Nonce>,
    tokens: HashMap<[u8; 32], Token>,
    streams: Vec<Subscription>,
}

struct Nonce {
    value: [u8; 32],
    expires: Instant,
    candidate: bool,
}

struct Token {
    member: String,
    key: PublicKey,
    issued: Instant,
    expires: Instant,
    /// Issued while the name was absent from the topology, and not admitted under `key` since.
    candidate: bool,
}

struct Subscription {
    member: String,
    key: PublicKey,
    candidate: bool,
    /// A candidate's stream ends here; a member's never does (see the module's departures).
    expires: Instant,
    /// Dropping it closes the stream.
    close: oneshot::Sender<()>,
}

/// Where a name stands in the topology once every fold so far takes effect.
#[derive(Debug, PartialEq, Eq)]
enum Standing {
    Member(PublicKey),
    /// A member admitted without a key, which cannot authenticate.
    Keyless,
    /// Never held by the topology: a candidate may claim it.
    Absent,
    /// Held once, and removed since.
    Removed,
}

/// What a token or a stream keeps, given where its member stands now.
#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Keep,
    /// A candidate's, admitted under its key: it is a member's from now on.
    Admit,
    Drop,
}

/// The rule revocation applies to a token or a stream issued under `key`.
fn judge(standing: &Standing, key: &PublicKey, candidate: bool) -> Verdict {
    match standing {
        Standing::Member(k) if k == key => if candidate { Verdict::Admit } else { Verdict::Keep },
        Standing::Absent if candidate => Verdict::Keep,
        // Removed, made keyless, or holding another key: Canton's cases 8 and 9.
        _ => Verdict::Drop,
    }
}

/// A name the authentication will store: not empty, at most [`MAX_NAME_BYTES`], no control
/// characters.
fn check_name(member: &str) -> Result<(), Status> {
    if member.is_empty() || member.len() > MAX_NAME_BYTES || member.chars().any(char::is_control) {
        return Err(Status::invalid_argument(format!(
            "a member name is 1 to {MAX_NAME_BYTES} bytes without control characters")));
    }
    Ok(())
}

fn random32() -> Result<[u8; 32], Status> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|e| Status::internal(format!("no randomness: {e}")))?;
    Ok(b)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn unhex32(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 || !s.is_ascii() {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, o) in out.iter_mut().enumerate() {
        *o = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

/// The token a call carries in [`MEMBER_TOKEN_METADATA`], as a header value.
pub fn token_header(token: &[u8]) -> String {
    hex(token)
}

fn wall_micros_in(d: Duration) -> i64 {
    altcanton_chain::wall_clock_micros().saturating_add(i64::try_from(d.as_micros()).unwrap_or(i64::MAX))
}

impl MemberAuth {
    /// The state for `domain`'s sequencer, whose mediator is `mediator`. **It reads `topology`**,
    /// which the mediator folds, and drops tokens and closes streams after every fold that
    /// removes a member or replaces its key, and on every sweep. Spawns that watcher, so it needs
    /// a runtime.
    pub fn new(mode: MemberAuthMode, domain: DomainId, mediator: &str, topology: SharedTopology, limits: Limits)
        -> MemberAuth
    {
        let reserved = [mediator.to_string(), SYNCHRONIZER.to_string()].into_iter().collect();
        let inner = Arc::new(Inner { mode, domain, topology, reserved, limits, state: Mutex::new(State::default()) });
        tokio::spawn(watch(Arc::downgrade(&inner), inner.topology.folds(), limits.sweep_interval));
        MemberAuth { inner }
    }

    pub fn mode(&self) -> MemberAuthMode { self.inner.mode }

    fn state(&self) -> MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn standing(&self, member: &str) -> Standing {
        standing_in(&self.inner.topology, member)
    }

    /// The name's checks that need no topology: its shape, and not a reserved name.
    fn check_claim(&self, member: &str) -> Result<(), Status> {
        check_name(member)?;
        if self.inner.reserved.contains(member) {
            return Err(Status::permission_denied(format!("{member} cannot be claimed over gRPC")));
        }
        Ok(())
    }

    /// The key a signature for `member` must verify under, and whether it would be a candidate's.
    /// A member names its topology key or none; a candidate must name one.
    fn resolve(&self, member: &str, key: Option<&PublicKey>) -> Result<(PublicKey, bool), Status> {
        match self.standing(member) {
            Standing::Member(k) => {
                if key.is_some_and(|key| key != &k) {
                    return Err(Status::permission_denied(format!("{member}'s topology key is not the key given")));
                }
                Ok((k, false))
            }
            Standing::Keyless => Err(Status::failed_precondition(format!(
                "{member} is a member without a key, and cannot authenticate"))),
            Standing::Removed => Err(Status::failed_precondition(format!(
                "{member} was removed from this domain, and a removed name cannot return as a candidate"))),
            Standing::Absent => match key {
                Some(k) => Ok((k.clone(), true)),
                None => Err(Status::invalid_argument(format!(
                    "{member} is not a member: name the key its member transaction will carry"))),
            },
        }
    }

    /// `Challenge`. `key` is the one the caller will sign with: a member may name its topology
    /// key or none, and a candidate must name the key it will be admitted under.
    pub fn challenge(&self, member: &str, key: Option<&PublicKey>) -> Result<ChallengeResponse, Status> {
        self.check_claim(member)?;
        let now = Instant::now();
        let mut state = self.state();
        let (verifying, candidate) = self.resolve(member, key)?;
        state.nonces.retain(|_, n| n.expires > now);
        let slot = (member.to_string(), verifying);
        if let Some(n) = state.nonces.get(&slot) {
            return Ok(ChallengeResponse { nonce: n.value.to_vec(), candidate });
        }
        if candidate && state.nonces.values().filter(|n| n.candidate).count() >= self.inner.limits.max_candidates {
            return Err(Status::resource_exhausted("too many candidates are authenticating"));
        }
        let value = random32()?;
        state.nonces.insert(slot, Nonce { value, expires: now + self.inner.limits.nonce_ttl, candidate });
        Ok(ChallengeResponse { nonce: value.to_vec(), candidate })
    }

    /// `Authenticate`. **The nonce is consumed only by a valid signature**, so a caller who
    /// sends junk cannot take a member's nonce away from it, and the signature is checked
    /// outside the lock every call takes.
    pub fn authenticate(&self, member: &str, nonce: &[u8], key: Option<&PublicKey>,
        signature: &altcanton_model::Signature) -> Result<AuthenticateResponse, Status>
    {
        self.check_claim(member)?;
        let (verifying, candidate) = self.resolve(member, key)?;
        let slot = (member.to_string(), verifying.clone());
        let value = {
            let now = Instant::now();
            let mut state = self.state();
            state.nonces.retain(|_, n| n.expires > now);
            match state.nonces.get(&slot) {
                Some(n) if n.value.as_slice() == nonce => n.value,
                Some(_) => return Err(Status::unauthenticated(format!("not {member}'s challenge"))),
                None => return Err(Status::unauthenticated(format!("no live challenge for {member} and this key"))),
            }
        };
        if !verify(&verifying, &member_auth_hash(&self.inner.domain, &value), signature) {
            tracing::info!(node = SYNCHRONIZER, member, candidate, "refused an authentication: bad signature");
            return Err(Status::unauthenticated(format!("the signature is not {member}'s over this challenge")));
        }
        let now = Instant::now();
        let mut state = self.state();
        // Mid-flight, as Canton re-checks: the topology may have moved while the signature was
        // checked, and the token must be issued against the standing as it is now.
        if self.resolve(member, key)? != (verifying.clone(), candidate) {
            return Err(Status::unauthenticated(format!("{member}'s standing changed: authenticate again")));
        }
        if !state.nonces.get(&slot).is_some_and(|n| n.value == value && n.expires > now) {
            return Err(Status::unauthenticated(format!("{member}'s challenge was consumed or expired")));
        }
        state.tokens.retain(|_, t| t.expires > now);
        if candidate && state.tokens.values().filter(|t| t.candidate).count() >= self.inner.limits.max_candidates {
            return Err(Status::resource_exhausted("too many candidates hold tokens"));
        }
        state.nonces.remove(&slot);
        let held: Vec<([u8; 32], Instant)> = state.tokens.iter()
            .filter(|(_, t)| t.member == member && t.key == verifying).map(|(k, t)| (*k, t.issued)).collect();
        if held.len() >= self.inner.limits.max_tokens_per_member
            && let Some((oldest, _)) = held.iter().min_by_key(|(_, issued)| *issued)
        {
            state.tokens.remove(oldest);
        }
        let token = random32()?;
        let ttl = self.inner.limits.token_ttl;
        state.tokens.insert(token, Token { member: member.to_string(), key: verifying, issued: now,
            expires: now + ttl, candidate });
        tracing::info!(node = SYNCHRONIZER, member, candidate, "authenticated a member");
        Ok(AuthenticateResponse { token: token.to_vec(), expires_at: wall_micros_in(ttl), candidate })
    }

    /// The live token `metadata` carries: its member, key, candidacy and expiry.
    fn token_of(&self, metadata: &MetadataMap) -> Result<(String, PublicKey, bool, Instant), Status> {
        let raw = metadata.get(MEMBER_TOKEN_METADATA)
            .ok_or_else(|| Status::unauthenticated(format!("no {MEMBER_TOKEN_METADATA}: authenticate first")))?;
        let token = raw.to_str().ok().and_then(unhex32)
            .ok_or_else(|| Status::unauthenticated(format!("{MEMBER_TOKEN_METADATA} is not 64 hex digits")))?;
        let state = self.state();
        match state.tokens.get(&token) {
            Some(t) if t.expires > Instant::now() => Ok((t.member.clone(), t.key.clone(), t.candidate, t.expires)),
            _ => Err(Status::unauthenticated("the token is unknown, expired or revoked: authenticate again")),
        }
    }

    /// May the caller submit as `sender`? A member's token, its own name, and its member still
    /// holding the key it authenticated with.
    pub async fn authorize_submit(&self, metadata: &MetadataMap, sender: &str) -> Result<(), Status> {
        if self.inner.mode == MemberAuthMode::Off {
            return Ok(());
        }
        let (member, key, candidate, _) = self.token_of(metadata)?;
        if member != sender {
            return Err(Status::permission_denied(format!("a token of {member} cannot submit as {sender}")));
        }
        // The mediator folds the admitting transaction beside the participant, which may submit
        // as soon as its own fold is done: a candidate waits a little for ours.
        let deadline = tokio::time::Instant::now() + self.inner.limits.admission_wait;
        let mut folds = self.inner.topology.folds();
        loop {
            // Judged against the topology as it stands, not only by the revocation the last fold
            // will cause: that runs in a task of its own, which may not have run yet.
            match self.standing(&member) {
                Standing::Member(k) if k == key => return Ok(()),
                Standing::Absent if candidate => {}
                _ => return Err(Status::unauthenticated("the token is revoked: authenticate again")),
            }
            match tokio::time::timeout_at(deadline, folds.changed()).await {
                Ok(Ok(())) => continue,
                _ => return Err(Status::permission_denied(format!(
                    "{member} is not a member yet: a candidate may subscribe but not submit"))),
            }
        }
    }

    /// May the caller subscribe as `subscriber`? Returns what closes the stream on revocation,
    /// or `None` with authentication off.
    pub fn authorize_subscribe(&self, metadata: &MetadataMap, subscriber: &str)
        -> Result<Option<oneshot::Receiver<()>>, Status>
    {
        if self.inner.mode == MemberAuthMode::Off {
            return Ok(None);
        }
        let (member, key, candidate, expires) = self.token_of(metadata)?;
        if member != subscriber {
            return Err(Status::permission_denied(format!("a token of {member} cannot subscribe as {subscriber}")));
        }
        let mut state = self.state();
        // Read under the lock, so a fold that lands after this read is judged by the watcher
        // against the subscription this registers.
        let candidate = match judge(&self.standing(&member), &key, candidate) {
            Verdict::Keep => candidate,
            Verdict::Admit => false,
            Verdict::Drop => return Err(Status::unauthenticated("the token is revoked: authenticate again")),
        };
        state.streams.retain(|s| !s.close.is_closed());
        if candidate {
            // One stream per candidate name and key: a new one replaces the old, whose sender
            // drops here and ends it.
            state.streams.retain(|s| !(s.candidate && s.member == member && s.key == key));
            if state.streams.iter().filter(|s| s.candidate).count() >= self.inner.limits.max_candidates {
                return Err(Status::resource_exhausted("too many candidates are subscribed"));
            }
        }
        let (close, closed) = oneshot::channel();
        state.streams.push(Subscription { member, key, candidate, expires, close });
        Ok(Some(closed))
    }
}

fn standing_in(topology: &SharedTopology, member: &str) -> Standing {
    let state = topology.read();
    match state.topology.member_key_latest(member) {
        Some(Some(k)) => Standing::Member(k),
        Some(None) => Standing::Keyless,
        None if state.topology.ever_member(member) => Standing::Removed,
        None => Standing::Absent,
    }
}

/// Apply the topology as it stands, and the clock, to every nonce, token and stream (Canton's
/// `observed` and `expireNoncesAndTokens`).
fn revalidate(inner: &Inner) {
    let now = Instant::now();
    let mut state = inner.state.lock().unwrap_or_else(|e| e.into_inner());
    state.nonces.retain(|_, n| n.expires > now);
    state.tokens.retain(|_, t| t.expires > now && match judge(&standing_in(&inner.topology, &t.member), &t.key, t.candidate) {
        Verdict::Keep => true,
        Verdict::Admit => { t.candidate = false; true }
        Verdict::Drop => {
            tracing::info!(node = SYNCHRONIZER, member = %t.member, "revoked a token: the member was removed or its key replaced");
            false
        }
    });
    state.streams.retain_mut(|s| {
        if s.close.is_closed() {
            return false;
        }
        match judge(&standing_in(&inner.topology, &s.member), &s.key, s.candidate) {
            Verdict::Keep if s.candidate && s.expires <= now => {
                tracing::info!(node = SYNCHRONIZER, member = %s.member,
                    "closed a candidate's subscription: its token expired before its admission");
                false
            }
            Verdict::Keep => true,
            Verdict::Admit => { s.candidate = false; true }
            Verdict::Drop => {
                tracing::info!(node = SYNCHRONIZER, member = %s.member,
                    "closed a subscription: the member was removed or its key replaced");
                false
            }
        }
    });
}

/// Revalidate after every fold and every sweep interval, until the state is dropped.
async fn watch(inner: Weak<Inner>, mut folds: tokio::sync::watch::Receiver<u64>, sweep: Duration) {
    let mut ticks = tokio::time::interval(sweep);
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            changed = folds.changed() => if changed.is_err() { return },
            _ = ticks.tick() => {}
        }
        let Some(inner) = inner.upgrade() else { return };
        revalidate(&inner);
    }
}

/// A subscription's deliveries, ended by an `unauthenticated` status when its member is removed
/// or its key replaced.
pub struct Closable<S> {
    inner: S,
    close: Option<oneshot::Receiver<()>>,
    closed: bool,
}

impl<S> Closable<S> {
    pub fn new(inner: S, close: Option<oneshot::Receiver<()>>) -> Closable<S> {
        Closable { inner, close, closed: false }
    }
}

impl<S: Stream<Item = SequencedMessage> + Unpin> Stream for Closable<S> {
    type Item = Result<SequencedMessage, Status>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        if self.closed {
            return Poll::Ready(None);
        }
        // Dropping the sender, which is all revocation does, completes the receiver.
        if let Some(close) = self.close.as_mut()
            && Pin::new(close).poll(cx).is_ready()
        {
            self.closed = true;
            return Poll::Ready(Some(Err(Status::unauthenticated(
                "this member was removed or its key replaced: the subscription is closed"))));
        }
        Pin::new(&mut self.inner).poll_next(cx).map(|m| m.map(Ok))
    }
}

/// The `SequencerAuthentication` service.
pub struct MemberAuthService {
    auth: MemberAuth,
}

impl MemberAuthService {
    pub fn new(auth: MemberAuth) -> MemberAuthService { MemberAuthService { auth } }
}

#[tonic::async_trait]
impl altcanton_proto::SequencerAuthentication for MemberAuthService {
    async fn challenge(&self, request: Request<ChallengeRequest>) -> Result<Response<ChallengeResponse>, Status> {
        let req = request.into_inner();
        let key = req.key.as_ref().map(|k| decode_present_key(k, "key"))
            .transpose().map_err(|e| Status::invalid_argument(format!("key: {e}")))?;
        self.auth.challenge(&req.member, key.as_ref()).map(Response::new)
    }

    async fn authenticate(&self, request: Request<AuthenticateRequest>)
        -> Result<Response<AuthenticateResponse>, Status>
    {
        let req = request.into_inner();
        let key = req.key.as_ref().map(|k| decode_present_key(k, "key"))
            .transpose().map_err(|e| Status::invalid_argument(format!("key: {e}")))?;
        let signature = req.signature.as_ref().ok_or_else(|| Status::invalid_argument("no signature"))?;
        let signature = decode_present_signature(signature, "signature")
            .map_err(|e| Status::invalid_argument(format!("signature: {e}")))?;
        self.auth.authenticate(&req.member, &req.nonce, key.as_ref(), &signature).map(Response::new)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(b: u8) -> PublicKey { PublicKey::ed25519([b; 32]) }

    /// The revocation rule, every arm: Canton's cases 8 and 9 and the candidate's three fates.
    #[test]
    fn revocation_keeps_admits_or_drops_by_standing() {
        let (a, b) = (key(1), key(2));
        assert_eq!(judge(&Standing::Member(a.clone()), &a, false), Verdict::Keep);
        assert_eq!(judge(&Standing::Member(a.clone()), &a, true), Verdict::Admit);
        assert_eq!(judge(&Standing::Member(b.clone()), &a, false), Verdict::Drop);
        assert_eq!(judge(&Standing::Member(b), &a, true), Verdict::Drop);
        assert_eq!(judge(&Standing::Absent, &a, true), Verdict::Keep);
        assert_eq!(judge(&Standing::Absent, &a, false), Verdict::Drop);
        assert_eq!(judge(&Standing::Keyless, &a, false), Verdict::Drop);
        assert_eq!(judge(&Standing::Keyless, &a, true), Verdict::Drop);
        // A removed name is never a candidate's again, even under the key it was removed with.
        assert_eq!(judge(&Standing::Removed, &a, true), Verdict::Drop);
        assert_eq!(judge(&Standing::Removed, &a, false), Verdict::Drop);
    }

    #[test]
    fn a_token_header_round_trips_and_refuses_anything_else() {
        let t = [0xabu8; 32];
        assert_eq!(unhex32(&token_header(&t)), Some(t));
        assert_eq!(unhex32(&"ab".repeat(31)), None);
        assert_eq!(unhex32(&"zz".repeat(32)), None);
        assert_eq!(unhex32(&"é".repeat(32)), None);
    }

    /// The bound sits exactly at [`MAX_NAME_BYTES`], counted in bytes, not characters.
    #[test]
    fn a_name_is_one_to_255_bytes_without_control_characters() {
        assert!(check_name("p").is_ok());
        assert!(check_name(&"a".repeat(MAX_NAME_BYTES)).is_ok());
        assert!(check_name(&"a".repeat(MAX_NAME_BYTES + 1)).is_err());
        assert!(check_name(&"é".repeat(128)).is_err(), "256 bytes in 128 characters");
        assert!(check_name("").is_err());
        assert!(check_name("p1\n").is_err());
        assert!(check_name("p1\u{7f}").is_err());
    }
}
