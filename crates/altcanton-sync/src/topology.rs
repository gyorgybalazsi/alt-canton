//! Piece 3's synchronizer half: the domain's topology as this process knows it,
//! fed by the mediator's read of its own stream, and the admin call that signs
//! and orders a topology transaction (T6). Piece 5's admin call also takes the
//! consenting keys' co-signatures, which its client gathers from key files.
//!
//! **One state, two readers.** The mediator judges every request against it at
//! the request's own sequence, and the admin call reads it to fill a serial and
//! to learn whether its own transaction folded. The mediator's loop is the only
//! writer, so the state moves in exactly the order the stream delivers.

use altcanton_chain::Orderer;
use altcanton_model::topology::{Mapping, Op, Topology, TopologyTransaction};
use altcanton_model::{DomainId, PublicKey};
use altcanton_validation::topology::SigningKey;
use altcanton_proto::topology::{co_signatures_from_wire, decode_topology_transaction_bytes,
    encode_topology_transaction_bytes, hosting_from_wire, member_from_wire, op_from_wire,
    party_key_from_wire, vetted_package_from_wire, domain_parameters_from_wire, domain_parameters_to_wire,
    domain_key_from_wire, domain_key_to_wire};
use altcanton_proto::topology_proto::{order_topology_request, prepare_topology_request,
    topology_admin_server::TopologyAdmin, OrderTopologyRequest, OrderTopologyResponse,
    PrepareTopologyRequest, PrepareTopologyResponse, LineageRequest, LineageResponse};
use altcanton_proto::{Envelope, SequencedMessage};
use altcanton_validation::topology::{check_and_fold, check_consent, signing_hash,
    SignedTopologyTransaction};
use solana_keypair::Keypair;
use std::fmt;
use std::sync::{Arc, RwLock, RwLockReadGuard};
use std::time::Duration;
use tonic::{Request, Response, Status};

/// The topology and the last sequence the mediator has read, folded or not.
/// `seen` is what the admin call waits on: a refused transaction moves nothing
/// else.
#[derive(Debug, Default)]
pub struct TopologyState {
    pub topology: Topology,
    pub seen: Option<u64>,
}

/// The shared state. A `std` lock, never held across an `.await`: every reader
/// takes it, reads, and drops it within one statement.
///
/// **`folds` counts the messages that folded at least one transaction** (issue #387), so a reader that must act on
/// a change, such as the member authentication's revocation, waits on it rather than polling.
#[derive(Clone, Debug)]
pub struct SharedTopology {
    state: Arc<RwLock<TopologyState>>,
    folds: Arc<tokio::sync::watch::Sender<u64>>,
}

impl Default for SharedTopology {
    fn default() -> SharedTopology { SharedTopology::new(Topology::default()) }
}

impl SharedTopology {
    pub fn new(genesis: Topology) -> SharedTopology {
        SharedTopology { state: Arc::new(RwLock::new(TopologyState { topology: genesis, seen: None })),
            folds: Arc::new(tokio::sync::watch::Sender::new(0)) }
    }

