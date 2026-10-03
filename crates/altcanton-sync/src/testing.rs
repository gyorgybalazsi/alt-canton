//! One chain domain run in this process: a counter on a running validator, the relay and the
//! admin call on one ephemeral port, and the mediator reading the chain. It is the synchronizer
//! binary's `on_chain` with the keys generated and funded here rather than read from files.
//!
//! **Behind the `testing` feature**, because it funds its keys from the validator's faucet, which
//! only a local validator has. The multi-domain demo and `altcanton-participant`'s chain
//! end-to-end test both start two of these on one validator: two relay keys, so two counters,
//! each numbering from 0.

use crate::config::MediatorConfig;
use crate::{CatchUp, RelayService, SharedTopology, TopologyAdminService, TopologyKey, SYNCHRONIZER};
use altcanton_chain::config::ChainConfig;
use altcanton_chain::reader::{self, Start};
use altcanton_chain::relay::MemberView;
use altcanton_chain::solana;
use altcanton_model::{DomainId, Topology};
use altcanton_proto::relay_proto::relay_server::RelayServer;
use altcanton_proto::topology_proto::topology_admin_server::TopologyAdminServer;
use altcanton_validation::topology::SigningKey;
use solana_address::Address;
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tonic::transport::Server;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

/// One running chain domain, and what a participant needs to join it.
pub struct ChainDomain {
    pub domain: DomainId,
    pub mediator: String,
    pub rpc_url: String,
    /// The relay and the admin call, on one port.
    pub relay_url: String,
    /// The relay's key, which the counter's address derives from.
    pub relay_key: Address,
    /// The mediator's key, which is also the domain's topology key and signs its verdicts (K11).
    pub topology_key: [u8; 32],
    /// Where the relay writes its batches. Removed on drop.
    pub batch_dir: PathBuf,
    /// The relay server, the chain reader's pump and the mediator. Aborted on drop, so no task
    /// outlives the batch directory it writes to.
    tasks: Vec<tokio::task::AbortHandle>,
}

