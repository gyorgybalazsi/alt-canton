//! Who is calling, and what they may do (issue #317's design, D6, D8 and D9).
//!
//! `altcanton_auth::layer` verifies a call's token in front of every service. A handler then
//! asks the [`Guard`] for the [`Caller`]: under `--auth none` that is always
//! [`Caller::Wildcard`], and otherwise the token's user with the rights this participant's store
//! holds for it, read through a cache with Canton's 5 s expiry
//! (`UserManagementServiceConfig.cacheExpiryAfterWriteInSeconds`). The handler states what its
//! call needs and runs `altcanton_auth::rights::authorize`.
//!
//! **An unknown or deactivated user is `UNAUTHENTICATED`**, as Canton's `UserBasedClaimResolver`
//! answers both (read 2026-12-09 at `3694e3f`): the token was good, and names nobody who may call.
//! **Departure:** a store that fails while the user is read is `UNAVAILABLE`, where Canton's
//! resolver answers `UNAUTHENTICATED`: the client should retry, not fetch a new token.
//!
//! **A stream is re-checked** ([`watch`], D9): every [`Guard::recheck`] interval, and at the token's
//! `exp`, it ends with `PERMISSION_DENIED` once the user lost a right it needs, or with
//! `UNAUTHENTICATED` once the user is gone or deactivated or the token expired, as Canton's
//! `UserBasedOngoingAuthorization` and `Authorizer.stream` end theirs. We leave out Canton's
//! `tokenExpiryGracePeriodForStreams`: a client resumes a read stream from its last offset.

use altcanton_auth::jwt::now_secs;
use altcanton_auth::layer::Authenticated;
use altcanton_auth::rights::{authorize, expired, Caller, Need, Right};
use altcanton_store::SurrealStore;
use altcanton_view::reads::{EventFormat, UpdateFormat};
use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tonic::Status;

/// Canton's rights cache expiry, and its stream re-check interval.
pub const RIGHTS_TTL: Duration = Duration::from_secs(5);

/// The cache size past which an insert first drops expired entries.
const CACHE_SWEEP: usize = 1024;

/// A user's state as the cache keeps it: `None` when the store holds no such user.
type Entry = Option<(bool, BTreeSet<Right>)>;

/// The handlers' half of authentication: the mode, and the rights cache.
pub struct Guard {
    mode: Mode,
}

enum Mode {
    /// `--auth none`.
    Wildcard,
    Users {
        store: SurrealStore,
        cache: Mutex<HashMap<String, (Instant, Entry)>>,
        ttl: Duration,
        recheck: Duration,
        leeway: i64,
    },
}

fn store_status(e: impl std::fmt::Debug) -> Status {
    Status::unavailable(format!("the participant's user store failed: {e:?}"))
}

impl Guard {
    /// `--auth none`: every call is [`Caller::Wildcard`].
    pub fn wildcard() -> Guard { Guard { mode: Mode::Wildcard } }

    /// Users and rights read from `store`, with Canton's 5 s cache and re-check interval.
    /// `leeway` is the verifier's, for a stream's expiry check.
    pub fn users(store: SurrealStore, leeway: i64) -> Guard {
        Guard { mode: Mode::Users { store, cache: Mutex::new(HashMap::new()), ttl: RIGHTS_TTL,
            recheck: RIGHTS_TTL, leeway } }
    }

    /// The same guard with another cache expiry and stream re-check interval, so a test can
    /// watch a revocation end a stream in well under a second.
    pub fn with_intervals(mut self, ttl: Duration, recheck: Duration) -> Guard {
        if let Mode::Users { ttl: t, recheck: r, .. } = &mut self.mode {
            *t = ttl;
            *r = recheck;
        }
        self
    }

    /// Whether tokens are checked at all.
    pub fn is_on(&self) -> bool { matches!(self.mode, Mode::Users { .. }) }

    /// The caller of a request whose extensions the auth layer filled.
    pub async fn caller(&self, extensions: &tonic::Extensions) -> Result<Caller, Status> {
        let Mode::Users { .. } = &self.mode else { return Ok(Caller::Wildcard) };
        match extensions.get::<Authenticated>() {
            Some(Authenticated::Token(claims)) => self.resolve(&claims.user, claims.exp).await,
            // A server built without the layer, or with a layer that verifies nothing, while the
            // node expects tokens: refuse rather than let the call through unchecked.
            Some(Authenticated::Wildcard) | None =>
                Err(Status::unauthenticated("the call was not authenticated: this node requires a token")),
        }
    }

