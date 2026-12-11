//! Issue #315, stage P2: a participant allocates its own parties while it runs (the runtime party
//! allocation design, R2 to R6, R8 and R13).
//!
//! **The participant signs a local party's hosting with its own member key and orders it
//! itself**, as Canton's `PartyOps.allocateParty` does: since P1 (R1) a `Hosting` needs its
//! owners' consent and no topology key, and the owner of a party `name::fingerprint` is the
//! member whose key the fingerprint names, which is this node. No synchronizer admin call is on
//! the path.
//!
//! **The call answers once this node's own apply loop has folded the hosting** (R3), read from
//! [`Topologies::await_outcome`], so the party is usable from the next sequence when the answer
//! arrives. Canton's `allocateParty` waits the same way, on `partyAllocationTracker`.
//!
//! **Allocations are batched** (R6): one dispatcher per domain collects pending transactions
//! and orders up to [`BATCH_SIZE`] per message, after at most [`LINGER`], as Canton's
//! `StoreBasedSynchronizerOutbox` sends up to `broadcastBatchSize` (100) per message. Several
//! batches are in flight at once, because [`PartyAdmin`] holds at most one transaction per
//! mapping key in flight (R5), so two batches never compete for one serial.
//!
//! **Under `--auth`, every call needs `ParticipantAdmin`** (issue #415): the address verifies
//! tokens as `--listen` does, and each handler asks the [`Guard`] for the right before it reads
//! the request. Canton (read 2026-12-10 at `3694e3f`, `PartyManagementServiceAuthorization.scala`
//! and `Claims.scala`) is laxer in three places, which this service does not follow, because it
//! has neither API-area claims (#399) nor a `user_id` on its requests: `GetParticipantId` needs
//! only `baseRead`, which every user holds; `GetParties` lets a user read the parties it can
//! read as; and `AllocateParty` lets any user allocate a party for itself
//! (`PartiesWriteOrSelfAllocate`). Here each of the three is the administrator's alone.
//!
//! Canton read 2026-12-08 at `digital-asset/canton` `3694e3f`:
//! `community/ledger/ledger-api-core/.../services/admin/ApiPartyManagementService.scala`
//! (`allocateParty`, `generatePartyName`), `community/participant/.../topology/PartyOps.scala`
//! (`allocateParty`) and `community/participant/.../sync/CantonSyncService.scala`
//! (`allocateParty`).

use crate::auth::Guard;
use crate::topology::{Awaited, Topologies, TopologyOutcome, LATEST};
use altcanton_auth::rights::Need;
use altcanton_chain::Orderer;
use altcanton_model::topology::{Mapping, MappingKey, Op, PartyKeys, Permission, TopologyTransaction};
use altcanton_model::{DomainId, Fingerprint, PartyId, PublicKey, Signature};
use altcanton_proto::admin::{self as wire, party_management_service_server::PartyManagementService};
use altcanton_proto::topology::encode_topology_transaction_bytes;
use altcanton_proto::Envelope;
use altcanton_validation::topology::{co_sign, signing_hash, unsigned, SignedTopologyTransaction, SigningKey};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, oneshot, Semaphore};
use tonic::{Request, Response, Status};

/// How long an allocation waits for its hosting to be ordered and folded (R3): Canton's
/// `managementServiceTimeout` plays this part.
pub const ADMIN_WAIT: Duration = Duration::from_secs(60);

/// The most topology transactions one ordered message carries (R6), Canton's
/// `broadcastBatchSize` default.
pub const BATCH_SIZE: usize = 100;

/// How long the dispatcher waits for more transactions after the first of a batch (R6). Ours,
/// not Canton's: it adds latency only to an allocation that arrives alone.
pub const LINGER: Duration = Duration::from_millis(5);

/// How many batches one domain's dispatcher has in flight at once (R6). On a Solana domain one
/// order takes about 2.5 s, so one at a time would allocate about 40 parties a second.
pub const BATCHES_IN_FLIGHT: usize = 16;

/// The most a `ListKnownParties` page holds. As Canton's `page_size` rule says, a request for
/// more is refused and a request for 0 gets the server's choice, which here is this maximum.
pub const MAX_PAGE_SIZE: usize = 10_000;

/// The longest party id hint: Canton's `UniqueIdentifier` holds its identifier in a
/// `String185`, so that `identifier::fingerprint` fits a `String255` (`topology/Identifier.scala`,
/// read 2026-12-09 at `3694e3f`).
pub const MAX_HINT_LEN: usize = 185;

/// Why a call failed, before it is a gRPC status.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdminError {
    /// The request itself is wrong: a bad hint, an unknown domain, or no domain named with
    /// several configured.
    Invalid(String),
    /// This participant already hosts the party on that domain, with this permission.
    AlreadyExists { party: PartyId, permission: Permission },
    /// The state refuses it: the party is hosted elsewhere, or the fold refused the hosting.
    Refused(String),
    /// The hosting could not be ordered.
    Unavailable(String),
    /// The hosting was not folded within [`ADMIN_WAIT`].
    Deadline(String),
}

impl From<AdminError> for Status {
    fn from(e: AdminError) -> Status {
        match e {
            AdminError::Invalid(m) => Status::invalid_argument(m),
            AdminError::AlreadyExists { party, permission } => Status::already_exists(format!(
                "party {} already exists: this participant hosts it with {} permission", party.0, permission.as_str())),
            AdminError::Refused(m) => Status::failed_precondition(m),
            AdminError::Unavailable(m) => Status::unavailable(m),
            AdminError::Deadline(m) => Status::deadline_exceeded(m),
        }
    }
}

/// A party this participant allocated, and the sequence its hosting was ordered at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Allocated {
    pub party: PartyId,
    pub domain: DomainId,
    pub sequence: u64,
}

/// One known party: whether this participant hosts it, and the domains it is hosted on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownParty {
    pub party: PartyId,
    pub is_local: bool,
    pub domains: Vec<DomainId>,
}

/// What became of a transaction this node ordered, as its own apply loop saw it.
enum Ordered {
    /// Folded, ordered at this sequence.
    Folded(u64),
    /// Refused by the fold, with its reason.
    Refused(u64, String),
    /// Ordered, and neither an outcome nor the state says it folded.
    NoOutcome(u64),
}

