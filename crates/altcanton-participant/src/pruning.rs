//! #254's `PruningService` on the wire: the gate (`altcanton_view::prune`, stage P1),
//! Canton's `GetSafePruningOffset`, the no-wait list, and `Prune` itself (stage P2).
//!
//! **Served on `--listen`, beside the Ledger API, and under `--auth` every call needs
//! `ParticipantAdmin`** (issue #415), as Canton's `ParticipantPruningServiceAuthorization` asks
//! `RequiredClaim.Admin` for `Prune` (read 2026-12-10 at `3694e3f`). Canton serves the gate and
//! the no-wait calls on its Admin API, which a user's rights do not reach; here they sit beside
//! `Prune` and take the same right. Under `--auth none` every caller may call, as before. An entry
//! in the no-wait list gives up non-repudiation with that peer, so an operator should read the
//! list (`GetNoWaitCommitmentsFrom`) before a first prune.
//!
//! **A prune** (design section 6) checks the gate, deletes in batches of
//! `--pruning-batch-size` offsets (`altcanton_view::prune::prune`), and then hands the apply
//! worker the commitment step, which only the worker may run because it owns the periods
//! (section 6.3). One prune runs at a time; a second fails `FAILED_PRECONDITION`,
//! `PARTICIPANT_PRUNING_IN_PROGRESS`, as Canton's does.
//!
//! **Departures from Canton's calls**, besides the times and offsets being microseconds and
//! this participant's offsets: a duplicate id in a no-wait call is accepted (the write is
//! idempotent) where Canton refuses it, and any non-empty participant id is taken as it is;
//! `GetNoWaitCommitmentsFrom` reports as not ignored the peers this node keeps commitment
//! periods for, plus every pair the request names on both sides, where Canton reports every
//! counter-participant it knows; `GetSafePruningOffset` answers none for a `ledger_end` at or
//! below 0 rather than refusing it.
//!
//! **Each call folds the stored topology of every domain no `--domain` names**, to read its
//! tolerance. That is a store read per call, which a manual call can afford; P3's schedule may
//! want it cached.

use crate::auth::Guard;
use crate::run::{PruneCommitments, PruneControl};
use crate::topology::{Topologies, LATEST};
use altcanton_auth::rights::Need;
use altcanton_model::{DomainId, Topology};
use altcanton_proto::pruning as pb;
use altcanton_validation::commitment::SafeToPrune;
use altcanton_view::prune::{self, GateParams, Refusal};
use altcanton_view::ParticipantStore;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::Duration;
use tonic::{Request, Response, Status};

fn store_status(e: altcanton_validation::StoreError) -> Status {
    Status::unavailable(format!("the participant's store failed: {e:?}"))
}

/// Canton's `SafeToPruneCommitmentState`; unset reads as `MATCH`.
pub fn safe_state_of(state: Option<i32>) -> Result<SafeToPrune, Status> {
    use pb::SafeToPruneCommitmentState as S;
    match state.map(S::try_from) {
        None | Some(Ok(S::Unspecified)) | Some(Ok(S::Match)) => Ok(SafeToPrune::Match),
        Some(Ok(S::MatchMismatch)) => Ok(SafeToPrune::MatchMismatch),
        Some(Ok(S::All)) => Ok(SafeToPrune::All),
        Some(Err(_)) => Err(Status::invalid_argument(format!(
            "unknown counter_participants_commitments_state {}", state.unwrap_or_default()))),
    }
}

/// A refused prune: `FAILED_PRECONDITION`, as Canton's `LedgerPruningOffsetUnsafeToPrune`,
/// with the domain, the bound and the largest safe offset in the message and in the
/// metadata.
pub fn refusal_status(r: &Refusal) -> Status {
    use tonic_types::{ErrorDetails, StatusExt};
    let mut context = Vec::new();
    if let Some(d) = &r.domain { context.push(("domain", d.as_str().to_string())); }
    context.push(("bound", r.bound.name().to_string()));
    context.push(("largest_safe_offset", r.largest_safe.to_string()));
    let info: std::collections::HashMap<String, String> =
        context.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
    let mut s = Status::with_error_details(tonic::Code::FailedPrecondition, r.to_string(),
        ErrorDetails::with_error_info("UNSAFE_TO_PRUNE", "altcanton", info));
    let m = s.metadata_mut();
    for (k, v) in &context {
        if let Ok(v) = v.parse() { m.insert(*k, v); }
    }
    s
}

fn domains_of(ids: &[String]) -> Result<Vec<DomainId>, Status> {
    ids.iter().map(|d| DomainId::new(d.clone())
        .map_err(|e| Status::invalid_argument(format!("synchronizer id {d:?}: {e}")))).collect()
}

fn participants_of(ids: &[String]) -> Result<Vec<String>, Status> {
    if let Some(p) = ids.iter().find(|p| p.is_empty()) {
        return Err(Status::invalid_argument(format!("counter-participant id {p:?} is empty")));
    }
    Ok(ids.to_vec())
}