    /// A read of the state. A poisoned lock means a reader panicked holding it,
    /// and no reader mutates, so the state behind it is whole.
    pub fn read(&self) -> RwLockReadGuard<'_, TopologyState> {
        self.state.read().unwrap_or_else(|e| e.into_inner())
    }

    /// A receiver that changes after every message that folded at least one transaction
    /// (issue #387). It changes once the fold is visible to [`SharedTopology::read`].
    pub fn folds(&self) -> tokio::sync::watch::Receiver<u64> {
        self.folds.subscribe()
    }

    /// Fold every topology transaction `msg` carries, then record that the
    /// mediator has read `msg`. The mediator calls it once per delivery, before
    /// anything else reads the delivery, so a request ordered at `s + 1` is
    /// judged against a transaction ordered at `s`.
    ///
    /// **Every rejection is a WARN and nothing more** (T11). **Without a key
    /// nothing folds**: a synchronizer configured with no topology key keeps its
    /// genesis, which is what every test that builds one from pairs expects.
    ///
    /// **A topology transaction must travel alone** (#315 R1): in a message whose broadcast
    /// envelopes carry anything else, every topology transaction is refused, as a participant
    /// refuses it (`altcanton_proto::topology::mixes_topology`), so both sides fold the same.
    pub fn fold_message(&self, node: &str, key: Option<&TopologyKey>, msg: &SequencedMessage) {
        let folded = self.fold_locked(node, key, msg);
        // After the lock drops, so a woken reader sees the fold.
        if folded {
            self.folds.send_modify(|n| *n += 1);
        }
    }

    fn fold_locked(&self, node: &str, key: Option<&TopologyKey>, msg: &SequencedMessage) -> bool {
        let mut folded = false;
        let mut state = self.state.write().unwrap_or_else(|e| e.into_inner());
        if altcanton_proto::topology::mixes_topology(&msg.envelopes) {
            tracing::warn!(node, seq = msg.sequence, sender = %msg.sender,
                "refused the topology transactions of a message that broadcasts anything else; \
                 a topology transaction must travel alone");
            state.seen = Some(msg.sequence);
            return false;
        }
        for env in &msg.envelopes {
            let Ok(signed) = decode_topology_transaction_bytes(&env.payload) else { continue };
            let Some(key) = key else {
                tracing::warn!(node, seq = msg.sequence, sender = %msg.sender,
                    "a topology transaction, and this synchronizer has no topology key to check it");
                continue;
            };
            match check_and_fold(&mut state.topology, &key.domain, &key.key, msg.sequence, &signed,
                env.recipients.is_empty())
            {
                Ok(()) => {
                    folded = true;
                    tracing::info!(node, seq = msg.sequence, op = signed.tx.op.as_str(),
                        serial = signed.tx.serial, mapping = %describe(&signed.tx.mapping),
                        "folded a topology transaction")
                }
                Err(e) => tracing::warn!(node, seq = msg.sequence, sender = %msg.sender,
                    op = signed.tx.op.as_str(), serial = signed.tx.serial,
                    mapping = %describe(&signed.tx.mapping), reason = %e,
                    "refused a topology transaction"),
            }
        }
        state.seen = Some(msg.sequence);
        folded
    }
}

/// The chain's member lists, read off this synchronizer's topology (piece 3). The relay and the
/// mediator's reader and submitter each hold one.
impl altcanton_chain::relay::MemberHistory for SharedTopology {
    fn members_at(&self, seq: u64) -> altcanton_chain::relay::MemberKeys {
        altcanton_chain::relay::MemberKeys::keyed(chain_members(self.read().topology.members(seq)))
    }
    fn folded(&self) -> Option<u64> { self.read().seen }
}

impl From<Topology> for SharedTopology {
    fn from(t: Topology) -> SharedTopology { SharedTopology::new(t) }
}

/// One line per mapping, for events. Names a party: the synchronizer's own log
/// is local, the same split `check_tree` makes.
pub fn describe(m: &Mapping) -> String {
    match m {
        Mapping::Member { id, key: Some(_) } => format!("member {id} (keyed)"),
        Mapping::Member { id, key: None } => format!("member {id}"),
        // A single host keeps piece 3's line; piece 6's names every host's permission and the threshold.
        Mapping::Hosting { party, .. } if let Some(host) = m.sole_host() => format!("{} on {host}", party.0),
        Mapping::Hosting { party, threshold, hosts } => format!("{} on {} ({threshold} of {})", party.0,
            hosts.iter().map(|(h, p)| format!("{h}:{}", p.as_str())).collect::<Vec<_>>().join(","), hosts.len()),
        Mapping::PartyKey { party, .. } => format!("{}'s own key", party.0),
        Mapping::VettedPackage { participant, module, package, version, source } =>
            format!("{participant} vets {module} {version} as package {package}, from source {source}"),
        Mapping::DomainParameters { ledger_time_tolerance_micros, reconciliation_interval_secs, signing_schemes } =>
            format!("ledger time tolerance {ledger_time_tolerance_micros} µs, reconciliation interval {reconciliation_interval_secs} s, \
                signing schemes {}", signing_schemes.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(",")),
        Mapping::DomainKey { key } => format!("topology key {}", key.fingerprint()),
    }
}