/// Envelopes waiting for their batch, and where their sequence goes. **A pending's envelopes
/// always travel in one message, in order**: an external party's key and hosting (R14) must
/// fold together, the key first.
struct Pending {
    envelopes: Vec<Envelope>,
    reply: oneshot::Sender<Result<u64, String>>,
}

/// One domain's dispatcher and the key this node signs with there.
struct Route {
    pending: mpsc::Sender<Pending>,
    signer: Arc<SigningKey>,
}

/// One mapping key's lock (R5).
type KeyLock = Arc<tokio::sync::Mutex<()>>;

/// The party management service (R2 to R6, R8): allocation, lookup and listing.
///
/// **An allocation runs in a task of its own**, which holds the party's key lock (R5) until the
/// hosting's outcome is known or its own bound runs out, whatever happens to the call. A caller
/// that times out or hangs up therefore never frees the key while its transaction is in flight,
/// so a retry cannot order a second transaction at the same serial.
#[derive(Clone)]
pub struct PartyAdmin {
    inner: Arc<Inner>,
    /// Who may call (issue #415): [`Guard::wildcard`] unless [`PartyAdmin::with_guard`] says.
    guard: Arc<Guard>,
}

struct Inner {
    id: String,
    routes: BTreeMap<DomainId, Route>,
    topologies: Topologies,
    /// One lock per mapping key with a transaction in flight (R5). An entry is dropped once
    /// nobody holds or waits on it.
    in_flight: Mutex<BTreeMap<(DomainId, MappingKey), KeyLock>>,
    wait: Duration,
}

impl PartyAdmin {
    /// The service over each domain's orderer and this node's member key there. **Starts one
    /// dispatcher task per domain**, so it is called inside a Tokio runtime.
    pub fn new<O>(id: String, routes: BTreeMap<DomainId, (O, Arc<SigningKey>)>, topologies: Topologies) -> PartyAdmin
    where O: Orderer + Clone + Send + Sync + 'static
    {
        PartyAdmin::with_batching(id, routes, topologies, BATCH_SIZE, LINGER)
    }

    /// [`PartyAdmin::new`] with its batch size and linger chosen, for a test.
    pub fn with_batching<O>(id: String, routes: BTreeMap<DomainId, (O, Arc<SigningKey>)>, topologies: Topologies,
        batch: usize, linger: Duration) -> PartyAdmin
    where O: Orderer + Clone + Send + Sync + 'static
    {
        let routes = routes.into_iter().map(|(domain, (orderer, signer))| {
            let (pending, rx) = mpsc::channel(batch.max(1) * BATCHES_IN_FLIGHT);
            tokio::spawn(dispatch(id.clone(), domain.clone(), orderer, rx, batch.max(1), linger));
            (domain, Route { pending, signer })
        }).collect();
        PartyAdmin { inner: Arc::new(Inner { id, routes, topologies, in_flight: Mutex::new(BTreeMap::new()),
            wait: ADMIN_WAIT }), guard: Arc::new(Guard::wildcard()) }
    }

    /// Wait at most `wait` for an allocation's hosting to fold, rather than [`ADMIN_WAIT`].
    /// Called before the service is shared.
    pub fn with_wait(self, wait: Duration) -> PartyAdmin {
        let mut inner = Arc::try_unwrap(self.inner).unwrap_or_else(|_| panic!("with_wait on a shared PartyAdmin"));
        inner.wait = wait;
        PartyAdmin { inner: Arc::new(inner), guard: self.guard }
    }

    /// Check every call against `guard` (issue #415): under `--auth`, each needs a token whose
    /// user holds `ParticipantAdmin`.
    pub fn with_guard(mut self, guard: Arc<Guard>) -> PartyAdmin {
        self.guard = guard;
        self
    }

    /// Refuse a caller that is not this participant's administrator. The package service
    /// (`crate::packages`) asks this too, so both admin services take one rule.
    pub(crate) async fn admin_only<T>(&self, request: &Request<T>) -> Result<(), Status> {
        self.guard.authorize(request.extensions(), &[Need::Admin]).await.map(|_| ())
    }

    pub fn participant_id(&self) -> &str { &self.inner.id }

    /// The domain a request names, or this node's one domain (R4).
    pub(crate) fn resolve_domain(&self, named: &str) -> Result<DomainId, AdminError> { self.inner.domain(named) }

    /// The topologies this node's apply loop folds.
    pub(crate) fn topologies(&self) -> &Topologies { &self.inner.topologies }

    /// Allocate a local party (R2 to R5).
    ///
    /// **The answer comes within the wait; the work may outlast it.** The task behind the call
    /// keeps the party's key for up to twice the wait after it takes it, so a hosting ordered
    /// late still has its outcome read before another allocation of the party may order.
    /// `DEADLINE_EXCEEDED` therefore means "not known yet": the party may still appear, and
    /// `GetParties` says whether it did.
    pub async fn allocate_party(&self, hint: &str, domain: &str) -> Result<Allocated, AdminError> {
        let name = party_name(hint)?;
        let domain = self.inner.domain(domain)?;
        let signer = self.inner.routes[&domain].signer.clone();
        let party = PartyId::with_fingerprint(&name, &altcanton_validation::signature::public_key(&signer));
        let key = MappingKey::Hosting(party.clone());
        let task_party = party.clone();
        let deadline = format!(
            "the hosting of {} was not folded within {} s; it may still fold, so ask GetParties before retrying",
            party.0, self.inner.wait.as_secs());
        self.keyed(domain.clone(), key.clone(), deadline, move |inner| async move {
            inner.allocate_locked(&domain, &task_party, &key, &signer).await
        }).await
    }