/// Groups `(domain, participant)` pairs by participant, as Canton's `WaitCommitmentsSetup`.
fn setups(pairs: impl IntoIterator<Item = (DomainId, String)>) -> Vec<pb::WaitCommitmentsSetup> {
    let mut by: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (d, p) in pairs {
        by.entry(p).or_default().push(d.to_string());
    }
    by.into_iter().map(|(p, synchronizer_ids)| pb::WaitCommitmentsSetup { counter_participant_uid: p,
        synchronizers: Some(pb::Synchronizers { synchronizer_ids }) }).collect()
}

/// `--pruning-batch-size`'s default: 1,000 offsets a batch (design Q8).
pub const DEFAULT_BATCH_SIZE: u64 = 1_000;

pub struct PruningApi {
    store: ParticipantStore,
    topologies: Topologies,
    dedup_window: Duration,
    batch_size: u64,
    /// The apply worker's commitment step; `None` where no worker runs (a test of the gate
    /// alone), and then a prune deletes history only.
    control: Option<PruneControl>,
    /// Held while a prune runs: one at a time.
    running: tokio::sync::Mutex<()>,
    /// Who may call (issue #415): [`Guard::wildcard`] unless [`PruningApi::with_guard`] says.
    guard: Arc<Guard>,
}

impl PruningApi {
    /// The deduplication window is the submission service's default
    /// (`crate::dedup::DEFAULT_WINDOW`), which the binary never changes.
    pub fn new(store: ParticipantStore, topologies: Topologies) -> PruningApi {
        PruningApi { store, topologies, dedup_window: crate::dedup::DEFAULT_WINDOW,
            batch_size: DEFAULT_BATCH_SIZE, control: None, running: tokio::sync::Mutex::new(()),
            guard: Arc::new(Guard::wildcard()) }
    }

    /// Hands each prune's commitment step to the apply worker on `control`.
    pub fn with_control(mut self, control: PruneControl) -> PruningApi {
        self.control = Some(control);
        self
    }

    pub fn with_batch_size(mut self, batch_size: u64) -> PruningApi {
        self.batch_size = batch_size.max(1);
        self
    }

    /// Check every call against `guard` (issue #415): under `--auth`, each needs a token whose
    /// user holds `ParticipantAdmin`.
    pub fn with_guard(mut self, guard: Arc<Guard>) -> PruningApi {
        self.guard = guard;
        self
    }

    /// Refuse a caller that is not this participant's administrator.
    async fn admin_only<T>(&self, request: &Request<T>) -> Result<(), Status> {
        self.guard.authorize(request.extensions(), &[Need::Admin]).await.map(|_| ())
    }

    pub fn with_dedup_window(mut self, window: Duration) -> PruningApi {
        self.dedup_window = window;
        self
    }

    /// The gate's parameters as of now. Each domain's tolerance is its latest: a domain this
    /// node reads comes from the live topology, and one it no longer names with `--domain`
    /// is folded from the store over a gRPC genesis. A domain whose topology does not fold
    /// that way (a chain domain, whose genesis names its mediator) gets no tolerance, so
    /// nothing on it is safe; the gate refuses rather than guesses.
    pub async fn params(&self, state: Option<i32>) -> Result<GateParams, Status> {
        let accepted = safe_state_of(state)?;
        let window = i64::try_from(self.dedup_window.as_micros()).unwrap_or(i64::MAX);
        let dedup_cutoff = altcanton_view::dedup::now_micros().saturating_sub(window);
        let mut tolerances = BTreeMap::new();
        for d in prune::known_domains(&self.store).await.map_err(store_status)? {
            // A configured domain's live topology holds only its genesis until the apply worker
            // has rebuilt it from the store, and a tolerance raised since genesis would be read
            // too small; until then the domain gets none, so nothing on it is safe (found by
            // independent review). The worker marks a domain seen once it is rebuilt.
            let live = self.topologies.read().get(&d)
                .map(|t| self.topologies.seen(&d).map(|_| t.ledger_time_tolerance(LATEST)));
            let tolerance = match live {
                Some(t) => t,
                None => match altcanton_view::rebuild_topology(&self.store, &d, Topology::genesis()).await {
                    Ok(t) => Some(t.ledger_time_tolerance(LATEST)),
                    Err(e) => {
                        tracing::warn!(node = %self.store.node, domain = %d, error = ?e,
                            "the pruning gate cannot place a domain no --domain names: nothing on it is safe to prune");
                        None
                    }
                },
            };
            if let Some(t) = tolerance { tolerances.insert(d, t); }
        }
        Ok(GateParams { accepted, dedup_cutoff, tolerances })
    }
}