impl ChainDomain {
    /// Start one domain on the validator at `rpc_url`. **It waits for a finalized slot first**,
    /// because `cargo xtask validator` returns as soon as it has spawned the validator, and
    /// neither an airdrop nor `initialize_if_absent` retries a chain that is not there yet.
    ///
    /// The relay and mediator keys are fresh each call, so each domain gets a fresh counter
    /// that numbers from 0, even on a ledger that holds an earlier run's.
    pub async fn start(rpc_url: &str, domain: DomainId, mediator: &str) -> Result<Self, BoxError> {
        let relay_keypair = Arc::new(Keypair::new());
        let relay_key = relay_keypair.pubkey();
        let mediator_keypair = Keypair::new();
        let topology_key = mediator_keypair.pubkey().to_bytes();
        let topology = SharedTopology::new(genesis(mediator, topology_key));
        let members = MemberView::new(topology.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let relay_url = format!("http://{}", listener.local_addr()?);
        // One directory per counter, so two domains, or two runs, never read each other's batches.
        let batch_dir = std::env::temp_dir().join(format!("altcanton-batches-{relay_key}"));
        std::fs::create_dir_all(&batch_dir)?;
        let mut this = ChainDomain { domain: domain.clone(), mediator: mediator.to_string(),
            rpc_url: rpc_url.to_string(), relay_url, relay_key, topology_key, batch_dir,
            tasks: Vec::new() };

        let chain = this.config(mediator_keypair);
        wait_for_chain(&chain).await?;
        this.fund(&relay_key).await?;
        this.fund(&chain.keypair.pubkey()).await?;
        // Piece 4: the mediator's key alone may release locks, at the synchronizer's default `D`.
        solana::initialize_if_absent(&chain.rpc(), &relay_keypair, &chain.keypair.pubkey(),
            crate::order_locks::DEFAULT_LOCK_TTL).await?;

        let relay = RelayService::new(relay_keypair, members.clone(), this.batch_dir.clone());
        let admin = TopologyAdminService { orderer: chain.orderer(mediator, &members)?,
            sender: mediator.to_string(), signer: Arc::new(chain.keypair.insecure_clone()),
            domain: domain.clone(), state: topology.clone() };
        // Each task logs how it ended, an `Ok` included: the binary's `on_chain` treats each one
        // ending as fatal, and here nothing else would say the domain stopped.
        let name = domain.clone();
        let serving = Server::builder()
            .add_service(RelayServer::new(relay))
            .add_service(TopologyAdminServer::new(admin))
            .serve_with_incoming(tokio_stream::wrappers::TcpListenerStream::new(listener));
        this.tasks.push(tokio::spawn(async move {
            match serving.await {
                Ok(()) => tracing::error!(node = SYNCHRONIZER, domain = %name, "the relay server ended"),
                Err(e) => tracing::error!(node = SYNCHRONIZER, domain = %name, error = %e, "the relay server stopped"),
            }
        }).abort_handle());

        // The mediator reads from genesis and settles only from the live head (T9), as `on_chain`
        // does. Started before this returns, so it is reading when the first request is ordered.
        let orderer = chain.orderer(mediator, &members)?;
        let reading = chain.reader(mediator, domain.as_str(), &members);
        let below = reader::live_head(&reading).await?;
        let stream = reader::read(reading, Start::Genesis).await?;
        let (tx, inbox) = mpsc::channel(1024);
        let key = TopologyKey { domain: domain.clone(), key: topology_key };
        let catch_up = CatchUp { below, topology: topology.clone(), key: key.clone(),
            node: SYNCHRONIZER.to_string() };
        let name = domain.clone();
        this.tasks.push(tokio::spawn(async move {
            match crate::pump(stream, tx, Some(catch_up)).await {
                Ok(()) => tracing::error!(node = SYNCHRONIZER, domain = %name, "the chain reader ended"),
                Err(e) => tracing::error!(node = SYNCHRONIZER, domain = %name, error = %e, "the chain reader stopped"),
            }
        }).abort_handle());
        let cfg = MediatorConfig {
            mediator: mediator.to_string(),
            parties: topology,
            deadline_offset: 20,
            deadline_backstop_ms: 30_000,
            topology_key: Some(key),
            domain: domain.clone(),
            signer: SigningKey::from_bytes(chain.keypair.secret_bytes()),
        };
        this.tasks.push(tokio::spawn(async move {
            match crate::mediator::run(orderer, cfg, inbox).await {
                Ok(()) => tracing::error!(node = SYNCHRONIZER, domain = %domain, "the mediator's inbox closed"),
                Err(e) => tracing::error!(node = SYNCHRONIZER, domain = %domain, error = %e, "the mediator stopped"),
            }
        }).abort_handle());
        Ok(this)
    }

    /// A node's configuration on this domain, under its own `keypair`.
    pub fn config(&self, keypair: Keypair) -> ChainConfig {
        ChainConfig {
            rpc_url: self.rpc_url.clone(),
            relay: self.relay_url.clone(),
            relay_key: self.relay_key,
            keypair,
            fetch_timeout: reader::DEFAULT_FETCH_TIMEOUT,
            finality_timeout: altcanton_chain::config::DEFAULT_FINALITY_TIMEOUT,
            poll_interval: reader::DEFAULT_POLL_INTERVAL,
        }
    }

    /// The genesis a participant reading this domain starts from: the mediator alone, admitted
    /// under the topology key (T6), as the participant binary builds it for a chain domain.
    pub fn genesis(&self) -> Topology { genesis(&self.mediator, self.topology_key) }

    /// Airdrop to `key` from the validator's faucet and wait for finality, bounded at 30 s.
    /// **Only a local validator has a faucet**, so a cluster without one is an error here, not a
    /// panic.
    pub async fn fund(&self, key: &Address) -> Result<(), BoxError> {
        let rpc = self.config(Keypair::new()).rpc();
        rpc.request_airdrop(key, 10_000_000_000).await.map_err(|e| format!(
            "the airdrop to {key} at {} failed: {e}; this needs a local validator's faucet, \
             such as `cargo xtask validator`'s", self.rpc_url))?;
        let started = std::time::Instant::now();
        // `rpc` reads at finalized, so a balance here is a finalized one.
        while rpc.get_balance(key).await? == 0 {
            if started.elapsed() > Duration::from_secs(30) {
                return Err(format!("the airdrop to {key} at {} did not finalize within 30 s", self.rpc_url).into());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Ok(())
    }

    /// The counter's next sequence: one past the last it assigned.
    pub async fn counter_next(&self) -> Result<u64, BoxError> {
        let address = solana::counter_address(&self.relay_key);
        let account = self.config(Keypair::new()).rpc().get_account(&address).await?;
        // Anchor's eight-byte discriminator, the relay's key, then `next`, as `reader` reads it.
        let next = account.data.get(40..48).ok_or_else(|| format!(
            "the counter at {address} holds {} bytes, too few for its `next`", account.data.len()))?;
        Ok(u64::from_le_bytes(next.try_into()?))
    }
}

impl Drop for ChainDomain {
    fn drop(&mut self) {
        for task in &self.tasks {
            task.abort();
        }
        let _ = std::fs::remove_dir_all(&self.batch_dir);
    }
}

fn genesis(mediator: &str, topology_key: [u8; 32]) -> Topology {
    Topology::genesis_with_members([(mediator.to_string(), Some(topology_key))])
}

/// Wait until the chain has finalized a slot, bounded at 60 s. A preflight at finalized needs a
/// finalized bank that holds the ordering program, so "healthy" is not enough.
async fn wait_for_chain(chain: &ChainConfig) -> Result<(), BoxError> {
    let rpc = chain.rpc();
    let started = std::time::Instant::now();
    loop {
        if let Ok(slot) = rpc.get_slot().await
            && slot > 0
        {
            return Ok(());
        }
        if started.elapsed() > Duration::from_secs(60) {
            return Err(format!("the validator at {} did not finalize a slot within 60 s; \
                is `cargo xtask validator` running?", chain.rpc_url).into());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
