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
use crate::{CatchUp, RelayService, SharedTopology, TopologyAdminService, TopologyKey, INBOX, SYNCHRONIZER};
use altcanton_chain::config::ChainConfig;
use altcanton_chain::reader::{self, Start};
use altcanton_chain::relay::MemberView;
use altcanton_chain::solana;
use altcanton_model::{DomainId, Topology};
use altcanton_proto::relay_proto::relay_server::RelayServer;
use altcanton_proto::topology_proto::topology_admin_server::TopologyAdminServer;
use altcanton_proto::SequencedMessage;
use altcanton_validation::topology::SigningKey;
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::path::PathBuf;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_stream::StreamExt;
use tonic::transport::server::TcpIncoming;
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
    /// Piece 4, N9's `D`, fixed in the counter when the counter is created.
    pub lock_ttl: u64,
    pub confirmation_timeout_ms: u64,
    pub deadline_backstop_ms: u64,
    /// What the mediator holds at most (issue #95).
    pub limits: crate::config::MediatorLimits,
    /// `--receipt-ttl-ms`: how long a relay receipt stays orderable (issue #128's design, D1).
    pub receipt_ttl: std::time::Duration,
}

/// The three tasks a running chain domain is. **Each one ending stops the domain**: the relay
/// server, the chain reader feeding the mediator, and the mediator.
pub struct Running {
    pub serving: JoinHandle<Result<(), BoxError>>,
    pub reading: JoinHandle<Result<(), BoxError>>,
    pub mediator: JoinHandle<Result<(), BoxError>>,
}

/// The genesis of a chain domain: the mediator alone, admitted under the topology key (T6), so
/// the reader can attribute the first topology transaction.
pub fn genesis(mediator: &str, topology_key: altcanton_model::PublicKey) -> Topology {
    Topology::genesis_with_members([(mediator.to_string(), Some(topology_key))])
}

/// Create the counter if it is absent, then start the mediator and serve `listener`.
pub async fn start(chain: &ChainConfig, cfg: ChainDomainConfig, listener: TcpListener) -> Result<Running, BoxError> {
    let relay_key = cfg.relay_keypair.pubkey();
    // Read before any task is spawned, so a failure here leaves nothing running.
    let listen = listener.local_addr()?;
    // Piece 4: the mediator orders with this process's `--keypair`, so that key alone may release
    // locks, and `--lock-ttl` is N9's `D`. Both are fixed when the counter is created.
    let mediator_key = chain.keypair.pubkey();
    let created = solana::initialize_if_absent(&chain.rpc(), &cfg.relay_keypair, &mediator_key, cfg.lock_ttl)
        .await?;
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
    // chain orders from the live head on: this piece persists no mediator state.
    let orderer = chain.orderer(&cfg.mediator, &members)?;
    let reading_config = chain.reader(&cfg.mediator, cfg.domain.as_str(), &members);
    let below = reader::live_head(&reading_config).await?;
    let stream = reader::read(reading_config, Start::Genesis).await?;
    // Issue #128: every receipt's deadline stays ahead of the latest record time this reader has
    // delivered, so the relay sees each delivery's stamp as the pump takes it.
    let observed = ObservedRecordTime::default();
    let stream = {
        let observed = observed.clone();
        stream.map(move |item| {
            if let Ok(d) = &item { observed.observe(d.message.record_time); }
            item
        })
    };
    let (tx, inbox) = mpsc::channel::<SequencedMessage>(INBOX);
    let key = TopologyKey { domain: cfg.domain.clone(), key: topology_key };
    let admin = TopologyAdminService { orderer: chain.orderer(&cfg.mediator, &members)?,
        sender: cfg.mediator.clone(), signer: topology_keypair.clone(), domain: cfg.domain.clone(),
        state: topology.clone() };
    let catch_up = CatchUp { below, topology: topology.clone(), key: key.clone(),
        node: SYNCHRONIZER.to_string() };
    let reading = tokio::spawn(async move {
        crate::pump(stream, tx, Some(catch_up)).await.map_err(BoxError::from)
    });
    tracing::info!(node = SYNCHRONIZER, mediator = %cfg.mediator, live_head = below,
        "mediator reading the chain from genesis");
    // K11: the topology key signs the mediator's verdicts.
    let mediator_cfg = MediatorConfig {
        mediator: cfg.mediator.clone(),
        parties: topology,
        confirmation_timeout_ms: cfg.confirmation_timeout_ms,
        deadline_backstop_ms: cfg.deadline_backstop_ms,
        topology_key: Some(key),
        domain: cfg.domain.clone(),
        signer: SigningKey::from_bytes(topology_keypair.secret_bytes()),
        limits: cfg.limits,
    };
    let mediator = tokio::spawn(async move {
        crate::mediator::run(orderer, mediator_cfg, inbox).await.map_err(BoxError::from)
    });

    let svc = RelayService::new(cfg.relay_keypair, members, cfg.batch_dir)
        .with_receipt_ttl(cfg.receipt_ttl).with_observed(observed);
    svc.adopt_undated().await?;
    tracing::info!(node = SYNCHRONIZER, %listen, domain = %cfg.domain, "relay listening");
    // `serve_with_incoming` ignores the builder's TCP options, so the incoming stream sets
    // TCP_NODELAY itself, as `serve(addr)` did by default before the listener was bound here.
    let incoming = TcpIncoming::from(listener).with_nodelay(Some(true));
    let serving = Server::builder().add_service(RelayServer::new(svc))
        .add_service(TopologyAdminServer::new(admin))
        .serve_with_incoming(incoming);
    let serving = tokio::spawn(async move { serving.await.map_err(BoxError::from) });
    Ok(Running { serving, reading, mediator })
}