    /// Run `work` in a task of its own that holds `key`'s lock on `domain` (R5) until `work`
    /// ends, whatever happens to the caller, and answer what it answers within the wait, or
    /// `DEADLINE_EXCEEDED` with `deadline` as the message. A caller that gave up while the task
    /// waited for the key orders nothing.
    async fn keyed<T, F, Fut>(&self, domain: DomainId, key: MappingKey, deadline: String, work: F)
        -> Result<T, AdminError>
    where
        T: Send + 'static,
        F: FnOnce(Arc<Inner>) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<T, AdminError>> + Send,
    {
        let (answer, answered) = oneshot::channel();
        let inner = self.inner.clone();
        tokio::spawn(async move {
            let lock = inner.key_lock(&domain, key.clone());
            let held = lock.clone().lock_owned().await;
            let result = if answer.is_closed() { None } else { Some(work(inner.clone()).await) };
            drop(held);
            inner.release(&domain, key, lock);
            if let Some(result) = result { let _ = answer.send(result); }
        });
        match tokio::time::timeout(self.inner.wait, answered).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => Err(AdminError::Unavailable("the task behind the call stopped without an answer".into())),
            Err(_) => Err(AdminError::Deadline(deadline)),
        }
    }

    /// Order a transaction of this participant's own on `domain` and wait for its fold (#315
    /// R11: a vetting is ordered as a hosting is), under the transaction's key lock (R5).
    /// `decide` reads the latest state under the lock and answers the operation and mapping to
    /// order, or `None` when the state already says what the caller wants, and then nothing is
    /// ordered and the answer is `None`. The serial follows the key's last one.
    pub(crate) async fn order_own<F>(&self, domain: &str, key: MappingKey, decide: F) -> Result<Option<u64>, AdminError>
    where F: FnOnce(&altcanton_model::Topology) -> Result<Option<(Op, Mapping)>, AdminError> + Send + 'static
    {
        let domain = self.inner.domain(domain)?;
        let signer = self.inner.routes[&domain].signer.clone();
        let deadline = format!("the transaction for {key:?} was not folded within {} s; it may still fold",
            self.inner.wait.as_secs());
        let task_key = key.clone();
        let task_domain = domain.clone();
        self.keyed(domain, key, deadline, move |inner| async move {
            let (domain, key) = (task_domain, task_key);
            let decided = {
                let all = inner.topologies.read();
                let t = all.get(&domain).ok_or_else(|| AdminError::Invalid(format!("no topology for domain {domain}")))?;
                decide(t)?
            };
            let Some((op, mapping)) = decided else { return Ok(None) };
            debug_assert_eq!(mapping.key(), key, "the caller locked the key its mapping names");
            let serial = inner.topologies.read().get(&domain).and_then(|t| t.last_serial(&key))
                .map_or(1, |s| s.saturating_add(1));
            let tx = TopologyTransaction { op, serial, mapping };
            match inner.order_and_await(&domain, &key, &tx, &signer, &format!("{key:?}")).await? {
                Ordered::Folded(seq) => Ok(Some(seq)),
                Ordered::Refused(seq, reason) => Err(AdminError::Refused(format!(
                    "the transaction for {key:?} was refused at sequence {seq}: {reason}"))),
                Ordered::NoOutcome(seq) => Err(AdminError::Refused(format!(
                    "the transaction for {key:?} was ordered at sequence {seq}, and this participant read no outcome for it"))),
            }
        }).await
    }

}

impl Inner {
    /// The domain a request names, or this node's one domain (R4, Canton's
    /// `PartyAllocationCannotDetermineSynchronizer`).
    fn domain(&self, named: &str) -> Result<DomainId, AdminError> {
        if named.is_empty() {
            let mut domains = self.routes.keys();
            return match (domains.next(), domains.next()) {
                (Some(d), None) => Ok(d.clone()),
                (None, _) => Err(AdminError::Invalid("this participant has no domain".into())),
                _ => Err(AdminError::Invalid(
                    "cannot determine the domain: this participant has several, so name one".into())),
            };
        }
        let domain = DomainId::new(named).map_err(|e| AdminError::Invalid(format!("domain: {e}")))?;
        if !self.routes.contains_key(&domain) {
            return Err(AdminError::Invalid(format!("this participant is not connected to domain {domain}")));
        }
        Ok(domain)
    }

    /// The lock for one mapping key (R5), created on first use.
    fn key_lock(&self, domain: &DomainId, key: MappingKey) -> KeyLock {
        self.in_flight.lock().unwrap_or_else(|e| e.into_inner())
            .entry((domain.clone(), key)).or_default().clone()
    }

    /// Drop a key's lock once nobody else holds or waits on it.
    fn release(&self, domain: &DomainId, key: MappingKey, lock: KeyLock) {
        let mut all = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
        let entry = (domain.clone(), key);
        // Two references: the map's and `lock`. A waiter holds a third.
        if all.get(&entry).is_some_and(|l| Arc::ptr_eq(l, &lock) && Arc::strong_count(l) == 2) {
            all.remove(&entry);
        }
    }

    /// [`PartyAdmin::allocate_party`] once this call holds the party's key.
    async fn allocate_locked(&self, domain: &DomainId, party: &PartyId, key: &MappingKey, signer: &SigningKey)
        -> Result<Allocated, AdminError>
    {
        let party_id = party.0.as_str();
        // R5: an existing hosting decides the answer before anything is ordered. A removed
        // party is re-created at the next serial, which its owner, this node, signs (H7).
        self.existing(domain, party)?;
        let serial = self.topologies.read().get(domain).and_then(|t| t.last_serial(key))
            .map_or(1, |s| s.saturating_add(1));
        let tx = TopologyTransaction { op: Op::Replace, serial,
            mapping: Mapping::single_host(party.clone(), self.id.clone()) };
        match self.order_and_await(domain, key, &tx, signer, &format!("the hosting of {party_id}")).await? {
            Ordered::Folded(sequence) => {
                tracing::info!(node = %self.id, %domain, party = %party.0, seq = sequence, "allocated a party");
                Ok(Allocated { party: party.clone(), domain: domain.clone(), sequence })
            }
            // R5: never a guess. A refusal (a `just topology` order that took the serial first,
            // say) re-reads the state and answers what it finds.
            Ordered::Refused(sequence, reason) => {
                self.existing(domain, party)?;
                Err(AdminError::Refused(format!("the hosting of {party_id} was refused at sequence {sequence}: {reason}")))
            }
            Ordered::NoOutcome(sequence) => {
                self.existing(domain, party)?;
                Err(AdminError::Refused(format!(
                    "the hosting of {party_id} was ordered at sequence {sequence}, and this participant read no outcome for it")))
            }
        }
    }

    /// Sign `tx` with this node's member key, hand it to `domain`'s dispatcher and wait for this
    /// node's apply loop to fold it, all within twice the wait (R3). The caller holds `key`'s lock.
    async fn order_and_await(&self, domain: &DomainId, key: &MappingKey, tx: &TopologyTransaction,
        signer: &SigningKey, what: &str) -> Result<Ordered, AdminError>
    {
        debug_assert_eq!(&tx.mapping.key(), key, "the caller locked the key its mapping names");
        let mut signed = unsigned(tx.clone());
        signed.co_signatures.push(co_sign(signer, domain, tx));
        let (sequence, mut outcomes) = self.order_all_and_await(domain, vec![signed], what).await?;
        Ok(outcomes.pop().unwrap_or(Ordered::NoOutcome(sequence)))
    }

