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
//! Canton read 2026-12-08 at `digital-asset/canton` `3694e3f`:
//! `community/ledger/ledger-api-core/.../services/admin/ApiPartyManagementService.scala`
//! (`allocateParty`, `generatePartyName`), `community/participant/.../topology/PartyOps.scala`
//! (`allocateParty`) and `community/participant/.../sync/CantonSyncService.scala`
//! (`allocateParty`).

use crate::topology::{Awaited, Topologies, TopologyOutcome, LATEST};
use altcanton_chain::Orderer;
use altcanton_model::topology::{Mapping, MappingKey, Op, Permission, TopologyTransaction};
use altcanton_model::{DomainId, PartyId};
use altcanton_proto::admin::{self as wire, party_management_service_server::PartyManagementService};
use altcanton_proto::topology::encode_topology_transaction_bytes;
use altcanton_proto::Envelope;
use altcanton_validation::topology::{co_sign, unsigned, SigningKey};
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

/// A `ListKnownParties` page without a size (Canton's `partyManagement.maxPartiesPageSize`
/// default), and the most a page holds whatever the request asks.
pub const DEFAULT_PAGE_SIZE: usize = 1000;
pub const MAX_PAGE_SIZE: usize = 10_000;

/// The longest party id hint, Canton's limit on a party name.
pub const MAX_HINT_LEN: usize = 255;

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

/// One envelope waiting for its batch, and where its sequence goes.
struct Pending {
    envelope: Envelope,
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
pub struct PartyAdmin {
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
        PartyAdmin { id, routes, topologies, in_flight: Mutex::new(BTreeMap::new()), wait: ADMIN_WAIT }
    }

    /// Wait at most `wait` for an allocation's hosting to fold, rather than [`ADMIN_WAIT`].
    pub fn with_wait(mut self, wait: Duration) -> PartyAdmin {
        self.wait = wait;
        self
    }

    pub fn participant_id(&self) -> &str { &self.id }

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
    fn key_lock(&self, domain: &DomainId, key: MappingKey) -> Arc<tokio::sync::Mutex<()>> {
        self.in_flight.lock().unwrap_or_else(|e| e.into_inner())
            .entry((domain.clone(), key)).or_default().clone()
    }

    /// Drop a key's lock once nobody else holds or waits on it.
    fn release(&self, domain: &DomainId, key: MappingKey, lock: Arc<tokio::sync::Mutex<()>>) {
        let mut all = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
        let entry = (domain.clone(), key);
        // Two references: the map's and `lock`. A waiter holds a third.
        if all.get(&entry).is_some_and(|l| Arc::ptr_eq(l, &lock) && Arc::strong_count(l) == 2) {
            all.remove(&entry);
        }
    }

