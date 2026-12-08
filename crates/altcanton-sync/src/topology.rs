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
    party_key_from_wire, vetted_package_from_wire, domain_parameters_from_wire, domain_parameters_to_wire};
use altcanton_proto::topology_proto::{order_topology_request, prepare_topology_request,
    topology_admin_server::TopologyAdmin, OrderTopologyRequest, OrderTopologyResponse,
    PrepareTopologyRequest, PrepareTopologyResponse, LineageRequest, LineageResponse};
use altcanton_proto::{Envelope, SequencedMessage};
use altcanton_validation::topology::{check_and_fold, consent_and_fold, signing_hash,
    SignedTopologyTransaction};
use solana_keypair::Keypair;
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
#[derive(Clone, Debug, Default)]
pub struct SharedTopology(Arc<RwLock<TopologyState>>);

impl SharedTopology {
    pub fn new(genesis: Topology) -> SharedTopology {
        SharedTopology(Arc::new(RwLock::new(TopologyState { topology: genesis, seen: None })))
    }

    /// A read of the state. A poisoned lock means a reader panicked holding it,
    /// and no reader mutates, so the state behind it is whole.
    pub fn read(&self) -> RwLockReadGuard<'_, TopologyState> {
        self.0.read().unwrap_or_else(|e| e.into_inner())
    }

    /// Fold every topology transaction `msg` carries, then record that the
    /// mediator has read `msg`. The mediator calls it once per delivery, before
    /// anything else reads the delivery, so a request ordered at `s + 1` is
    /// judged against a transaction ordered at `s`.
    ///
    /// **Every rejection is a WARN and nothing more** (T11). **Without a key
    /// nothing folds**: a synchronizer configured with no topology key keeps its
    /// genesis, which is what every test that builds one from pairs expects.
    pub fn fold_message(&self, node: &str, key: Option<&TopologyKey>, msg: &SequencedMessage) {
        let mut state = self.0.write().unwrap_or_else(|e| e.into_inner());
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
                Ok(()) => tracing::info!(node, seq = msg.sequence, op = signed.tx.op.as_str(),
                    serial = signed.tx.serial, mapping = %describe(&signed.tx.mapping),
                    "folded a topology transaction"),
                Err(e) => tracing::warn!(node, seq = msg.sequence, sender = %msg.sender,
                    op = signed.tx.op.as_str(), serial = signed.tx.serial,
                    mapping = %describe(&signed.tx.mapping), reason = %e,
                    "refused a topology transaction"),
            }
        }
        state.seen = Some(msg.sequence);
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
    }
}

/// The domain a synchronizer orders and its topology key's public half, which
/// is what every node checks a topology transaction against.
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

/// How long the admin call waits for its own sequence to be read back.
pub const ADMIN_WAIT: Duration = Duration::from_secs(60);

/// The admin call. It orders through `orderer` under `sender`: the in-memory
/// sequencer under the synchronizer's own name on the gRPC path, and the
/// mediator's submitter on the chain.
pub struct TopologyAdminService<O> {
    pub orderer: O,
    pub sender: String,
    pub signer: Arc<Keypair>,
    pub domain: DomainId,
    pub state: SharedTopology,
}

impl<O> TopologyAdminService<O>
where
    O: Orderer + Send + Sync + 'static,
{
    /// Sign `tx` for this domain with the topology key, beside its co-signatures.
    fn sign(&self, tx: TopologyTransaction, co_signatures: Vec<altcanton_validation::topology::CoSignature>)
        -> SignedTopologyTransaction
    {
        let signer = SigningKey::from_bytes(self.signer.secret_bytes());
        let signature = altcanton_validation::signature::sign(&signer, &signing_hash(&self.domain, &tx));
        SignedTopologyTransaction { tx, signature, co_signatures }
    }

    /// The serial the next transaction on `mapping`'s key takes. A co-signer
    /// signs it (K8), so the client asks before it signs.
    pub fn prepare(&self, mapping: &Mapping) -> u32 {
        self.state.read().topology.last_serial(&mapping.key()).map_or(1, |s| s + 1)
    }

    /// Check the serial, refuse what the state would refuse, order, and wait
    /// for the mediator to read the sequence back. `serial` 0 fills it in,
    /// which serves only a transaction that needs no consent.
    pub async fn order(&self, op: Op, mapping: Mapping, serial: u32,
        co_signatures: Vec<altcanton_validation::topology::CoSignature>) -> Result<(u64, u32), Status>
    {
        let (tx, dry_seq) = {
            let state = self.state.read();
            let next = state.topology.last_serial(&mapping.key()).map_or(1, |s| s + 1);
            if serial != 0 && serial != next {
                return Err(Status::failed_precondition(format!(
                    "serial {serial}, and the next one on this mapping is {next}; prepare again")));
            }
            let tx = TopologyTransaction { op, serial: next, mapping };
            (tx, state.seen.map_or(0, |s| s + 1))
        };
        let serial = tx.serial;
        let key = tx.mapping.key();
        let signed = self.sign(tx, co_signatures);
        // **A dry run first**, so an operator's mistake costs no sequence and
        // the answer names the rule it broke, consent included. The topology
        // signature is this process's own, so the dry run skips it.
        let mut dry = self.state.read().topology.clone();
        altcanton_validation::topology::check_topology_key_scheme(
            &altcanton_validation::signature::public_key(&SigningKey::from_bytes(self.signer.secret_bytes())),
            &signed.tx).map_err(|e| Status::failed_precondition(e.to_string()))?;
        consent_and_fold(&mut dry, &self.domain, dry_seq, &signed)
            .map_err(|e| Status::failed_precondition(e.to_string()))?;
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
                    return if state.topology.last_serial(&key) == Some(serial) {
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
        };
        let co_signatures = co_signatures_from_wire(req.co_signatures).map_err(invalid)?;
        let (sequence, serial) =
            TopologyAdminService::order(self, op, mapping, req.serial, co_signatures).await?;
        Ok(Response::new(OrderTopologyResponse { sequence, serial }))
    }
}