    /// Hand `all`, already signed, to `domain`'s dispatcher as one message, in order, and wait
    /// for this node's apply loop to fold each, all within twice the wait (R3). Answers the
    /// sequence they were ordered at and what became of each, in order. The caller holds the
    /// lock that guards them: a hosting's for an onboarding, whose key set nothing else in this
    /// service orders.
    async fn order_all_and_await(&self, domain: &DomainId, all: Vec<SignedTopologyTransaction>, what: &str)
        -> Result<(u64, Vec<Ordered>), AdminError>
    {
        // The task's own bound, twice the caller's wait (see `PartyAdmin::allocate_party`). Every
        // step below runs under it, the hand-off to the dispatcher included.
        let deadline = tokio::time::Instant::now() + self.wait.saturating_mul(2);
        let (reply, ordered) = oneshot::channel();
        let envelopes = all.iter().map(|s| Envelope::broadcast(encode_topology_transaction_bytes(s))).collect();
        let pending = Pending { envelopes, reply };
        match tokio::time::timeout_at(deadline, self.routes[domain].pending.send(pending)).await {
            Err(_) => return Err(AdminError::Deadline(format!(
                "{what} was not handed to domain {domain}'s dispatcher in time"))),
            Ok(Err(_)) => return Err(AdminError::Unavailable(format!("domain {domain}'s dispatcher has stopped"))),
            Ok(Ok(())) => {}
        }
        let sequence = match tokio::time::timeout_at(deadline, ordered).await {
            Err(_) => return Err(AdminError::Deadline(format!(
                "{what} was not ordered within {} s", self.wait.saturating_mul(2).as_secs()))),
            Ok(Err(_)) => return Err(AdminError::Unavailable(format!("domain {domain}'s dispatcher has stopped"))),
            Ok(Ok(Err(e))) => return Err(AdminError::Unavailable(format!("ordering {what}: {e}"))),
            Ok(Ok(Ok(seq))) => seq,
        };
        let mut outcomes = Vec::with_capacity(all.len());
        for SignedTopologyTransaction { tx, .. } in &all {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            outcomes.push(match self.topologies.await_outcome(domain, sequence, tx, left).await {
                Awaited::Outcome(TopologyOutcome::Folded) => Ordered::Folded(sequence),
                Awaited::Outcome(TopologyOutcome::Refused(reason)) => Ordered::Refused(sequence, reason),
                // No outcome to read. The state still says whether this transaction is the one
                // that folded: the key's last entry is it, from the sequence after its order.
                Awaited::NotDelivered | Awaited::Gone => if self.folded_here(domain, &tx.mapping.key(), tx, sequence) {
                    Ordered::Folded(sequence)
                } else {
                    Ordered::NoOutcome(sequence)
                },
                Awaited::TimedOut => return Err(AdminError::Deadline(format!(
                    "{what} was ordered at sequence {sequence} and not folded within {} s",
                    self.wait.saturating_mul(2).as_secs()))),
            });
        }
        Ok((sequence, outcomes))
    }

    /// Whether `tx`, ordered at `sequence`, is the last transaction folded for `key`.
    fn folded_here(&self, domain: &DomainId, key: &MappingKey, tx: &TopologyTransaction, sequence: u64) -> bool {
        self.topologies.read().get(domain).and_then(|t| t.last_entry(key))
            .is_some_and(|(from, last)| from == sequence.saturating_add(1) && last == tx)
    }

    /// `Err` when `party` already has an active hosting on `domain` (R5): `AlreadyExists` with
    /// this node's permission when it names this node, `Refused` otherwise. **Departs from
    /// Canton**, whose `PartyOps.allocateParty` adds this participant to an existing
    /// `PartyToParticipant`: here H6 fixes a party's hosts at creation.
    fn existing(&self, domain: &DomainId, party: &PartyId) -> Result<(), AdminError> {
        let party_id = party.0.as_str();
        let Some(hosts) = self.topologies.hosts_of(domain, party, LATEST) else { return Ok(()) };
        match hosts.get(&self.id) {
            Some(permission) => Err(AdminError::AlreadyExists { party: party.clone(), permission: *permission }),
            None => Err(AdminError::Refused(format!(
                "party {party_id} is hosted on domain {domain} by {}, not by this participant",
                hosts.keys().cloned().collect::<Vec<_>>().join(", ")))),
        }
    }

}

/// The transactions that onboard an external party (R14), for its wallet to sign: its key set,
/// then its hosting on this participant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalTopology {
    pub party: PartyId,
    pub domain: DomainId,
    /// The party's key, then its hosting, each at the serial after its key's last one.
    pub transactions: [TopologyTransaction; 2],
}

/// One onboarding transaction and the party's signatures over its signing hash (R14).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Onboarding {
    pub tx: TopologyTransaction,
    pub signatures: Vec<Signature>,
}

impl PartyAdmin {
    /// The topology that onboards an external party named `hint` with `key`, hosted here alone
    /// with `Confirmation` (R14, Canton's `GenerateExternalPartyTopology`). Reads the latest
    /// state for the serials and orders nothing. A party that is already hosted is refused here,
    /// as `AllocateExternalParty` would refuse it.
    ///
    /// **`Confirmation`, not `Submission`**, as Canton's `ExternalPartyOnboardingDetails`
    /// requires: an external party submits through its own signature, so its host needs only to
    /// confirm for it (`Topology::may_submit` lets any host of an external party submit).
    pub fn generate_external_party_topology(&self, domain: &str, hint: &str, key: &PublicKey)
        -> Result<ExternalTopology, AdminError>
    {
        if hint.is_empty() {
            return Err(AdminError::Invalid("party_hint: required, as Canton's is".into()));
        }
        let name = party_name(hint)?;
        let domain = self.inner.domain(domain)?;
        let party = PartyId::with_fingerprint(&name, key);
        self.inner.existing(&domain, &party)?;
        let all = self.inner.topologies.read();
        let t = all.get(&domain).ok_or_else(|| AdminError::Invalid(format!("no topology for domain {domain}")))?;
        let next = |key: &MappingKey| t.last_serial(key).map_or(1, |s| s.saturating_add(1));
        let keys = Mapping::PartyKey { party: party.clone(), keys: PartyKeys::single(key.clone()) };
        let hosting = Mapping::Hosting { party: party.clone(), threshold: 1,
            hosts: BTreeMap::from([(self.inner.id.clone(), Permission::Confirmation)]) };
        let transactions = [
            TopologyTransaction { op: Op::Replace, serial: next(&keys.key()), mapping: keys },
            TopologyTransaction { op: Op::Replace, serial: next(&hosting.key()), mapping: hosting },
        ];
        Ok(ExternalTopology { party, domain: domain.clone(), transactions })
    }

