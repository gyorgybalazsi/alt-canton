//! `--ordering solana`'s synchronizer, once its keys are in hand: the ordering counter, the
//! mediator reading the chain, and the relay and the admin call on one listener. **No sequencer
//! runs here.**
//!
//! **A library function rather than a block inside `main`** (issue #199), so that the binary and
//! `testing::ChainDomain` start a chain domain the same way. The binary reads its keys from
//! files and binds `--listen`; `ChainDomain` generates and funds its keys and binds an ephemeral
//! port.

use crate::config::MediatorConfig;
use crate::relay::ObservedRecordTime;
use crate::{RelayService, SharedTopology, TopologyAdminService, TopologyKey, INBOX, SYNCHRONIZER};
use altcanton_chain::config::ChainConfig;
use altcanton_chain::reader::{self, Start};
use altcanton_chain::relay::MemberView;
use altcanton_chain::solana;
use altcanton_model::{DomainId, Topology};
use altcanton_proto::relay_proto::relay_server::RelayServer;
use altcanton_proto::topology_proto::topology_admin_server::TopologyAdminServer;
use altcanton_proto::SequencedMessage;
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tonic::service::interceptor::InterceptedService;
use tonic::transport::Server;

pub type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// What a chain domain needs beyond its `ChainConfig`, whose `keypair` is the mediator's key and
/// the domain's topology key.
pub struct ChainDomainConfig {
    pub mediator: String,
    pub domain: DomainId,
    /// The relay's key, which the counter's address derives from.
    pub relay_keypair: Arc<Keypair>,
    /// Where the relay writes its batches. It must exist.
    pub batch_dir: PathBuf,
    /// Piece 4, N9's `D`, in milliseconds of record time since issue #310, fixed in the counter
    /// (in microseconds) when the counter is created.
    pub lock_ttl_ms: u64,
    pub confirmation_timeout_ms: u64,
    pub deadline_backstop_ms: u64,
    /// What the mediator holds at most (issue #95).
    pub limits: crate::config::MediatorLimits,
    /// `--receipt-ttl-ms`: how long a relay receipt stays orderable (issue #128's design, D1).
    pub receipt_ttl: std::time::Duration,
    /// `--pruning-interval-ms`: how often the relay sweeps batches no order named and compacts
    /// ordered ones behind the prune point (D3, D5, Q5).
    pub pruning_interval: std::time::Duration,
    /// `--retention-ms` and `--retention-min-sequences` (D6, Q5, Q8).
    pub retention: crate::relay::Retention,
    /// `--listen`'s TLS (issue #317's design, D1). `None` serves plaintext.
    pub tls: Option<altcanton_auth::tls::ServerTls>,
    /// Who may call `TopologyAdmin` (issue #317's design, D10). The relay takes no token.
    pub admin_auth: altcanton_auth::admin::AdminAuth,
}

/// The three tasks a running chain domain is. **Each one ending stops the domain**: the relay
/// server, the chain reader feeding the mediator, and the mediator.
pub struct Running {
    pub serving: JoinHandle<Result<(), BoxError>>,
    pub reading: JoinHandle<Result<(), BoxError>>,
    pub mediator: JoinHandle<Result<(), BoxError>>,
}

/// A task aborted when this is dropped.
struct AbortOnDrop(JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) { self.0.abort(); }
}

/// The genesis of a chain domain: the mediator alone, admitted under the topology key (T6), so
/// the reader can attribute the first topology transaction.
pub fn genesis(mediator: &str, topology_key: altcanton_model::PublicKey) -> Topology {
    Topology::genesis_with_members([(mediator.to_string(), Some(topology_key))])
}

/// Issue #310: the counter's `lock_ttl`, in microseconds, must be strictly above the mediator's
/// confirmation timeout, as `--lock-ttl-ms` must. A counter created before lock TTLs were in record
/// time holds a count of sequences, 40 by default, which fails here.
pub fn check_counter_lock_ttl(held_ttl_us: u64, confirmation_timeout_ms: u64) -> Result<(), String> {
    let floor = confirmation_timeout_ms.saturating_mul(1_000);
    if held_ttl_us <= floor {
        return Err(format!("the ordering counter's lock TTL is {held_ttl_us} µs, not above the \
            confirmation timeout of {floor} µs: a counter created with another --lock-ttl-ms, or \
            before lock TTLs were in record time, needs a new relay key"));
    }
    Ok(())
}