    /// Allocate a local party (R2 to R5).
    pub async fn allocate_party(&self, hint: &str, domain: &str) -> Result<Allocated, AdminError> {
        let name = party_name(hint)?;
        let domain = self.domain(domain)?;
        let signer = self.routes[&domain].signer.clone();
        let party = PartyId::with_fingerprint(&name, &altcanton_validation::signature::public_key(&signer));
        let key = MappingKey::Hosting(party.clone());
        let lock = self.key_lock(&domain, key.clone());
        let result = {
            let _held = lock.lock().await;
            self.allocate_locked(&domain, &party, &key, &signer).await
        };
        self.release(&domain, key, lock);
        result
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
        let mut signed = unsigned(tx.clone());
        signed.co_signatures.push(co_sign(signer, domain, &tx));
        let deadline = tokio::time::Instant::now() + self.wait;
        let (reply, ordered) = oneshot::channel();
        self.routes[domain].pending
            .send(Pending { envelope: Envelope::broadcast(encode_topology_transaction_bytes(&signed)), reply })
            .await
            .map_err(|_| AdminError::Unavailable(format!("domain {domain}'s dispatcher has stopped")))?;
        let sequence = match tokio::time::timeout_at(deadline, ordered).await {
            Err(_) => return Err(AdminError::Deadline(format!(
                "the hosting of {party_id} was not ordered within {} s", self.wait.as_secs()))),
            Ok(Err(_)) => return Err(AdminError::Unavailable(format!("domain {domain}'s dispatcher has stopped"))),
            Ok(Ok(Err(e))) => return Err(AdminError::Unavailable(format!("ordering the hosting of {party_id}: {e}"))),
            Ok(Ok(Ok(seq))) => seq,
        };
        let left = deadline.saturating_duration_since(tokio::time::Instant::now());
        match self.topologies.await_outcome(domain, sequence, &tx, left).await {
            Awaited::Outcome(TopologyOutcome::Folded) => {
                tracing::info!(node = %self.id, %domain, party = %party.0, seq = sequence, "allocated a party");
                Ok(Allocated { party: party.clone(), domain: domain.clone(), sequence })
            }
            // R5: never a guess. A refusal (a `just topology` order that took the serial first,
            // say) re-reads the state and answers what it finds.
            Awaited::Outcome(TopologyOutcome::Refused(reason)) => {
                self.existing(domain, party)?;
                Err(AdminError::Refused(format!("the hosting of {party_id} was refused at sequence {sequence}: {reason}")))
            }
            Awaited::NotDelivered | Awaited::Gone => {
                self.existing(domain, party)?;
                Err(AdminError::Refused(format!(
                    "the hosting of {party_id} was ordered at sequence {sequence}, and this participant read no outcome for it")))
            }
            Awaited::TimedOut => Err(AdminError::Deadline(format!(
                "the hosting of {party_id} was ordered at sequence {sequence} and not folded within {} s",
                self.wait.as_secs()))),
        }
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

    /// The named parties the topology knows now, in the order named, unknown ones left out.
    pub fn get_parties(&self, parties: &[PartyId]) -> Vec<KnownParty> {
        let all = self.topologies.read();
        parties.iter().filter_map(|party| {
            let mut known = KnownParty { party: party.clone(), is_local: false, domains: Vec::new() };
            for (domain, t) in all.iter() {
                if let Some(hosts) = t.hosts_of(party, LATEST) {
                    known.is_local |= hosts.contains_key(&self.id);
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
        let limit = match page_size {
            n if n <= 0 => DEFAULT_PAGE_SIZE,
            n => (n as usize).min(MAX_PAGE_SIZE),
        };
        let all = self.topologies.read();
        let (snapshot, after) = if page_token.is_empty() {
            // The state as of the next sequence holds every fold so far: a fold at `s` takes
            // effect from `s + 1` (T2).
            let snapshot: BTreeMap<DomainId, u64> = all.keys()
                .map(|d| (d.clone(), self.topologies.seen(d).map_or(0, |s| s.saturating_add(1))))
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
                entry.is_local |= hosts.contains_key(&self.id);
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
    while let Some(first) = rx.recv().await {
        let mut pending = vec![first];
        let until = tokio::time::Instant::now() + linger;
        while pending.len() < batch {
            match tokio::time::timeout_at(until, rx.recv()).await {
                Ok(Some(p)) => pending.push(p),
                Ok(None) | Err(_) => break,
            }
        }
        let Ok(slot) = slots.clone().acquire_owned().await else { return };
        let (orderer, id, domain) = (orderer.clone(), id.clone(), domain.clone());
        tokio::spawn(async move {
            let (envelopes, replies): (Vec<_>, Vec<_>) = pending.into_iter().map(|p| (p.envelope, p.reply)).unzip();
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
    async fn get_participant_id(&self, _: Request<wire::GetParticipantIdRequest>)
        -> Result<Response<wire::GetParticipantIdResponse>, Status>
    {
        Ok(Response::new(wire::GetParticipantIdResponse { participant_id: self.id.clone() }))
    }

    async fn allocate_party(&self, request: Request<wire::AllocatePartyRequest>)
        -> Result<Response<wire::AllocatePartyResponse>, Status>
    {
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
        let parties: Vec<PartyId> = request.into_inner().parties.into_iter().map(PartyId).collect();
        let unique: BTreeSet<&PartyId> = parties.iter().collect();
        if unique.len() != parties.len() {
            return Err(Status::invalid_argument("parties: a party is named twice"));
        }
        Ok(Response::new(wire::GetPartiesResponse {
            party_details: PartyAdmin::get_parties(self, &parties).into_iter().map(details).collect() }))
    }

    async fn list_known_parties(&self, request: Request<wire::ListKnownPartiesRequest>)
        -> Result<Response<wire::ListKnownPartiesResponse>, Status>
    {
        let r = request.into_inner();
        let (page, next_page_token) = PartyAdmin::list_known_parties(self, &r.page_token, r.page_size, &r.filter_party)?;
        Ok(Response::new(wire::ListKnownPartiesResponse {
            party_details: page.into_iter().map(details).collect(), next_page_token }))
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