    /// Onboard an external party from its key set and its hosting, signed by its own keys (R14,
    /// Canton's `AllocateExternalParty` and `PartyOps.allocateExternalParty`). This participant
    /// checks the transactions and the party's signatures, co-signs the hosting with its member
    /// key, orders both **in one message, the key first**, and answers once its own apply loop
    /// has folded both, as [`PartyAdmin::allocate_party`] does (R3), under the hosting's key
    /// lock (R5).
    ///
    /// A request a check here refuses orders nothing: the shape, the key set and the signatures
    /// are checked before the lock; an existing hosting, a stale serial and a dry run of the key
    /// set's fold under it. The fold stays the authority. What it can still refuse after
    /// ordering is the hosting alone (a member no longer admitted, or a removed hosting that
    /// named another host, H6), which leaves the key set without a host until the party's next
    /// onboarding rotates it to itself.
    pub async fn allocate_external_party(&self, domain: &str, onboarding: Vec<Onboarding>)
        -> Result<Allocated, AdminError>
    {
        let domain = self.inner.domain(domain)?;
        let (keys, hosting) = check_onboarding(&self.inner.id, &domain, onboarding)?;
        let Mapping::Hosting { party, .. } = &hosting.tx.mapping else { unreachable!("checked a hosting") };
        let party = party.clone();
        let signer = self.inner.routes[&domain].signer.clone();
        let key = MappingKey::Hosting(party.clone());
        let deadline = format!(
            "the onboarding of {} was not folded within {} s; it may still fold, so ask GetParties before retrying",
            party.0, self.inner.wait.as_secs());
        self.keyed(domain.clone(), key, deadline, move |inner| async move {
            inner.allocate_external_locked(&domain, &party, keys, hosting, &signer).await
        }).await
    }
}

/// The onboarding's key set and hosting, once their shape and the party's signatures pass
/// (R14). The rules are Canton's `ExternalPartyOnboardingDetails`, where its shape exists here.
fn check_onboarding(participant: &str, domain: &DomainId, onboarding: Vec<Onboarding>)
    -> Result<(SignedTopologyTransaction, SignedTopologyTransaction), AdminError>
{
    let invalid = |m: String| Err(AdminError::Invalid(m));
    let (mut keys, mut hosting) = (None, None);
    for o in onboarding {
        if o.tx.op != Op::Replace {
            return invalid(format!("a {:?} cannot onboard a party: only a Replace can", o.tx.op));
        }
        let slot = match &o.tx.mapping {
            Mapping::PartyKey { .. } => &mut keys,
            Mapping::Hosting { .. } => &mut hosting,
            other => return invalid(format!(
                "unsupported transaction {:?}: an onboarding holds the party's key and its hosting", other.key())),
        };
        if slot.replace(o).is_some() {
            return invalid("an onboarding holds one party key and one hosting, and this one repeats one".into());
        }
    }
    let (Some(keys), Some(hosting)) = (keys, hosting) else {
        return invalid("an onboarding holds the party's key and its hosting, and this one lacks one".into());
    };
    let (Mapping::PartyKey { party, keys: set }, Mapping::Hosting { party: hosted, threshold, hosts }) =
        (keys.tx.mapping.clone(), hosting.tx.mapping.clone()) else { unreachable!("sorted above") };
    let (party, set, hosted, threshold, hosts) = (&party, &set, &hosted, &threshold, &hosts);
    if party != hosted {
        return invalid(format!("the key is for {} and the hosting for {}", party.0, hosted.0));
    }
    if let Some((host, _)) = hosts.iter().find(|(_, p)| **p == Permission::Submission) {
        return invalid(format!("an external party must not be hosted with Submission permission, and {host} is"));
    }
    match hosts.iter().next() {
        // Departs from Canton, whose call takes other hosts and leaves them to authorize on
        // their own nodes: H6 fixes a party's hosts in its first hosting, whose every host
        // signs it, so a multi-host external party is ordered with `just topology` instead.
        _ if hosts.len() > 1 => return invalid(format!(
            "this call hosts an external party on this participant alone; {} hosts were named, so \
             onboard a multi-host party with `just topology`", hosts.len())),
        Some((host, _)) if host != participant => return invalid(format!(
            "the party is to be hosted on {host}, not on this participant ({participant}): \
             submit the allocation on {host} instead")),
        Some((_, Permission::Confirmation)) => {}
        _ => return invalid("an external party needs a host with Confirmation permission".into()),
    }
    if *threshold != 1 {
        return invalid(format!("a party with one host has threshold 1, not {threshold}"));
    }
    // K12 and A4b's key set rules, which the fold checks too, here before anything is ordered:
    // a key set the fold refuses would leave its hosting to fold alone, as a local party's.
    if set.keys.is_empty() || set.threshold == 0 || set.threshold as usize > set.keys.len() {
        return invalid(format!("a key set of {} keys at threshold {}: the threshold must be 1 to the number of keys",
            set.keys.len(), set.threshold));
    }
    if !party.split().is_some_and(|(_, fp)| set.keys.iter().any(|k| altcanton_model::fingerprint(k) == fp)) {
        return invalid(format!("{} is not named by a key of its key set", party.0));
    }
    // Every key of the set proves possession on the key set, and the set's threshold signs
    // the hosting: what the fold's consent asks of a fresh party, checked before anything is
    // ordered. **Departs from Canton**, whose call leaves every signature to its topology
    // manager: a signature by any other key, or one that does not verify, is refused here. A
    // signer named twice keeps one signature, as Canton's `parseTransactionsWithSignatures`
    // deduplicates, because the fold refuses a repeated co-signer.
    let signers = |o: &mut Onboarding| -> Result<BTreeSet<Fingerprint>, AdminError> {
        let hash = signing_hash(domain, &o.tx);
        let mut by = BTreeSet::new();
        o.signatures.retain(|sig| by.insert(sig.signed_by()));
        for sig in &o.signatures {
            let Some(k) = set.keys.iter().find(|k| k.fingerprint() == sig.signed_by()) else {
                return Err(AdminError::Invalid(format!(
                    "a signature by {} on the {:?}, which is not a key of the party", sig.signed_by().to_hex(), o.tx.mapping.key())));
            };
            if !altcanton_validation::signature::verify(k, &hash, sig) {
                return Err(AdminError::Invalid(format!(
                    "the signature by {} on the {:?} does not verify over its signing hash on domain {domain}",
                    sig.signed_by().to_hex(), o.tx.mapping.key())));
            }
        }
        Ok(by)
    };
    let (mut keys, mut hosting) = (keys, hosting);
    let on_keys = signers(&mut keys)?;
    if on_keys.len() != set.keys.len() {
        return invalid(format!("the party key is signed by {} of the party's {} keys, and needs every one",
            on_keys.len(), set.keys.len()));
    }
    let on_hosting = signers(&mut hosting)?;
    if (on_hosting.len() as u64) < u64::from(set.threshold) {
        return invalid(format!("the hosting is signed by {} of the party's keys, and needs {}",
            on_hosting.len(), set.threshold));
    }
    let sign = |o: Onboarding| SignedTopologyTransaction { tx: o.tx, signature: None, co_signatures: o.signatures };
    Ok((sign(keys), sign(hosting)))
}