/// The domain a synchronizer orders and its genesis topology key's public half.
/// Every node checks a topology transaction against the key in force at its
/// sequence, which is this one until a `DomainKey` rotates it (#306, A4a).
#[derive(Clone, Debug)]
pub struct TopologyKey {
    pub domain: DomainId,
    pub key: PublicKey,
}

/// A topology's members as the chain's member list reads them: the Solana
/// path is Ed25519 only (the crypto agility design's §4.7), so a member whose
/// key is of any other scheme has no chain address and signs no order. Stage
/// B2 gives every member a chain address of its own.
pub fn chain_members(members: impl IntoIterator<Item = (String, Option<PublicKey>)>)
    -> Vec<(String, Option<[u8; 32]>)>
{
    members.into_iter().map(|(id, k)| (id, k.and_then(|k| k.as_ed25519()))).collect()
}

/// The topology keys this synchronizer holds (#306, A4a): the genesis key, the one every
/// node is configured with, and each key it may rotate to. It signs with whichever is in
/// force at the sequence it signs for, so a verdict for a request ordered before a rotation
/// is still the old key's. **It keeps every key while it runs**: a request ordered before a
/// rotation can settle long after it.
#[derive(Clone)]
pub struct TopologySigners {
    keys: Vec<SigningKey>,
}

impl TopologySigners {
    /// `genesis` and the keys a rotation may name, in any order.
    pub fn new(genesis: SigningKey, next: impl IntoIterator<Item = SigningKey>) -> TopologySigners {
        TopologySigners { keys: std::iter::once(genesis).chain(next).collect() }
    }

    /// The genesis key's public half, the one every node is configured with.
    pub fn genesis(&self) -> PublicKey { altcanton_validation::signature::public_key(&self.keys[0]) }

    /// The private half of `key`, when this synchronizer holds it.
    pub fn holding(&self, key: &PublicKey) -> Option<&SigningKey> {
        self.keys.iter().find(|k| altcanton_validation::signature::public_key(k) == *key)
    }

    /// The key in force at `seq` in `topology`. **A key this process does not hold is an
    /// error**, logged by the caller: the admin call refuses a rotation to a key it lacks,
    /// so only a restart without that key's file reaches it.
    pub fn at(&self, topology: &Topology, seq: u64) -> Result<&SigningKey, PublicKey> {
        let key = topology.topology_key(&self.genesis(), seq);
        self.holding(&key).ok_or(key)
    }

    /// The key in force once every fold so far takes effect, which signs the next
    /// topology transaction.
    pub fn latest(&self, topology: &Topology) -> Result<&SigningKey, PublicKey> {
        let key = topology.topology_key_latest(&self.genesis());
        self.holding(&key).ok_or(key)
    }
}

impl From<SigningKey> for TopologySigners {
    fn from(genesis: SigningKey) -> TopologySigners { TopologySigners::new(genesis, []) }
}

impl From<&Keypair> for TopologySigners {
    fn from(genesis: &Keypair) -> TopologySigners { SigningKey::from_bytes(genesis.secret_bytes()).into() }
}

impl From<Arc<Keypair>> for TopologySigners {
    fn from(genesis: Arc<Keypair>) -> TopologySigners { genesis.as_ref().into() }
}

/// Only the public halves: a debug line must never print a private key.
impl fmt::Debug for TopologySigners {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.keys.iter()
            .map(|k| altcanton_validation::signature::public_key(k).fingerprint())).finish()
    }
}

/// How long the admin call waits for its own sequence to be read back.
pub const ADMIN_WAIT: Duration = Duration::from_secs(60);

/// The admin call. It orders through `orderer` under `sender`: the in-memory
/// sequencer under the synchronizer's own name on the gRPC path, and the
/// mediator's submitter on the chain.
pub struct TopologyAdminService<O> {
    pub orderer: O,
    pub sender: String,
    /// The topology keys this synchronizer holds (A4a). The admin call signs with the
    /// key in force once every fold so far takes effect.
    pub signers: TopologySigners,
    pub domain: DomainId,
    pub state: SharedTopology,
}