/// Create the counter if it is absent, then start the mediator and serve `listener`.
pub async fn start(chain: &ChainConfig, cfg: ChainDomainConfig, listener: TcpListener) -> Result<Running, BoxError> {
    let relay_key = cfg.relay_keypair.pubkey();
    // Read before any task is spawned, so a failure here leaves nothing running.
    let listen = listener.local_addr()?;
    // Piece 4: the mediator orders with this process's `--keypair`, so that key alone may release
    // locks, and `--lock-ttl-ms` is N9's `D`. Both are fixed when the counter is created.
    let mediator_key = chain.keypair.pubkey();
    let created = solana::initialize_if_absent(&chain.rpc(), &cfg.relay_keypair, &mediator_key,
        cfg.lock_ttl_ms.saturating_mul(1_000)).await?;
    // Issue #310: a counter found keeps the `D` it was created with, so it must still cover the
    // mediator's deadline, or a lock could be taken over while its request may yet be approved.
    // A counter created before #310 holds 40, which read in microseconds fails here.
    // Read at finalized, so a counter another process created first may not be visible yet:
    // retried for up to a minute rather than refused.
    let mut held_ttl = None;
    for _ in 0..60 {
        held_ttl = solana::read_counter_lock_ttl(&chain.rpc(), &relay_key).await?;
        if held_ttl.is_some() { break; }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
    let held_ttl = held_ttl.ok_or("the ordering counter could not be read back after initialize")?;
    check_counter_lock_ttl(held_ttl, cfg.confirmation_timeout_ms)?;
    tracing::info!(node = SYNCHRONIZER, counter = %solana::counter_address(&relay_key), created,
        "the ordering counter is ready");

    // T6: on the chain the synchronizer's own `--keypair` is the topology key, and
    // the mediator's member entry is implied by genesis.
    let topology_keypair = Arc::new(chain.keypair.insecure_clone());
    let topology_key = altcanton_model::PublicKey::ed25519(topology_keypair.pubkey().to_bytes());
    let topology = SharedTopology::new(genesis(&cfg.mediator, topology_key.clone()));
    // Piece 3: the relay, the mediator's submitter and its reader all read the member list off
    // this one topology, which the pump and the mediator fold.
    let members = MemberView::new(topology.clone());
    // The mediator's own submitter and its own view of the chain. **It reads from genesis**
    // (T9), because every member and hosting is in that history, and it settles only what the
    // chain orders from the live head on. The history also holds every verdict it ordered
    // before, which it reads back so a restart forgets no settled root (issue #165).
    let orderer = chain.orderer(&cfg.mediator, &members)?;
    let mut reading_config = chain.reader(&cfg.mediator, cfg.domain.as_str(), &members);
    let below = reader::live_head(&reading_config).await?;
    // Issue #128, D7: below the live head the mediator folds topology and settles nothing, so a
    // batch the relay compacted there serves it the broadcast leaf it needs. Its own leaf of a
    // compacted batch above that would be a fault.
    reading_config.own_leaves_from = below;
    // Issue #128: one relay per batch directory, claimed before anything reads or writes it, and
    // held until the relay stops serving.
    let claim = crate::relay::claim_dir(&cfg.batch_dir)?;
    let svc = RelayService::new(cfg.relay_keypair, members.clone(), cfg.batch_dir)
        .with_receipt_ttl(cfg.receipt_ttl).with_observed(ObservedRecordTime::default());
    svc.adopt_undated().await?;
    // R3: the members' acknowledgements, read now so a damaged file stops the domain at start.
    let acks = svc.acknowledgements();
    let acknowledged = acks.load().await?;
    let orphans = svc.orphans();
    let candidates = orphans.scan().await?;
    let stream = reader::read(reading_config, Start::Genesis).await?;
    // Every delivery tells the relay its ordered root and record time, on the catch-up and the
    // live path alike: every receipt's deadline stays ahead of that time, and an orphan is a
    // batch whose deadline it has passed with no order naming it.
    let stream = crate::relay::track(stream, orphans.clone());
    let (tx, inbox) = mpsc::channel::<SequencedMessage>(INBOX);
    let key = TopologyKey { domain: cfg.domain.clone(), key: topology_key };
    let admin = TopologyAdminService { orderer: chain.orderer(&cfg.mediator, &members)?,
        sender: cfg.mediator.clone(), signers: topology_keypair.as_ref().into(), domain: cfg.domain.clone(),
        state: topology.clone() };
    let reading = tokio::spawn(async move {
        crate::pump(stream, tx).await.map_err(BoxError::from)
    });
    tracing::info!(node = SYNCHRONIZER, mediator = %cfg.mediator, live_head = below,
        "mediator reading the chain from genesis");
    // K11: the topology key signs the mediator's verdicts.
    let mediator_cfg = MediatorConfig {
        mediator: cfg.mediator.clone(),
        parties: topology.clone(),
        confirmation_timeout_ms: cfg.confirmation_timeout_ms,
        deadline_backstop_ms: cfg.deadline_backstop_ms,
        topology_key: Some(key),
        domain: cfg.domain.clone(),
        signers: topology_keypair.as_ref().into(),
        limits: cfg.limits,
    };
    let mediator = tokio::spawn(async move {
        crate::mediator::run_from(orderer, mediator_cfg, inbox, below).await.map_err(BoxError::from)
    });

    let interval = cfg.pruning_interval;
    let (retention, mediator_id, spans_of) = (cfg.retention, cfg.mediator.clone(), topology.clone());
    let sweeping = tokio::spawn(async move {
        let mut tick = tokio::time::interval(interval);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            orphans.sweep().await;
            // Issue #128, R4: compact behind the prune point.
            let acked = match acks.get().await {
                Ok(acked) => acked,
                Err(e) => {
                    tracing::error!(node = SYNCHRONIZER, error = %e,
                        "the relay cannot read its acknowledgements; it compacts nothing");
                    continue;
                }
            };
            let (spans, folded) = {
                let state = spans_of.read();
                (state.topology.member_spans(), state.seen.map_or(0, |s| s + 1))
            };
            let point = orphans.prune_point(&spans, &acked, &mediator_id, folded, below, retention);
            if point.forced > point.acknowledged {
                tracing::warn!(node = SYNCHRONIZER, point = point.point, acknowledged = point.acknowledged,
                    "the retention period forces the prune point past a member's acknowledgement; \
                     a member that has not read that far will stop as pruned");
            }
            let compacted = orphans.compact(point.point, members.clone()).await;
            if !compacted.is_empty() {
                tracing::info!(node = SYNCHRONIZER, compacted = compacted.len(), point = point.point,
                    whole = orphans.whole(), "relay compacted ordered batches behind the prune point");
            }
        }
    });
    tracing::info!(node = SYNCHRONIZER, %listen, domain = %cfg.domain, candidates, acknowledged,
        pruning_interval_ms = interval.as_millis() as u64, tls = cfg.tls.is_some(), "relay listening");
    // Issue #317: under `--tls-client-ca` the admin service alone requires a client certificate,
    // and under `--auth` an admin user's token (D10); the relay takes neither. `tls::serve` sets TCP_NODELAY on either path, as `serve(addr)` did by
    // default before the listener was bound here.
    let gate = altcanton_auth::tls::AdminGate::for_listener(cfg.tls.as_ref());
    let router = Server::builder().add_service(RelayServer::new(svc))
        .add_service(InterceptedService::new(cfg.admin_auth.wrap(TopologyAdminServer::new(admin)), gate));
    let serving = altcanton_auth::tls::serve(router, listener, cfg.tls.clone(), SYNCHRONIZER.to_string());
    // The claim and the sweep live exactly as long as this task: an abort drops both with it.
    let serving = tokio::spawn(async move {
        let (_claim, _sweeping) = (claim, AbortOnDrop(sweeping));
        serving.await.map_err(BoxError::from)
    });
    Ok(Running { serving, reading, mediator })
}