impl Inner {
    /// [`PartyAdmin::allocate_external_party`] once this call holds the party's hosting key.
    async fn allocate_external_locked(&self, domain: &DomainId, party: &PartyId, keys: SignedTopologyTransaction,
        mut hosting: SignedTopologyTransaction, signer: &SigningKey) -> Result<Allocated, AdminError>
    {
        let party_id = party.0.as_str();
        // Canton's `ExternalPartyAlreadyExists`: only a fresh party is onboarded here.
        self.existing(domain, party)?;
        {
            let all = self.topologies.read();
            let t = all.get(domain).ok_or_else(|| AdminError::Invalid(format!("no topology for domain {domain}")))?;
            for s in [&keys, &hosting] {
                let key = s.tx.mapping.key();
                let next = t.last_serial(&key).map_or(1, |s| s.saturating_add(1));
                if s.tx.serial != next {
                    return Err(AdminError::Refused(format!(
                        "the {key:?} is at serial {}, and the next one is {next}: generate the topology again",
                        s.tx.serial)));
                }
            }
            // The key set's whole fold, dry-run on the live state: its consent (a rotation of an
            // existing set needs that set's threshold) and its checks (a scheme the domain
            // accepts, K12). The hosting cannot be dry-run before its key set folds; a hosting the
            // fold refuses after its key set folded leaves the key set without a host, which
            // the next onboarding of the party rotates to itself.
            let at = self.topologies.seen(domain).map_or(0, |s| s.saturating_add(1));
            altcanton_validation::topology::check_consent(t, domain, &keys)
                .map_err(|e| AdminError::Refused(format!("the party's key set would be refused: {e}")))?;
            t.check_fold(at, &keys.tx)
                .map_err(|e| AdminError::Refused(format!("the party's key set would be refused: {e}")))?;
        }
        hosting.co_signatures.push(co_sign(signer, domain, &hosting.tx));
        let what = format!("the onboarding of {party_id}");
        let (sequence, outcomes) = self.order_all_and_await(domain, vec![keys, hosting], &what).await?;
        let said = |o: &Ordered| match o {
            Ordered::Folded(_) => "folded".to_string(),
            Ordered::Refused(_, reason) => format!("was refused: {reason}"),
            Ordered::NoOutcome(_) => "has no outcome this participant read".to_string(),
        };
        match outcomes.as_slice() {
            // The hosting is what makes the party: it folds only on the party's key set, so a
            // folded hosting is this call's party whatever this node read of the key set.
            [_, Ordered::Folded(_)] => {
                tracing::info!(node = %self.id, %domain, party = %party.0, seq = sequence, "allocated an external party");
                Ok(Allocated { party: party.clone(), domain: domain.clone(), sequence })
            }
            [k, h] => Err(AdminError::Refused(format!(
                "the onboarding of {party_id} was ordered at sequence {sequence}: its key set {}, and its hosting {}",
                said(k), said(h)))),
            _ => Err(AdminError::Refused(format!("the onboarding of {party_id} has no outcome at sequence {sequence}"))),
        }
    }
}

impl PartyAdmin {
    /// The named parties the topology knows now, in the order named, unknown ones left out.
    pub fn get_parties(&self, parties: &[PartyId]) -> Vec<KnownParty> {
        let all = self.inner.topologies.read();
        parties.iter().filter_map(|party| {
            let mut known = KnownParty { party: party.clone(), is_local: false, domains: Vec::new() };
            for (domain, t) in all.iter() {
                if let Some(hosts) = t.hosts_of(party, LATEST) {
                    known.is_local |= hosts.contains_key(&self.inner.id);
                    known.domains.push(domain.clone());
                }
            }
            (!known.domains.is_empty()).then_some(known)
        }).collect()
    }