#[tonic::async_trait]
impl pb::pruning_service_server::PruningService for PruningApi {
    async fn prune(&self, request: Request<pb::PruneRequest>) -> Result<Response<pb::PruneResponse>, Status> {
        self.admin_only(&request).await?;
        let r = request.into_inner();
        if r.prune_up_to <= 0 {
            return Err(Status::invalid_argument(format!("prune_up_to {} is not a ledger offset", r.prune_up_to)));
        }
        let Ok(_running) = self.running.try_lock() else {
            return Err(crate::ledger_api::coded_status("PARTICIPANT_PRUNING_IN_PROGRESS",
                "pruning in progress, try later".into(), &[]));
        };
        let params = self.params(r.counter_participants_commitments_state).await?;
        let gate = prune::gate(&self.store, &params).await.map_err(store_status)?;
        if let Err(refused) = gate.check(r.prune_up_to) {
            tracing::info!(node = %self.store.node, offset = r.prune_up_to, %refused, "prune refused");
            return Err(refusal_status(&refused));
        }
        tracing::info!(node = %self.store.node, offset = r.prune_up_to, batch_size = self.batch_size, "pruning");
        let pruned = prune::prune(&self.store, r.prune_up_to, self.batch_size).await.map_err(store_status)?;
        // Section 6.3: the commitment step, in the worker. A prune that stops before it
        // leaves old commitments only until the next prune, which runs it again.
        if let Some(control) = &self.control {
            let (done, answer) = tokio::sync::oneshot::channel();
            control.send(PruneCommitments { domain_times: pruned.domain_times.clone(), done }).await
                .map_err(|_| Status::unavailable("the apply loop stopped before the prune's commitment step"))?;
            answer.await
                .map_err(|_| Status::unavailable("the apply loop stopped during the prune's commitment step"))?
                .map_err(Status::unavailable)?;
        }
        tracing::info!(node = %self.store.node, up_to = pruned.up_to, batches = pruned.batches,
            removed = ?pruned.removed, "pruned");
        Ok(Response::new(pb::PruneResponse {}))
    }

    async fn get_safe_pruning_offset(&self, request: Request<pb::GetSafePruningOffsetRequest>)
        -> Result<Response<pb::GetSafePruningOffsetResponse>, Status>
    {
        self.admin_only(&request).await?;
        use pb::get_safe_pruning_offset_response::{NoSafePruningOffset, Response as R};
        let r = request.into_inner();
        let params = self.params(r.counter_participants_commitments_state).await?;
        let safe = prune::safe_pruning_offset(&self.store, &params, r.before_or_at, r.ledger_end)
            .await.map_err(store_status)?;
        Ok(Response::new(pb::GetSafePruningOffsetResponse { response: Some(match safe {
            Some(o) => R::SafePruningOffset(o),
            None => R::NoSafePruningOffset(NoSafePruningOffset {}),
        }) }))
    }

    async fn set_no_wait_commitments_from(&self, request: Request<pb::SetNoWaitCommitmentsFromRequest>)
        -> Result<Response<pb::SetNoWaitCommitmentsFromResponse>, Status>
    {
        self.admin_only(&request).await?;
        let r = request.into_inner();
        let (domains, participants) = (domains_of(&r.synchronizer_ids)?, participants_of(&r.counter_participant_ids)?);
        prune::set_no_wait(&self.store, &domains, &participants).await.map_err(store_status)?;
        tracing::info!(node = %self.store.node, ?domains, ?participants, "no longer waiting for commitments");
        Ok(Response::new(pb::SetNoWaitCommitmentsFromResponse {}))
    }

    async fn reset_no_wait_commitments_from(&self, request: Request<pb::ResetNoWaitCommitmentsFromRequest>)
        -> Result<Response<pb::ResetNoWaitCommitmentsFromResponse>, Status>
    {
        self.admin_only(&request).await?;
        let r = request.into_inner();
        let (domains, participants) = (domains_of(&r.synchronizer_ids)?, participants_of(&r.counter_participant_ids)?);
        prune::reset_no_wait(&self.store, &domains, &participants).await.map_err(store_status)?;
        tracing::info!(node = %self.store.node, ?domains, ?participants, "waiting for commitments again");
        Ok(Response::new(pb::ResetNoWaitCommitmentsFromResponse {}))
    }

    async fn get_no_wait_commitments_from(&self, request: Request<pb::GetNoWaitCommitmentsFromRequest>)
        -> Result<Response<pb::GetNoWaitCommitmentsFromResponse>, Status>
    {
        self.admin_only(&request).await?;
        let r = request.into_inner();
        let domains: BTreeSet<DomainId> = domains_of(&r.synchronizer_ids)?.into_iter().collect();
        let participants: BTreeSet<String> = participants_of(&r.participant_uids)?.into_iter().collect();
        let wanted = |(d, p): &(DomainId, String)|
            (domains.is_empty() || domains.contains(d)) && (participants.is_empty() || participants.contains(p));
        let ignored = prune::no_wait(&self.store).await.map_err(store_status)?;
        // Not ignored: every counter-participant this node keeps periods for, and every pair the
        // request names on both sides, less the ignored ones.
        let mut known = prune::counter_participants(&self.store).await.map_err(store_status)?;
        for d in &domains {
            for p in &participants { known.insert((d.clone(), p.clone())); }
        }
        let not_ignored: Vec<_> = known.into_iter().filter(|x| !ignored.contains(x) && wanted(x)).collect();
        let ignored: Vec<_> = ignored.into_iter().filter(wanted).collect();
        Ok(Response::new(pb::GetNoWaitCommitmentsFromResponse {
            ignored_participants: setups(ignored), not_ignored_participants: setups(not_ignored) }))
    }
}
