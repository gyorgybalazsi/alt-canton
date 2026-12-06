//! `--ordering solana`'s synchronizer, once its keys are in hand: the ordering counter, the
//! mediator reading the chain, and the relay and the admin call on one listener. **No sequencer
//! runs here.**
//!
//! **A library function rather than a block inside `main`** (issue #199), so that the binary and
//! `testing::ChainDomain` start a chain domain the same way. The binary reads its keys from
//! files and binds `--listen`; `ChainDomain` generates and funds its keys and binds an ephemeral
//! port.

use crate::config::MediatorConfig;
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
    pub deadline_offset: u64,
    pub deadline_backstop_ms: u64,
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
pub fn genesis(mediator: &str, topology_key: [u8; 32]) -> Topology {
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
    let topology_key = topology_keypair.pubkey().to_bytes();
    let topology = SharedTopology::new(genesis(&cfg.mediator, topology_key));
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
    let (tx, inbox) = mpsc::channel::<SequencedMessage>(INBOX);
    let key = TopologyKey { domain: cfg.domain.clone(), key: topology_key };
    let admin = TopologyAdminService { orderer: chain.orderer(&cfg.mediator, &members)?,
        sender: cfg.mediator.clone(), signer: topology_keypair.clone(), domain: cfg.domain.clone(),
        state: topology.clone() };
    let catch_up = CatchUp { below, topology: topology.clone(), key: key.clone(),
        node: SYNCHRONIZER.to_string() };
    // Issue #128: the relay learns from this reader which of its batches the chain ordered, and
    // how far the chain's record time has moved, which is what makes an unordered one an orphan.
    let svc = RelayService::new(cfg.relay_keypair, members, cfg.batch_dir);
    let orphans = svc.orphans();
    let stream = crate::relay::track(stream, orphans.clone());
    let reading = tokio::spawn(async move {
        crate::pump(stream, tx, Some(catch_up)).await.map_err(BoxError::from)
    });
    // Ends with the process. A sweep deletes nothing until the reader has moved the chain time.
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(crate::relay::SWEEP_INTERVAL);
        loop {
            tick.tick().await;
            orphans.sweep().await;
        }
    });
    tracing::info!(node = SYNCHRONIZER, mediator = %cfg.mediator, live_head = below,
        "mediator reading the chain from genesis");
    // K11: the topology key signs the mediator's verdicts.
    let mediator_cfg = MediatorConfig {
        mediator: cfg.mediator.clone(),
        parties: topology,
        deadline_offset: cfg.deadline_offset,
        deadline_backstop_ms: cfg.deadline_backstop_ms,
        topology_key: Some(key),
        domain: cfg.domain.clone(),
        signer: SigningKey::from_bytes(topology_keypair.secret_bytes()),
    };
    let mediator = tokio::spawn(async move {
        crate::mediator::run(orderer, mediator_cfg, inbox).await.map_err(BoxError::from)
    });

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
