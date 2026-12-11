//! One chain domain run in this process: a counter on a running validator, the relay and the
//! admin call on one ephemeral port, and the mediator reading the chain. It is
//! `on_chain::start`, as the synchronizer binary runs it, with the keys generated and funded here
//! rather than read from files.
//!
//! **Behind the `testing` feature**, because it funds its keys from the validator's faucet, which
//! only a local validator has. The multi-domain demo and `altcanton-participant`'s chain
//! end-to-end test both start two of these on one validator: two relay keys, so two counters,
//! each numbering from 0.

use crate::config::{DEFAULT_DEADLINE_BACKSTOP_MS, DEFAULT_CONFIRMATION_TIMEOUT_MS};
use crate::on_chain::{self, BoxError, ChainDomainConfig, Running};
use crate::SYNCHRONIZER;
use altcanton_chain::config::ChainConfig;
use altcanton_chain::reader;
use altcanton_chain::solana;
use altcanton_model::{DomainId, Topology};
use solana_address::Address;
use solana_client::nonblocking::rpc_client::RpcClient;
use solana_commitment_config::CommitmentConfig;
use solana_keypair::Keypair;
use solana_signer::Signer;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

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
    pub topology_key: altcanton_model::PublicKey,
    /// Where the relay writes its batches. Removed on drop.
    pub batch_dir: PathBuf,
    /// The relay server, the chain reader's pump and the mediator. Aborted on drop, so no task
    /// outlives the batch directory it writes to.
    tasks: Vec<tokio::task::AbortHandle>,
}

/// The relay's retention settings for a [`ChainDomain`]. The defaults are the binary's.
#[derive(Clone, Copy, Debug)]
pub struct Retention {
    pub receipt_ttl: std::time::Duration,
    pub pruning_interval: std::time::Duration,
    /// `--retention-ms`: how old in record time a batch may be force-compacted.
    pub period: std::time::Duration,
    /// `--retention-min-sequences`.
    pub min_sequences: u64,
}

impl Default for Retention {
    fn default() -> Retention {
        Retention { receipt_ttl: crate::relay::DEFAULT_RECEIPT_TTL,
            pruning_interval: crate::relay::DEFAULT_PRUNING_INTERVAL,
            period: crate::relay::DEFAULT_RETENTION,
            min_sequences: crate::relay::DEFAULT_RETENTION_MIN_SEQUENCES }
    }
}

impl ChainDomain {
    /// Start one domain on the validator at `rpc_url`. **It waits for a finalized slot first**,
    /// because `just solana-validator` returns as soon as it has spawned the validator, and
    /// neither an airdrop nor `initialize_if_absent` retries a chain that is not there yet.
    ///
    /// The relay and mediator keys are fresh each call, so each domain gets a fresh counter
    /// that numbers from 0, even on a ledger that holds an earlier run's.
    pub async fn start(rpc_url: &str, domain: DomainId, mediator: &str) -> Result<Self, BoxError> {
        ChainDomain::start_with(rpc_url, domain, mediator, Retention::default()).await
    }

    /// [`ChainDomain::start`], with the relay's retention settings given (issue #128): a test
    /// shortens both to watch a sweep within seconds.
    pub async fn start_with(rpc_url: &str, domain: DomainId, mediator: &str, retention: Retention)
        -> Result<Self, BoxError>
    {
        let relay_keypair = Arc::new(Keypair::new());
        let relay_key = relay_keypair.pubkey();
        let mediator_keypair = Keypair::new();
        let topology_key = altcanton_model::PublicKey::ed25519(mediator_keypair.pubkey().to_bytes());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let relay_url = format!("http://{}", listener.local_addr()?);
        // One directory per counter, so two domains, or two runs, never read each other's batches.
        let batch_dir = std::env::temp_dir().join(format!("altcanton-batches-{relay_key}"));
        std::fs::create_dir_all(&batch_dir)?;
        let mut this = ChainDomain { domain: domain.clone(), mediator: mediator.to_string(),
            rpc_url: rpc_url.to_string(), relay_url, relay_key, topology_key,
            batch_dir: batch_dir.clone(), tasks: Vec::new() };

        // Issue #200: the two airdrops wait for finality together, not one after the other.
        let chain = this.config(mediator_keypair);
        let mediator_key = chain.keypair.pubkey();
        tokio::try_join!(fund(rpc_url, &relay_key), fund(rpc_url, &mediator_key))?;
        let cfg = ChainDomainConfig { mediator: mediator.to_string(), domain: domain.clone(),
            relay_keypair, batch_dir, lock_ttl_ms: crate::order_locks::DEFAULT_LOCK_TTL_MS,
            confirmation_timeout_ms: DEFAULT_CONFIRMATION_TIMEOUT_MS, deadline_backstop_ms: DEFAULT_DEADLINE_BACKSTOP_MS,
            limits: crate::config::MediatorLimits::default(),
            receipt_ttl: retention.receipt_ttl, pruning_interval: retention.pruning_interval,
            retention: crate::relay::Retention { period: retention.period, min_sequences: retention.min_sequences },
            tls: None, admin_auth: altcanton_auth::admin::AdminAuth::open() };
        let Running { serving, reading, mediator: mediating } = on_chain::start(&chain, cfg, listener).await?;
        this.tasks = vec![serving.abort_handle(), reading.abort_handle(), mediating.abort_handle()];
        // The binary stops when any of the three ends. Here nothing else would say the domain
        // stopped, so each logs how it ended, an `Ok` included.
        for (task, what) in [(serving, "the relay server"), (reading, "the chain reader"),
            (mediating, "the mediator")]
        {
            let domain = domain.clone();
            tokio::spawn(async move {
                match task.await {
                    Ok(Ok(())) => tracing::error!(node = SYNCHRONIZER, %domain, "{what} ended"),
                    Ok(Err(e)) => tracing::error!(node = SYNCHRONIZER, %domain, error = %e, "{what} stopped"),
                    Err(e) if e.is_cancelled() => {}
                    Err(e) => tracing::error!(node = SYNCHRONIZER, %domain, error = %e, "{what} panicked"),
                }
            });
        }
        Ok(this)
    }

