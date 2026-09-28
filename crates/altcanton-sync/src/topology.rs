//! Piece 3's synchronizer half: the domain's topology as this process knows it,
//! fed by the mediator's read of its own stream, and the admin call that signs
//! and orders a topology transaction (T6).
//!
//! **One state, two readers.** The mediator judges every request against it at
//! the request's own sequence, and the admin call reads it to fill a serial and
//! to learn whether its own transaction folded. The mediator's loop is the only
//! writer, so the state moves in exactly the order the stream delivers.

use altcanton_chain::Orderer;
use altcanton_model::topology::{Mapping, Op, Topology, TopologyTransaction};
use altcanton_model::DomainId;
use altcanton_proto::topology::{decode_topology_transaction_bytes,
    encode_topology_transaction_bytes, hosting_from_wire, member_from_wire, op_from_wire};
use altcanton_proto::topology_proto::{order_topology_request, topology_admin_server::TopologyAdmin,
    OrderTopologyRequest, OrderTopologyResponse};
use altcanton_proto::{Envelope, SequencedMessage};
use altcanton_validation::topology::{check_and_fold, signing_hash, SignedTopologyTransaction};
use solana_keypair::Keypair;
use solana_signer::Signer;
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
        altcanton_chain::relay::MemberKeys::keyed(self.read().topology.members(seq))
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
        Mapping::Hosting { party, participant } => format!("{} on {participant}", party.0),
    }
}

/// The domain a synchronizer orders and its topology key's public half, which
/// is what every node checks a topology transaction against.
#[derive(Clone, Debug)]
pub struct TopologyKey {
    pub domain: DomainId,
    pub key: [u8; 32],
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
    /// Sign `tx` for this domain with the topology key.
    fn sign(&self, tx: TopologyTransaction) -> SignedTopologyTransaction {
        let signature = self.signer.sign_message(&signing_hash(&self.domain, &tx).0);
        SignedTopologyTransaction { tx, signature: signature.into() }
    }

    /// Fill the serial, refuse what the state would refuse, order, and wait
    /// for the mediator to read the sequence back.
    pub async fn order(&self, op: Op, mapping: Mapping) -> Result<(u64, u32), Status> {
        let (tx, dry_seq) = {
            let state = self.state.read();
            let serial = state.topology.last_serial(&mapping.key()).map_or(1, |s| s + 1);
            let tx = TopologyTransaction { op, serial, mapping };
            (tx, state.seen.map_or(0, |s| s + 1))
        };
        // **A dry run first**, so an operator's mistake costs no sequence and
        // the answer names the rule it broke.
        let mut dry = self.state.read().topology.clone();
        dry.fold(dry_seq, tx.clone()).map_err(|e| Status::failed_precondition(e.to_string()))?;
        let serial = tx.serial;
        let key = tx.mapping.key();
        let signed = self.sign(tx);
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
    async fn order(&self, request: Request<OrderTopologyRequest>)
        -> Result<Response<OrderTopologyResponse>, Status>
    {
        let req = request.into_inner();
        let op = op_from_wire(req.op).map_err(|e| Status::invalid_argument(e.to_string()))?;
        let mapping = match req.mapping.ok_or_else(|| Status::invalid_argument("no mapping"))? {
            order_topology_request::Mapping::Member(m) =>
                member_from_wire(m).map_err(|e| Status::invalid_argument(e.to_string()))?,
            order_topology_request::Mapping::Hosting(h) => hosting_from_wire(h),
        };
        let (sequence, serial) = TopologyAdminService::order(self, op, mapping).await?;
        Ok(Response::new(OrderTopologyResponse { sequence, serial }))
    }
}

/// The admin call's client half: order `mapping` under `op` through the
/// synchronizer at `url`, and return the sequence and serial it took. The demos
/// and the `altcanton-topology` binary both call it.
pub async fn order_remote(url: &str, op: Op, mapping: &Mapping)
    -> Result<(u64, u32), Box<dyn std::error::Error + Send + Sync>>
{
    use altcanton_proto::topology::{hosting_to_wire, member_to_wire, op_to_wire};
    use altcanton_proto::topology_proto::topology_admin_client::TopologyAdminClient;
    let wire = match mapping {
        Mapping::Member { id, key } => order_topology_request::Mapping::Member(member_to_wire(id, key)),
        Mapping::Hosting { party, participant } =>
            order_topology_request::Mapping::Hosting(hosting_to_wire(party, participant)),
    };
    let mut client = TopologyAdminClient::connect(url.to_string()).await?;
    let r = client.order(OrderTopologyRequest { op: op_to_wire(op), mapping: Some(wire) }).await?
        .into_inner();
    Ok((r.sequence, r.serial))
}