/// The admin call's client half: order `mapping` under `op` through the
/// synchronizer at `url`, co-signed by each of `co_signers`, and return the
/// sequence and serial it took. The demos and the `altcanton-topology` binary
/// both call it.
///
/// **The client builds the hash it signs itself.** It asks the synchronizer
/// only for the serial and the domain, so a synchronizer cannot have a member
/// sign a transaction other than the one this call names.
pub async fn order_remote(url: &str, op: Op, mapping: &Mapping, co_signers: &[&Keypair])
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
        Mapping::PartyKey { party, key } =>
            (order_topology_request::Mapping::PartyKey(party_key_to_wire(party, key)),
             prepare_topology_request::Mapping::PartyKey(party_key_to_wire(party, key))),
        Mapping::VettedPackage { participant, module, package, version, source } =>
            (order_topology_request::Mapping::VettedPackage(vetted_package_to_wire(participant, module, package, version, source)),
             prepare_topology_request::Mapping::VettedPackage(vetted_package_to_wire(participant, module, package, version, source))),
        Mapping::DomainParameters { ledger_time_tolerance_micros: t, reconciliation_interval_secs: i, signing_schemes: s } =>
            (order_topology_request::Mapping::DomainParameters(domain_parameters_to_wire(*t, *i, s)),
             prepare_topology_request::Mapping::DomainParameters(domain_parameters_to_wire(*t, *i, s))),
    };
    let mut client = TopologyAdminClient::connect(url.to_string()).await?;
    let prepared = client.prepare(PrepareTopologyRequest { mapping: Some(prepare_wire) }).await?
        .into_inner();
    let domain = DomainId::new(prepared.domain)?;
    let tx = TopologyTransaction { op, serial: prepared.serial, mapping: mapping.clone() };
    let hash = signing_hash(&domain, &tx);
    let co_signatures: Vec<altcanton_validation::topology::CoSignature> = co_signers.iter()
        .map(|k| altcanton_validation::signature::sign(&SigningKey::from_bytes(k.secret_bytes()), &hash)).collect();
    let r = client.order(OrderTopologyRequest { op: op_to_wire(op), mapping: Some(order_wire),
        co_signatures: co_signatures_to_wire(&co_signatures), serial: prepared.serial }).await?
        .into_inner();
    Ok((r.sequence, r.serial))
}

/// The builds `participant` vets for `module` on the synchronizer at `url`, as its topology
/// stands, each with its version (the smart contract upgrading design, U3).
pub async fn lineage_remote(url: &str, participant: &str, module: &str)
    -> Result<Vec<(altcanton_model::PackageId, altcanton_model::schema::Version)>, Box<dyn std::error::Error + Send + Sync>>
{
    use altcanton_proto::topology_proto::topology_admin_client::TopologyAdminClient;
    let mut client = TopologyAdminClient::connect(url.to_string()).await?;
    let r = client.lineage(LineageRequest { participant: participant.into(), module: module.into() }).await?
        .into_inner();
    r.vettings.into_iter().map(|v| {
        let package = altcanton_model::PackageId(v.package.as_slice().try_into()
            .map_err(|_| format!("the synchronizer answered a package of {} bytes", v.package.len()))?);
        Ok((package, altcanton_model::schema::Version::parse(&v.version)?))
    }).collect()
}