    /// A node's configuration on this domain, under its own `keypair`.
    pub fn config(&self, keypair: Keypair) -> ChainConfig {
        ChainConfig {
            rpc_url: self.rpc_url.clone(),
            relay: self.relay_url.clone(),
            relay_tls: None,
            relay_key: self.relay_key,
            keypair,
            fetch_timeout: reader::DEFAULT_FETCH_TIMEOUT,
            finality_timeout: altcanton_chain::config::DEFAULT_FINALITY_TIMEOUT,
            poll_interval: reader::DEFAULT_POLL_INTERVAL,
        }
    }

    /// The genesis a participant reading this domain starts from: the mediator alone, admitted
    /// under the topology key (T6), as the participant binary builds it for a chain domain.
    pub fn genesis(&self) -> Topology { on_chain::genesis(&self.mediator, self.topology_key.clone()) }

    /// Airdrop to `key` from this domain's validator. See [`fund`].
    pub async fn fund(&self, key: &Address) -> Result<(), BoxError> { fund(&self.rpc_url, key).await }

    /// The counter's next sequence: one past the last it assigned.
    pub async fn counter_next(&self) -> Result<u64, BoxError> {
        let address = solana::counter_address(&self.relay_key);
        let account = rpc(&self.rpc_url).get_account(&address).await?;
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

/// Airdrop to `key` from the faucet of the validator at `rpc_url`, once it has finalized a slot,
/// and wait for the airdrop's finality, bounded at 30 s. **Only a local validator has a faucet**,
/// so a cluster without one is an error here, not a panic. A free function, so that a caller can
/// fund a key while its domains are still starting.
pub async fn fund(rpc_url: &str, key: &Address) -> Result<(), BoxError> {
    let rpc = rpc(rpc_url);
    wait_for_chain(&rpc, rpc_url).await?;
    rpc.request_airdrop(key, 10_000_000_000).await.map_err(|e| format!(
        "the airdrop to {key} at {rpc_url} failed: {e}; this needs a local validator's faucet, \
         such as `just solana-validator`'s"))?;
    let started = std::time::Instant::now();
    // `rpc` reads at finalized, so a balance here is a finalized one.
    while rpc.get_balance(key).await? == 0 {
        if started.elapsed() > Duration::from_secs(30) {
            return Err(format!("the airdrop to {key} at {rpc_url} did not finalize within 30 s").into());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Ok(())
}

/// A client at finalized, the only commitment this design uses.
fn rpc(rpc_url: &str) -> RpcClient {
    RpcClient::new_with_commitment(rpc_url.to_string(), CommitmentConfig::finalized())
}

/// Wait until the chain has finalized a slot, bounded at 60 s. A preflight at finalized needs a
/// finalized bank that holds the ordering program, so "healthy" is not enough.
async fn wait_for_chain(rpc: &RpcClient, rpc_url: &str) -> Result<(), BoxError> {
    let started = std::time::Instant::now();
    loop {
        if let Ok(slot) = rpc.get_slot().await
            && slot > 0
        {
            return Ok(());
        }
        if started.elapsed() > Duration::from_secs(60) {
            return Err(format!("the validator at {rpc_url} did not finalize a slot within 60 s; \
                is `just solana-validator` running?").into());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