    /// One page of every party the topology knows (R8). **Every page reads the state the first
    /// page read**: the token carries each domain's sequence, and a later page reads as of it,
    /// so a party allocated between two pages never appears on the second.
    pub fn list_known_parties(&self, page_token: &str, page_size: i32, prefix: &str)
        -> Result<(Vec<KnownParty>, String), AdminError>
    {
        let limit = match usize::try_from(page_size) {
            Ok(0) => MAX_PAGE_SIZE,
            Ok(n) if n <= MAX_PAGE_SIZE => n,
            _ => return Err(AdminError::Invalid(format!(
                "page_size: {page_size} is outside 0 to {MAX_PAGE_SIZE}, this participant's maximum"))),
        };
        let all = self.inner.topologies.read();
        let (snapshot, after) = if page_token.is_empty() {
            // The state as of the next sequence holds every fold so far: a fold at `s` takes
            // effect from `s + 1` (T2).
            let snapshot: BTreeMap<DomainId, u64> = all.keys()
                .map(|d| (d.clone(), self.inner.topologies.seen(d).map_or(0, |s| s.saturating_add(1))))
                .collect();
            (snapshot, None)
        } else {
            let token = PageToken::decode(page_token)
                .ok_or_else(|| AdminError::Invalid("page_token: not a token this participant issued".into()))?;
            (token.snapshot, Some(token.after))
        };
        let mut merged: BTreeMap<PartyId, KnownParty> = BTreeMap::new();
        for (domain, seq) in &snapshot {
            let Some(t) = all.get(domain) else { continue };
            for (party, hosts) in t.hosted_parties(after.as_ref(), prefix, *seq, limit + 1) {
                let entry = merged.entry(party.clone())
                    .or_insert_with(|| KnownParty { party, is_local: false, domains: Vec::new() });
                entry.is_local |= hosts.contains_key(&self.inner.id);
                entry.domains.push(domain.clone());
            }
        }
        let more = merged.len() > limit;
        let page: Vec<KnownParty> = merged.into_values().take(limit).collect();
        let next = match (more, page.last()) {
            (true, Some(last)) => PageToken { snapshot, after: last.party.clone() }.encode(),
            _ => String::new(),
        };
        Ok((page, next))
    }
}

/// The party name a hint gives (R2): the hint itself when it passes Canton's party-name rule,
/// or `party-<128 random bits, hex>` when it is empty, Canton's `party-<UUID>`.
pub fn party_name(hint: &str) -> Result<String, AdminError> {
    if hint.is_empty() {
        let mut bits = [0u8; 16];
        getrandom::fill(&mut bits).map_err(|e| AdminError::Unavailable(format!("no entropy for a party name: {e}")))?;
        return Ok(format!("party-{}", bits.iter().map(|b| format!("{b:02x}")).collect::<String>()));
    }
    if hint.len() > MAX_HINT_LEN {
        return Err(AdminError::Invalid(format!("party_id_hint: longer than {MAX_HINT_LEN} characters")));
    }
    if let Some(c) = hint.chars().find(|c| !(c.is_ascii_alphanumeric() || matches!(c, ' ' | ':' | '-' | '_'))) {
        return Err(AdminError::Invalid(format!(
            "party_id_hint: {c:?} is not allowed: only letters, digits, space, ':', '-' and '_'")));
    }
    if hint.contains("::") {
        return Err(AdminError::Invalid("party_id_hint: must not contain '::', which separates the fingerprint".into()));
    }
    Ok(hint.to_string())
}

/// One domain's dispatcher (R6): a batch is the first pending transaction and whatever else
/// arrives within `linger`, up to `batch`, ordered as one message. **Batches are pipelined**,
/// up to [`BATCHES_IN_FLIGHT`] at once.
async fn dispatch<O>(id: String, domain: DomainId, orderer: O, mut rx: mpsc::Receiver<Pending>, batch: usize,
    linger: Duration)
where O: Orderer + Clone + Send + Sync + 'static
{
    let slots = Arc::new(Semaphore::new(BATCHES_IN_FLIGHT));
    // A pending that would have taken its batch past `batch` envelopes opens the next one.
    let mut carried: Option<Pending> = None;
    loop {
        let first = match carried.take() {
            Some(p) => p,
            None => match rx.recv().await { Some(p) => p, None => return },
        };
        let mut count = first.envelopes.len();
        let mut pending = vec![first];
        let until = tokio::time::Instant::now() + linger;
        while count < batch {
            match tokio::time::timeout_at(until, rx.recv()).await {
                Ok(Some(p)) if count + p.envelopes.len() > batch => { carried = Some(p); break; }
                Ok(Some(p)) => { count += p.envelopes.len(); pending.push(p); }
                Ok(None) | Err(_) => break,
            }
        }
        let Ok(slot) = slots.clone().acquire_owned().await else { return };
        let (orderer, id, domain) = (orderer.clone(), id.clone(), domain.clone());
        tokio::spawn(async move {
            let mut envelopes = Vec::new();
            let mut replies = Vec::new();
            for p in pending { envelopes.extend(p.envelopes); replies.push(p.reply); }
            let count = envelopes.len();
            let ordered = orderer.submit(id.clone(), envelopes).await.map_err(|e| e.to_string());
            match &ordered {
                Ok(seq) => tracing::debug!(node = %id, %domain, seq, count, "ordered a topology batch"),
                Err(e) => tracing::warn!(node = %id, %domain, count, error = %e, "ordering a topology batch failed"),
            }
            for reply in replies { let _ = reply.send(ordered.clone()); }
            drop(slot);
        });
    }
}

/// What `ListKnownParties` hands back for the next page (R8): each domain's sequence the first
/// page read, and the last party returned. Hex over length-prefixed fields, so any party id
/// round-trips.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PageToken {
    snapshot: BTreeMap<DomainId, u64>,
    after: PartyId,
}