    /// The user's current state, through the cache.
    async fn resolve(&self, user: &str, expires: Option<i64>) -> Result<Caller, Status> {
        let Mode::Users { store, cache, ttl, .. } = &self.mode else { return Ok(Caller::Wildcard) };
        let cached = cache.lock().expect("not poisoned").get(user)
            .filter(|(at, _)| at.elapsed() < *ttl).map(|(_, e)| e.clone());
        let entry = match cached {
            Some(e) => e,
            None => {
                let read = altcanton_view::users::get_with_rights(store, user).await.map_err(store_status)?;
                let entry = match read {
                    None => None,
                    Some((u, rows)) => Some((u.is_deactivated, rows.iter()
                        .map(|(k, p)| Right::from_parts(k, p))
                        .collect::<Result<BTreeSet<_>, _>>().map_err(store_status)?)),
                };
                let mut cache = cache.lock().expect("not poisoned");
                // Entries past their expiry are dead weight, and an unknown `sub` adds one each.
                if cache.len() >= CACHE_SWEEP {
                    cache.retain(|_, (at, _)| at.elapsed() < *ttl);
                }
                cache.insert(user.to_string(), (Instant::now(), entry.clone()));
                entry
            }
        };
        match entry {
            None => Err(Status::unauthenticated(format!("user {user:?} does not exist on this participant"))),
            Some((true, _)) => Err(Status::unauthenticated(format!("user {user:?} is deactivated"))),
            Some((false, rights)) => Ok(Caller::User { id: user.to_string(), rights, expires }),
        }
    }

    /// Forget `user`'s cached state, after this node's own user service changed it, so the
    /// change takes effect here at once rather than within the cache's expiry.
    pub fn forget(&self, user: &str) {
        if let Mode::Users { cache, .. } = &self.mode {
            cache.lock().expect("not poisoned").remove(user);
        }
    }

    /// The caller, checked against `needs`.
    pub async fn authorize(&self, extensions: &tonic::Extensions, needs: &[Need]) -> Result<Caller, Status> {
        let caller = self.caller(extensions).await?;
        authorize(&caller, needs)?;
        Ok(caller)
    }

    /// The stream re-check interval, or `None` under `--auth none`.
    pub fn recheck(&self) -> Option<Duration> {
        match &self.mode { Mode::Wildcard => None, Mode::Users { recheck, .. } => Some(*recheck) }
    }

    /// Whether `caller` still holds `needs` now: its token unexpired, its user present and
    /// active, and each need held (D9).
    pub async fn still(&self, caller: &Caller, needs: &[Need]) -> Result<(), Status> {
        let (Mode::Users { leeway, .. }, Caller::User { id, expires, .. }) = (&self.mode, caller) else {
            return Ok(());
        };
        if expired(*expires, now_secs(), *leeway) {
            return Err(Status::unauthenticated("the token expired"));
        }
        authorize(&self.resolve(id, *expires).await?, needs)
    }

    /// When `caller`'s token expires on this node's clock, leeway included.
    fn expiry(&self, caller: &Caller) -> Option<i64> {
        match (&self.mode, caller) {
            (Mode::Users { leeway, .. }, Caller::User { expires: Some(e), .. }) => Some(e.saturating_add(*leeway)),
            _ => None,
        }
    }
}

/// What reading under `format` needs (Canton's `eventFormatClaims`): `CanReadAs` for every party
/// it names, and `CanReadAsAnyParty` when it reads for any party.
pub fn event_format_needs(format: &EventFormat) -> Vec<Need> {
    let mut needs: Vec<Need> = format.by_party.keys().map(|p| Need::ReadAs(p.0.clone())).collect();
    if format.any_party.is_some() { needs.push(Need::ReadAsAnyParty); }
    needs
}

/// The union over every event format an update format holds (Canton's `updateFormatClaims`).
pub fn update_format_needs(format: &UpdateFormat) -> Vec<Need> {
    let mut needs = Vec::new();
    if let Some(t) = &format.transactions { needs.extend(event_format_needs(&t.event_format)); }
    if let Some(r) = &format.reassignments { needs.extend(event_format_needs(r)); }
    needs.dedup();
    needs
}

/// Watch a running stream (D9): until `producer` finishes or the client goes, re-check `caller`
/// every interval and at its token's expiry; on a lapse, stop `producer` and end the stream
/// with the refusal. Under `--auth none` nothing is watched.
pub fn watch<T: Send + 'static>(guard: std::sync::Arc<Guard>, caller: Caller, needs: Vec<Need>,
    mut producer: JoinHandle<()>, tx: mpsc::Sender<Result<T, Status>>)
{
    let Some(every) = guard.recheck() else { return };
    if caller == Caller::Wildcard { return; }
    tokio::spawn(async move {
        loop {
            let mut wait = every;
            if let Some(at) = guard.expiry(&caller) {
                // Wake just after the second `exp` names begins, which `expired` counts as expired.
                let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as i64).unwrap_or(0);
                let left = at.saturating_mul(1000).saturating_sub(now_ms).max(0) as u64;
                wait = wait.min(Duration::from_millis(left + 1));
            }
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = &mut producer => return,
                _ = tx.closed() => { producer.abort(); return; }
            }
            if let Err(refused) = guard.still(&caller, &needs).await {
                producer.abort();
                // A client that stops reading must not hold this task forever: one interval to
                // take the refusal, then the stream just ends.
                let _ = tokio::time::timeout(every, tx.send(Err(refused))).await;
                return;
            }
        }
    });
}