impl<O> TopologyAdminService<O>
where
    O: Orderer + Send + Sync + 'static,
{
    /// Sign `tx` for this domain with `signer`, the topology key in force, beside its
    /// co-signatures. **A rotation is co-signed here too** (A4a), when the caller sent no
    /// co-signature: the admin call refuses a rotation to a key this process lacks, so it
    /// always holds the new key's private half.
    ///
    /// **An owner's mapping is not signed** (#315 R1): the client's co-signatures are its
    /// whole authority, as when a participant orders its own, and `signer` is `None`.
    fn sign(&self, signer: Option<&SigningKey>, tx: TopologyTransaction,
        mut co_signatures: Vec<altcanton_validation::topology::CoSignature>) -> SignedTopologyTransaction
    {
        let hash = signing_hash(&self.domain, &tx);
        if let Mapping::DomainKey { key } = &tx.mapping
            && tx.op == Op::Replace
            && co_signatures.is_empty()
            && let Some(next) = self.signers.holding(key)
        {
            co_signatures.push(altcanton_validation::signature::sign(next, &hash));
        }
        let signature = signer.map(|k| altcanton_validation::signature::sign(k, &hash));
        SignedTopologyTransaction { tx, signature, co_signatures }
    }

    /// The serial the next transaction on `mapping`'s key takes. A co-signer
    /// signs it (K8), so the client asks before it signs.
    pub fn prepare(&self, mapping: &Mapping) -> u32 {
        self.state.read().topology.last_serial(&mapping.key()).map_or(1, |s| s + 1)
    }

    /// Two calls at once each sign with the key in force when they start, so a call ordered
    /// just after a rotation it raced is refused by the fold as `BadSignature` and burns a
    /// sequence; the caller orders it again.
    ///
    /// Check the serial, refuse what the state would refuse, order, and wait
    /// for the mediator to read the sequence back. `serial` 0 fills it in,
    /// which serves only a transaction that needs no consent.
    pub async fn order(&self, op: Op, mapping: Mapping, serial: u32,
        co_signatures: Vec<altcanton_validation::topology::CoSignature>) -> Result<(u64, u32), Status>
    {
        if let Mapping::DomainKey { key } = &mapping
            && op == Op::Replace
            && self.signers.holding(key).is_none()
        {
            return Err(Status::failed_precondition(format!(
                "this synchronizer does not hold topology key {}; start it with that key's keypair \
                 file as --next-topology-keypair, then rotate", key.fingerprint())));
        }
        let (tx, dry_seq, signer) = {
            let state = self.state.read();
            // #315 R1: only the domain's own mappings need the topology key in force.
            let signer = if mapping.domain_owned() {
                Some(self.signers.latest(&state.topology).map_err(|key| Status::failed_precondition(
                    format!("this synchronizer does not hold topology key {}, the one in force", key.fingerprint())))?
                    .clone())
            } else {
                None
            };
            let next = state.topology.last_serial(&mapping.key()).map_or(1, |s| s + 1);
            if serial != 0 && serial != next {
                return Err(Status::failed_precondition(format!(
                    "serial {serial}, and the next one on this mapping is {next}; prepare again")));
            }
            let tx = TopologyTransaction { op, serial: next, mapping };
            (tx, state.seen.map_or(0, |s| s + 1), signer)
        };
        let serial = tx.serial;
        let key = tx.mapping.key();
        let signed = self.sign(signer.as_ref(), tx, co_signatures);
        // **A dry run first**, so an operator's mistake costs no sequence and
        // the answer names the rule it broke, consent included. The topology
        // signature is this process's own, so the dry run skips it. It reads the
        // live state, never a copy of it (#315 R7): a copy costs the whole topology
        // per call, about 2.2 s at a million parties.
        {
            let state = self.state.read();
            if let Some(signer) = &signer {
                altcanton_validation::topology::check_topology_key_scheme(
                    &altcanton_validation::signature::public_key(signer),
                    &signed.tx).map_err(|e| Status::failed_precondition(e.to_string()))?;
            }
            check_consent(&state.topology, &self.domain, &signed)
                .map_err(|e| Status::failed_precondition(e.to_string()))?;
            state.topology.check_fold(dry_seq, &signed.tx)
                .map_err(|e| Status::failed_precondition(e.to_string()))?;
        }
        let seq = self.orderer
            .submit(self.sender.clone(), vec![Envelope::broadcast(encode_topology_transaction_bytes(&signed))])
            .await
            .map_err(|e| Status::unavailable(e.to_string()))?;
        tracing::info!(node = %self.sender, seq, op = op.as_str(), serial,
            mapping = %describe(&signed.tx.mapping), "ordered a topology transaction");
        let deadline = tokio::time::Instant::now() + ADMIN_WAIT;
        loop {
            {
                let state = self.state.read();
                if state.seen.is_some_and(|s| s >= seq) {
                    return if folded_as_ordered(&state.topology, &key, seq, &signed.tx) {
                        Ok((seq, serial))
                    } else {
                        Err(Status::aborted(format!(
                            "the transaction was ordered at sequence {seq} and refused there; \
                             the synchronizer's log says why")))
                    };
                }
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(Status::deadline_exceeded(format!(
                    "ordered at sequence {seq}, and the mediator has not read it back")));
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}

#[tonic::async_trait]
impl<O> TopologyAdmin for TopologyAdminService<O>
where
    O: Orderer + Send + Sync + 'static,
{
    async fn prepare(&self, request: Request<PrepareTopologyRequest>)
        -> Result<Response<PrepareTopologyResponse>, Status>
    {
        let invalid = |e: altcanton_proto::codec::CodecError| Status::invalid_argument(e.to_string());
        let mapping = match request.into_inner().mapping.ok_or_else(|| Status::invalid_argument("no mapping"))? {
            prepare_topology_request::Mapping::Member(m) => member_from_wire(m).map_err(invalid)?,
            prepare_topology_request::Mapping::Hosting(h) => hosting_from_wire(h).map_err(invalid)?,
            prepare_topology_request::Mapping::PartyKey(k) => party_key_from_wire(k).map_err(invalid)?,
            prepare_topology_request::Mapping::VettedPackage(v) => vetted_package_from_wire(v).map_err(invalid)?,
            prepare_topology_request::Mapping::DomainParameters(p) => domain_parameters_from_wire(p).map_err(invalid)?,
            prepare_topology_request::Mapping::DomainKey(k) => domain_key_from_wire(k).map_err(invalid)?,
        };
        Ok(Response::new(PrepareTopologyResponse { serial: TopologyAdminService::prepare(self, &mapping),
            domain: self.domain.as_str().to_string() }))
    }

    async fn lineage(&self, request: Request<LineageRequest>) -> Result<Response<LineageResponse>, Status> {
        let LineageRequest { participant, module } = request.into_inner();
        let vettings = self.state.read().topology.lineage(&participant, &module, u64::MAX).into_iter()
            .map(|(package, version)| altcanton_proto::topology_proto::VettedPackage {
                participant: participant.clone(), module: module.clone(), package: package.0.to_vec(),
                source: Vec::new(), version: version.to_string() })
            .collect();
        Ok(Response::new(LineageResponse { vettings }))
    }

    async fn order(&self, request: Request<OrderTopologyRequest>)
        -> Result<Response<OrderTopologyResponse>, Status>
    {
        let req = request.into_inner();
        let invalid = |e: altcanton_proto::codec::CodecError| Status::invalid_argument(e.to_string());
        let op = op_from_wire(req.op).map_err(invalid)?;
        let mapping = match req.mapping.ok_or_else(|| Status::invalid_argument("no mapping"))? {
            order_topology_request::Mapping::Member(m) => member_from_wire(m).map_err(invalid)?,
            order_topology_request::Mapping::Hosting(h) => hosting_from_wire(h).map_err(invalid)?,
            order_topology_request::Mapping::PartyKey(k) => party_key_from_wire(k).map_err(invalid)?,
            order_topology_request::Mapping::VettedPackage(v) => vetted_package_from_wire(v).map_err(invalid)?,
            order_topology_request::Mapping::DomainParameters(p) => domain_parameters_from_wire(p).map_err(invalid)?,
            order_topology_request::Mapping::DomainKey(k) => domain_key_from_wire(k).map_err(invalid)?,
        };
        let co_signatures = co_signatures_from_wire(req.co_signatures).map_err(invalid)?;
        let (sequence, serial) =
            TopologyAdminService::order(self, op, mapping, req.serial, co_signatures).await?;
        Ok(Response::new(OrderTopologyResponse { sequence, serial }))
    }
}

/// A key that can co-sign a topology transaction for [`order_remote`]: a node's
/// [`SigningKey`] of any scheme (#285, stage B), or a Solana keypair, which is Ed25519.
pub trait CoSigner {
    /// Sign `hash`, the transaction's [`signing_hash`].
    fn co_sign(&self, hash: &altcanton_validation::hash::Hash) -> altcanton_validation::topology::CoSignature;
}

impl CoSigner for SigningKey {
    fn co_sign(&self, hash: &altcanton_validation::hash::Hash) -> altcanton_validation::topology::CoSignature {
        self.sign(hash)
    }
}

impl CoSigner for Keypair {
    fn co_sign(&self, hash: &altcanton_validation::hash::Hash) -> altcanton_validation::topology::CoSignature {
        SigningKey::from_bytes(self.secret_bytes()).sign(hash)
    }
}

/// Whether `tx`, ordered at `seq`, is what folded for `key`: the key's last entry is exactly it,
/// taking effect from `seq + 1`. **The serial alone does not say so** (#315 P1): an owner may now
/// order its own mapping directly, so another transaction can take the same serial first, and
/// this one is then refused as `BadSerial` while the serial still matches.
pub fn folded_as_ordered(topology: &Topology, key: &altcanton_model::MappingKey, seq: u64,
    tx: &TopologyTransaction) -> bool
{
    topology.last_entry(key) == Some((seq.saturating_add(1), tx))
}

/// The admin service as a synchronizer serves it, on either ordering path (issue #317): the client
/// certificate gate of `--tls-client-ca` outside (D1), then the admin token check of `--auth`
/// (D10), then the service. **One function for both paths**, so the `--ordering solana` path
/// cannot serve the service unwrapped while the gRPC path's tests stay green.
pub fn admin_service<O>(admin: TopologyAdminService<O>, tls: Option<&altcanton_auth::tls::ServerTls>,
    auth: &altcanton_auth::admin::AdminAuth)
    -> tonic::service::interceptor::InterceptedService<altcanton_auth::admin::AdminTokenService<
        altcanton_proto::topology_proto::topology_admin_server::TopologyAdminServer<TopologyAdminService<O>>>,
        altcanton_auth::tls::AdminGate>
where
    O: Orderer + Send + Sync + 'static,
{
    use altcanton_proto::topology_proto::topology_admin_server::TopologyAdminServer;
    tonic::service::interceptor::InterceptedService::new(auth.wrap(TopologyAdminServer::new(admin)),
        altcanton_auth::tls::AdminGate::for_listener(tls))
}

/// The admin call's client half: order `mapping` under `op` through the
/// synchronizer at `url`, co-signed by each of `co_signers`, and return the
/// sequence and serial it took. The demos and the `altcanton-topology` binary
/// both call it.
///
/// **The client builds the hash it signs itself.** It asks the synchronizer
/// only for the serial and the domain, so a synchronizer cannot have a member
/// sign a transaction other than the one this call names.
/// `tls` is the client's TLS, for an `https://` `url` (issue #317's design, D1), and `token` the
/// admin user's bearer token, for a synchronizer under `--auth` (D10).
pub async fn order_remote(url: &str, tls: Option<&altcanton_auth::tls::ClientTls>,
    token: Option<&altcanton_auth::layer::Bearer>, op: Op, mapping: &Mapping, co_signers: &[&dyn CoSigner])
    -> Result<(u64, u32), Box<dyn std::error::Error + Send + Sync>>
{
    use altcanton_proto::topology::{co_signatures_to_wire, hosting_to_wire, member_to_wire,
        op_to_wire, party_key_to_wire, vetted_package_to_wire};
    use altcanton_proto::topology_proto::topology_admin_client::TopologyAdminClient;
    let (order_wire, prepare_wire) = match mapping {
        Mapping::Member { id, key } => (order_topology_request::Mapping::Member(member_to_wire(id, key)),
            prepare_topology_request::Mapping::Member(member_to_wire(id, key))),
        Mapping::Hosting { party, threshold, hosts } =>
            (order_topology_request::Mapping::Hosting(hosting_to_wire(party, *threshold, hosts)),
             prepare_topology_request::Mapping::Hosting(hosting_to_wire(party, *threshold, hosts))),
        Mapping::PartyKey { party, keys } =>
            (order_topology_request::Mapping::PartyKey(party_key_to_wire(party, keys)),
             prepare_topology_request::Mapping::PartyKey(party_key_to_wire(party, keys))),
        Mapping::VettedPackage { participant, module, package, version, source } =>
            (order_topology_request::Mapping::VettedPackage(vetted_package_to_wire(participant, module, package, version, source)),
             prepare_topology_request::Mapping::VettedPackage(vetted_package_to_wire(participant, module, package, version, source))),
        Mapping::DomainParameters { ledger_time_tolerance_micros: t, reconciliation_interval_secs: i, signing_schemes: s } =>
            (order_topology_request::Mapping::DomainParameters(domain_parameters_to_wire(*t, *i, s)),
             prepare_topology_request::Mapping::DomainParameters(domain_parameters_to_wire(*t, *i, s))),
        Mapping::DomainKey { key } => (order_topology_request::Mapping::DomainKey(domain_key_to_wire(key)),
            prepare_topology_request::Mapping::DomainKey(domain_key_to_wire(key))),
    };
    let mut client = TopologyAdminClient::new(altcanton_auth::tls::endpoint(url, tls)?.connect().await?);
    let prepared = client.prepare(altcanton_auth::layer::Bearer::request(token, PrepareTopologyRequest { mapping: Some(prepare_wire) })).await?
        .into_inner();
    let domain = DomainId::new(prepared.domain)?;
    let tx = TopologyTransaction { op, serial: prepared.serial, mapping: mapping.clone() };
    let hash = signing_hash(&domain, &tx);
    let co_signatures: Vec<altcanton_validation::topology::CoSignature> = co_signers.iter()
        .map(|k| k.co_sign(&hash)).collect();
    let r = client.order(altcanton_auth::layer::Bearer::request(token, OrderTopologyRequest { op: op_to_wire(op), mapping: Some(order_wire),
        co_signatures: co_signatures_to_wire(&co_signatures), serial: prepared.serial })).await?
        .into_inner();
    Ok((r.sequence, r.serial))
}

/// The builds `participant` vets for `module` on the synchronizer at `url`, as its topology
/// stands, each with its version (the smart contract upgrading design, U3). `token` as
/// [`order_remote`]'s.
pub async fn lineage_remote(url: &str, tls: Option<&altcanton_auth::tls::ClientTls>,
    token: Option<&altcanton_auth::layer::Bearer>, participant: &str, module: &str)
    -> Result<Vec<(altcanton_model::PackageId, altcanton_model::schema::Version)>, Box<dyn std::error::Error + Send + Sync>>
{
    use altcanton_proto::topology_proto::topology_admin_client::TopologyAdminClient;
    let mut client = TopologyAdminClient::new(altcanton_auth::tls::endpoint(url, tls)?.connect().await?);
    let r = client.lineage(altcanton_auth::layer::Bearer::request(token,
        LineageRequest { participant: participant.into(), module: module.into() })).await?
        .into_inner();
    r.vettings.into_iter().map(|v| {
        let package = altcanton_model::PackageId(v.package.as_slice().try_into()
            .map_err(|_| format!("the synchronizer answered a package of {} bytes", v.package.len()))?);
        Ok((package, altcanton_model::schema::Version::parse(&v.version)?))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use altcanton_model::PartyId;
    use altcanton_validation::testing::{member_key, topology_key, topology_public};
    use altcanton_validation::topology::{co_sign, sign, unsigned};

    fn dom() -> DomainId { DomainId::default_domain() }

    fn msg(sequence: u64, envelopes: Vec<Envelope>) -> SequencedMessage {
        SequencedMessage { sequence, sender: "p1".into(), envelopes, domain: "default".into(),
            nullifiers: vec![], release: None, record_time: 0 }
    }

    /// A hosting of `name` on p1, co-signed by p1 alone and not by the topology key (#315 R1).
    fn hosting(name: &str) -> Vec<u8> {
        let p1 = altcanton_validation::signature::public_key(&member_key("p1"));
        let tx = TopologyTransaction { op: Op::Replace, serial: 1,
            mapping: Mapping::single_host(PartyId::with_fingerprint(name, &p1), "p1") };
        let co = co_sign(&member_key("p1"), &dom(), &tx);
        encode_topology_transaction_bytes(&SignedTopologyTransaction { co_signatures: vec![co], ..unsigned(tx) })
    }

    /// #315 R1 on the mediator's side: an owner's hosting folds without the topology key, and a
    /// topology transaction broadcast beside anything else is refused, as a participant refuses
    /// it; beside an envelope addressed to the mediator alone it still folds, because a
    /// participant never sees that envelope.
    #[test]
    fn the_mediator_refuses_topology_broadcast_beside_anything_else() {
        let state = SharedTopology::new(Topology::genesis());
        let key = TopologyKey { domain: dom(), key: topology_public() };
        let p1 = altcanton_validation::signature::public_key(&member_key("p1"));
        let member = TopologyTransaction { op: Op::Replace, serial: 1,
            mapping: Mapping::Member { id: "p1".into(), key: Some(p1.clone()) } };
        let co = co_sign(&member_key("p1"), &dom(), &member);
        let admit = SignedTopologyTransaction { co_signatures: vec![co], ..sign(&topology_key(), &dom(), member) };
        state.fold_message("mediator", Some(&key), &msg(0, vec![Envelope::broadcast(encode_topology_transaction_bytes(&admit))]));
        state.fold_message("mediator", Some(&key), &msg(1, vec![Envelope::broadcast(hosting("dave"))]));
        state.fold_message("mediator", Some(&key), &msg(2, vec![Envelope::broadcast(hosting("erin")),
            Envelope::broadcast(b"not topology".to_vec())]));
        state.fold_message("mediator", Some(&key), &msg(3, vec![Envelope::broadcast(hosting("frank")),
            Envelope::to(vec!["mediator".into()], b"a tree".to_vec())]));
        let s = state.read();
        let hosted = |name| s.topology.hosts(&PartyId::with_fingerprint(name, &p1), u64::MAX).map(str::to_string);
        assert_eq!(hosted("dave").as_deref(), Some("p1"));
        assert_eq!(hosted("erin"), None);
        assert_eq!(hosted("frank").as_deref(), Some("p1"));
        assert_eq!(s.seen, Some(3), "a refused message still moves what the mediator has read");
    }

    /// #315 P1: the admin call answers Ok only for the transaction it ordered. Here an owner
    /// ordered its own hosting of dave at serial 1, sequence 1, and the admin call's own hosting
    /// of dave at the same serial, ordered at 2, was refused: the serial matches, the answer
    /// must still be no.
    #[test]
    fn the_admin_call_knows_its_own_transaction_from_another_at_the_same_serial() {
        let p1 = altcanton_validation::signature::public_key(&member_key("p1"));
        let dave = PartyId::with_fingerprint("dave", &p1);
        let mut t = Topology::genesis();
        t.fold(0, TopologyTransaction { op: Op::Replace, serial: 1,
            mapping: Mapping::Member { id: "p1".into(), key: Some(p1.clone()) } }).unwrap();
        let theirs = TopologyTransaction { op: Op::Replace, serial: 1, mapping: Mapping::single_host(dave.clone(), "p1") };
        let ours = TopologyTransaction { op: Op::Replace, serial: 1,
            mapping: Mapping::Hosting { party: dave, threshold: 1,
                hosts: [("p1".to_string(), altcanton_model::Permission::Confirmation)].into() } };
        t.fold(1, theirs.clone()).unwrap();
        assert!(t.fold(2, ours.clone()).is_err());
        let key = ours.mapping.key();
        assert_eq!(t.last_serial(&key), Some(ours.serial), "the serial alone would say yes");
        assert!(!folded_as_ordered(&t, &key, 2, &ours));
        assert!(folded_as_ordered(&t, &key, 1, &theirs));
        assert!(!folded_as_ordered(&t, &key, 2, &theirs), "folded, but not at the sequence asked about");
    }
}