impl PageToken {
    fn encode(&self) -> String {
        let mut b = Vec::new();
        b.extend((self.snapshot.len() as u32).to_be_bytes());
        for (d, seq) in &self.snapshot {
            b.extend((d.as_str().len() as u32).to_be_bytes());
            b.extend(d.as_str().as_bytes());
            b.extend(seq.to_be_bytes());
        }
        b.extend(self.after.0.as_bytes());
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    fn decode(s: &str) -> Option<PageToken> {
        if !s.len().is_multiple_of(2) { return None; }
        let b: Vec<u8> = (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
            .collect::<Option<_>>()?;
        let mut rest = b.as_slice();
        let mut take = |n: usize| -> Option<&[u8]> {
            let (head, tail) = rest.split_at_checked(n)?;
            rest = tail;
            Some(head)
        };
        let count = u32::from_be_bytes(take(4)?.try_into().ok()?);
        let mut snapshot = BTreeMap::new();
        for _ in 0..count {
            let len = u32::from_be_bytes(take(4)?.try_into().ok()?) as usize;
            let domain = DomainId::new(std::str::from_utf8(take(len)?).ok()?).ok()?;
            let seq = u64::from_be_bytes(take(8)?.try_into().ok()?);
            snapshot.insert(domain, seq);
        }
        let after = PartyId(String::from_utf8(rest.to_vec()).ok()?);
        Some(PageToken { snapshot, after })
    }
}

fn details(p: KnownParty) -> wire::PartyDetails {
    wire::PartyDetails { party: p.party.0, is_local: p.is_local,
        domains: p.domains.into_iter().map(|d| d.as_str().to_string()).collect() }
}

#[tonic::async_trait]
impl PartyManagementService for PartyAdmin {
    async fn get_participant_id(&self, request: Request<wire::GetParticipantIdRequest>)
        -> Result<Response<wire::GetParticipantIdResponse>, Status>
    {
        self.admin_only(&request).await?;
        Ok(Response::new(wire::GetParticipantIdResponse { participant_id: self.inner.id.clone() }))
    }

    async fn allocate_party(&self, request: Request<wire::AllocatePartyRequest>)
        -> Result<Response<wire::AllocatePartyResponse>, Status>
    {
        self.admin_only(&request).await?;
        let r = request.into_inner();
        let allocated = PartyAdmin::allocate_party(self, &r.party_id_hint, &r.domain).await?;
        Ok(Response::new(wire::AllocatePartyResponse {
            party_details: Some(details(KnownParty { party: allocated.party, is_local: true,
                domains: vec![allocated.domain] })),
            sequence: allocated.sequence,
        }))
    }

    async fn get_parties(&self, request: Request<wire::GetPartiesRequest>)
        -> Result<Response<wire::GetPartiesResponse>, Status>
    {
        self.admin_only(&request).await?;
        // A party named twice is answered once, in the place it was first named.
        let mut named = BTreeSet::new();
        let parties: Vec<PartyId> = request.into_inner().parties.into_iter()
            .filter(|p| named.insert(p.clone())).map(PartyId).collect();
        Ok(Response::new(wire::GetPartiesResponse {
            party_details: PartyAdmin::get_parties(self, &parties).into_iter().map(details).collect() }))
    }

    async fn list_known_parties(&self, request: Request<wire::ListKnownPartiesRequest>)
        -> Result<Response<wire::ListKnownPartiesResponse>, Status>
    {
        self.admin_only(&request).await?;
        let r = request.into_inner();
        let (page, next_page_token) = PartyAdmin::list_known_parties(self, &r.page_token, r.page_size, &r.filter_party)?;
        Ok(Response::new(wire::ListKnownPartiesResponse {
            party_details: page.into_iter().map(details).collect(), next_page_token }))
    }

    async fn generate_external_party_topology(&self, request: Request<wire::GenerateExternalPartyTopologyRequest>)
        -> Result<Response<wire::GenerateExternalPartyTopologyResponse>, Status>
    {
        self.admin_only(&request).await?;
        let r = request.into_inner();
        let key = altcanton_proto::crypto::decode_key(r.public_key.as_ref(), "public_key")
            .map_err(|e| Status::invalid_argument(format!("{e:?}")))?;
        let t = PartyAdmin::generate_external_party_topology(self, &r.domain, &r.party_hint, &key)?;
        Ok(Response::new(wire::GenerateExternalPartyTopologyResponse {
            party_id: t.party.0,
            public_key_fingerprint: key.fingerprint().to_hex(),
            topology_transactions: t.transactions.iter()
                .map(|tx| encode_topology_transaction_bytes(&unsigned(tx.clone()))).collect(),
            hashes: t.transactions.iter().map(|tx| signing_hash(&t.domain, tx).0.to_vec()).collect(),
            domain: t.domain.as_str().to_string(),
        }))
    }

    async fn allocate_external_party(&self, request: Request<wire::AllocateExternalPartyRequest>)
        -> Result<Response<wire::AllocateExternalPartyResponse>, Status>
    {
        self.admin_only(&request).await?;
        let r = request.into_inner();
        let onboarding = r.onboarding_transactions.into_iter().map(|o| {
            let signed = altcanton_proto::topology::decode_topology_transaction_bytes(&o.transaction)
                .map_err(|e| Status::invalid_argument(format!("onboarding transaction: {e:?}")))?;
            // The party's signatures travel beside the transaction, as Canton's do, so a
            // transaction that carries its own is not one GenerateExternalPartyTopology built.
            if signed.signature.is_some() || !signed.co_signatures.is_empty() {
                return Err(Status::invalid_argument(
                    "an onboarding transaction carries no signature itself: put the party's in `signatures`"));
            }
            let signatures = o.signatures.iter()
                .map(|s| altcanton_proto::crypto::decode_present_signature(s, "signatures"))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| Status::invalid_argument(format!("{e:?}")))?;
            Ok(Onboarding { tx: signed.tx, signatures })
        }).collect::<Result<Vec<_>, Status>>()?;
        let allocated = PartyAdmin::allocate_external_party(self, &r.domain, onboarding).await?;
        Ok(Response::new(wire::AllocateExternalPartyResponse { party_id: allocated.party.0,
            sequence: allocated.sequence }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hint_follows_cantons_party_name_rule() {
        assert_eq!(party_name("alice").unwrap(), "alice");
        assert_eq!(party_name("Alice Smith:ops-1_x").unwrap(), "Alice Smith:ops-1_x");
        assert!(matches!(party_name("a::b"), Err(AdminError::Invalid(_))));
        assert!(matches!(party_name("a/b"), Err(AdminError::Invalid(_))));
        assert!(matches!(party_name("é"), Err(AdminError::Invalid(_))));
        assert!(party_name(&"a".repeat(MAX_HINT_LEN)).is_ok());
        assert!(matches!(party_name(&"a".repeat(MAX_HINT_LEN + 1)), Err(AdminError::Invalid(_))));
    }

    #[test]
    fn an_empty_hint_draws_a_fresh_name() {
        let (a, b) = (party_name("").unwrap(), party_name("").unwrap());
        assert_ne!(a, b);
        assert!(a.starts_with("party-") && a.len() == "party-".len() + 32, "{a}");
        // The drawn name passes the rule a hint must, so it forms a valid party id.
        assert_eq!(party_name(&a).unwrap(), a);
    }

    #[test]
    fn a_page_token_round_trips_any_party_id() {
        let token = PageToken {
            snapshot: BTreeMap::from([(DomainId::new("a").unwrap(), 7), (DomainId::new("b").unwrap(), u64::MAX)]),
            after: PartyId("odd|id::with ü".into()),
        };
        assert_eq!(PageToken::decode(&token.encode()), Some(token));
        assert_eq!(PageToken::decode("zz"), None);
        assert_eq!(PageToken::decode("0000"), None);
    }
}
