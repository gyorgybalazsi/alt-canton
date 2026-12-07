//! CLI config for the synchronizer binary: `--listen <addr>` (spec §5), the
//! domain's topology key, and §13's settings for the mediator this process also
//! runs. **No party map** (piece 3): members and hostings reach this process as
//! topology transactions on its own stream.
//! `--topology-keypair <path>` is the gRPC path's topology key, a Solana keypair
//! file. On the chain path the synchronizer's `--keypair` is the topology key
//! (T6), so the flag is refused there. `--next-topology-keypair <path>`, repeatable and
//! gRPC only, adds a key the topology key may rotate to (#306, A4a): the synchronizer
//! must hold a key before it orders the rotation, and keeps the old one for the requests
//! ordered before it.
//! `<addr>` is a bare `host:port` (parsed as a `SocketAddr` by the binary).
//! Note the asymmetry with the participant's `--synchronizer`, which is an
//! `http://host:port` URI (a tonic client endpoint).
//! `--domain <id>` names the one domain this process orders (piece 2a, D1),
//! defaulting to `default`. The sequencer stamps it on every message.

use crate::sequencer::SYNCHRONIZER;
use altcanton_chain::config::{ChainConfig, ChainOptions, Ordering};
use crate::topology::{SharedTopology, TopologyKey, TopologySigners};
use altcanton_model::DomainId;
use std::path::PathBuf;

/// §13's four settings, beside 3a's `--listen`.
///
/// **The mediator's identifier is configuration and not a constant.** A
/// submitter addresses the informee tree to it and the mediator subscribes under
/// it, so one misspelling between the two sends every tree nowhere and every
/// transaction to a timeout.
#[derive(Debug)]
pub struct SyncConfig {
    pub listen: String,
    /// The topology key's keypair file under `--ordering grpc`. `None` under
    /// `--ordering solana`, where the chain `--keypair` is the topology key.
    pub topology_keypair: Option<PathBuf>,
    /// Keypair files of the keys the topology key may rotate to (A4a), under
    /// `--ordering grpc` only. Empty by default.
    pub next_topology_keypairs: Vec<PathBuf>,
    /// §13's deadline, in record time: a request times out once a message's record
    /// time passes its own plus this many milliseconds (issue #86).
    /// `--confirmation-timeout-ms`, default 30 000, at least 1.
    pub confirmation_timeout_ms: u64,
    pub deadline_backstop_ms: u64,
    /// Piece 4, N9's `D`: a lock its holder has held this many sequences may be
    /// taken over. `--lock-ttl`, default 40. The gRPC sequencer reads it, and under `--ordering solana` it is fixed in
    /// the counter when the counter is created.
    pub lock_ttl: u64,
    pub mediator: String,
    /// Which ordering path this synchronizer runs. `grpc` is the default.
    pub ordering: Ordering,
    /// Everything `--ordering solana` needs, and `None` under `--ordering grpc`. The mediator
    /// submits its verdicts through it, and reads the chain for the trees it settles.
    pub chain: Option<ChainConfig>,
    /// The key the receipts are signed with, and the key the counter PDA derives from. Required
    /// with `--ordering solana`, because this process runs the relay.
    pub relay_keypair: Option<PathBuf>,
    /// Where the relay writes batches. Required with `--ordering solana`.
    pub batch_dir: Option<PathBuf>,
    /// `--receipt-ttl-ms`, `--ordering solana` only: how long, in record time, a relay receipt
    /// stays orderable (issue #128's design, D1 and Q2).
    pub receipt_ttl_ms: u64,
    /// `--pruning-interval-ms`, `--ordering solana` only: how often the relay sweeps batches no
    /// order named (issue #128's design, Q5).
    pub pruning_interval_ms: u64,
    /// The one domain this process orders (D1). Stamped on every message the gRPC sequencer
    /// delivers, and on every message the mediator's chain reader builds.
    pub domain: DomainId,
}

/// `--confirmation-timeout-ms`'s default: the record time, in milliseconds, a request
/// waits for its confirmations after its own record time (issue #86). Canton's default
/// `confirmationResponseTimeout` is the same 30 s (`SynchronizerParameters.scala`,
/// `defaultConfirmationResponseTimeout`, canton 3694e3f, read 2026-12-06).
pub const DEFAULT_CONFIRMATION_TIMEOUT_MS: u64 = 30_000;
/// `--deadline-backstop-ms`'s default.
pub const DEFAULT_DEADLINE_BACKSTOP_MS: u64 = 30_000;

/// The subset of `SyncConfig` the mediator's loop needs. It deliberately does
/// not carry `listen` — the mediator must never bind the address the sequencer
/// listens on.
#[derive(Debug)]
pub struct MediatorConfig {
    pub mediator: String,
    /// The domain's topology, which the mediator folds from its own stream and
    /// judges every request against. Piece 3.
    pub parties: SharedTopology,
    /// §13's deadline in record time, as in [`SyncConfig`].
    pub confirmation_timeout_ms: u64,
    pub deadline_backstop_ms: u64,
    /// The domain and its topology key. `None` folds nothing, and the mediator
    /// keeps whatever `parties` was built with.
    pub topology_key: Option<TopologyKey>,
    /// The domain this mediator serves. Every signature it checks or makes
    /// binds it (piece 5-2, K9).
    pub domain: DomainId,
    /// The keys the mediator signs verdicts and settlement notices with: the
    /// domain's topology key (K11), the one in force at the request's sequence
    /// (A4a). A participant verifies each against the key in force there.
    pub signers: TopologySigners,
}

impl SyncConfig {
    /// Parse args (excluding argv[0]). Returns a human-readable error string.
    pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<SyncConfig, String> {
        let mut listen = None;
        let mut topology_keypair: Option<PathBuf> = None;
        let mut next_topology_keypairs = Vec::new();
        let mut confirmation_timeout_ms = DEFAULT_CONFIRMATION_TIMEOUT_MS;
        let mut deadline_backstop_ms = DEFAULT_DEADLINE_BACKSTOP_MS;
        let mut lock_ttl = crate::order_locks::DEFAULT_LOCK_TTL;
        let mut mediator = "mediator".to_string();
        let mut relay_keypair: Option<PathBuf> = None;
        let mut batch_dir: Option<PathBuf> = None;
        let mut receipt_ttl_ms: Option<u64> = None;
        let mut pruning_interval_ms: Option<u64> = None;
        let mut chain = ChainOptions::default();
        let mut domain = DomainId::default_domain();
        let mut it = args.into_iter();
        while let Some(a) = it.next() {
            match a.as_str() {
                "--listen" => listen = Some(it.next().ok_or("--listen needs a value")?),
                "--topology-keypair" => {
                    topology_keypair =
                        Some(PathBuf::from(it.next().ok_or("--topology-keypair needs a value")?));
                }
                "--next-topology-keypair" => next_topology_keypairs
                    .push(PathBuf::from(it.next().ok_or("--next-topology-keypair needs a value")?)),
                "--confirmation-timeout-ms" => {
                    let v = it.next().ok_or("--confirmation-timeout-ms needs a value")?;
                    confirmation_timeout_ms = v.parse()
                        .map_err(|_| format!("--confirmation-timeout-ms: not a number: {v}"))?;
                    // A zero timeout times out every request at the next message with
                    // a later record time, before any response can count.
                    if confirmation_timeout_ms == 0 {
                        return Err("--confirmation-timeout-ms must be at least 1".into());
                    }
                }
                "--deadline-backstop-ms" => {
                    let v = it.next().ok_or("--deadline-backstop-ms needs a value")?;
                    deadline_backstop_ms = v.parse().map_err(|_| format!("--deadline-backstop-ms: not a number: {v}"))?;
                }
                "--mediator" => mediator = it.next().ok_or("--mediator needs a value")?,
                "--receipt-ttl-ms" => {
                    let v = it.next().ok_or("--receipt-ttl-ms needs a value")?;
                    let ms: u64 = v.parse().map_err(|_| format!("--receipt-ttl-ms: not a number: {v}"))?;
                    // A zero deadline expires every receipt before its order can land.
                    if ms == 0 { return Err("--receipt-ttl-ms must be at least 1".into()); }
                    receipt_ttl_ms = Some(ms);
                }
                "--pruning-interval-ms" => {
                    let v = it.next().ok_or("--pruning-interval-ms needs a value")?;
                    let ms: u64 = v.parse().map_err(|_| format!("--pruning-interval-ms: not a number: {v}"))?;
                    // tokio's interval panics on a zero period.
                    if ms == 0 { return Err("--pruning-interval-ms must be at least 1".into()); }
                    pruning_interval_ms = Some(ms);
                }
                "--lock-ttl" => {
                    let v = it.next().ok_or("--lock-ttl needs a value")?;
                    lock_ttl = v.parse().map_err(|_| format!("--lock-ttl: not a number: {v}"))?;
                    // A lock of zero sequences is taken over by the very next order,
                    // so no conflict is ever refused.
                    if lock_ttl == 0 { return Err("--lock-ttl must be at least 1".into()); }
                }
                "--domain" => {
                    let raw = it.next().ok_or("--domain needs a value")?;
                    domain = DomainId::new(&raw).map_err(|e| format!("--domain: {e}"))?;
                }
                "--relay-keypair" => {
                    relay_keypair =
                        Some(PathBuf::from(it.next().ok_or("--relay-keypair needs a value")?));
                }
                "--batch-dir" => {
                    batch_dir = Some(PathBuf::from(it.next().ok_or("--batch-dir needs a value")?));
                }
                // The Solana ordering design's nine shared flags. `altcanton-participant` hands
                // its own unrecognised flags to the same parser, so the two binaries cannot drift.
                other => {
                    if !chain.parse_arg(other, &mut it)? {
                        return Err(format!("unexpected arg: {other}"));
                    }
                }
            }
        }
        let listen = listen.ok_or("--listen is required")?;
        // A batch keys its broadcast leaf by the empty string, so the mediator may not take it.
        if mediator.is_empty() {
            return Err("--mediator must not be empty: a batch reserves the empty name for its broadcasts".into());
        }
        if mediator == SYNCHRONIZER {
            return Err(format!("--mediator {mediator} is reserved for the sequencer's own events"));
        }
        let ordering = chain.ordering;
        // **Before `resolve`**, so that this binary's own two flags are reported before the nine
        // it shares with the participant. `ParticipantConfig::parse` orders its own check the
        // same way.
        //
        // This process runs the relay under `--ordering solana`, and the relay cannot sign a
        // receipt without its key or store a batch without a directory.
        if ordering == Ordering::Grpc && topology_keypair.is_none() {
            return Err("--topology-keypair is required: it signs every topology transaction this domain orders".into());
        }
        if ordering == Ordering::Solana {
            if topology_keypair.is_some() {
                return Err("--topology-keypair is not supported with --ordering solana: the chain --keypair is the topology key".into());
            }
            // Stage B2 splits a chain domain's topology key from its Solana keypair; until
            // then the chain domain's topology key does not rotate.
            if !next_topology_keypairs.is_empty() {
                return Err("--next-topology-keypair is not supported with --ordering solana: \
                    a chain domain's topology key is its Solana keypair, which does not rotate yet".into());
            }
            if relay_keypair.is_none() {
                return Err("--ordering solana requires --relay-keypair: this process runs the relay".into());
            }
            if batch_dir.is_none() {
                return Err("--ordering solana requires --batch-dir: the relay writes every batch before it signs a receipt".into());
            }
        }
        // **A chain flag under `--ordering grpc` is dropped in silence otherwise.** This binary
        // needs `--listen` in both modes, so nothing else catches a command line that carries the
        // whole chain configuration and forgets `--ordering solana`: it would start the in-memory
        // sequencer, run no relay and create no counter, and every participant on the chain would
        // idle for ever on a counter that never appears.
        if ordering == Ordering::Grpc {
            if let Some(flag) = chain.given() {
                return Err(format!("{flag} needs --ordering solana; under grpc it is ignored"));
            }
            if relay_keypair.is_some() {
                return Err("--relay-keypair needs --ordering solana; under grpc no relay runs".into());
            }
            if batch_dir.is_some() {
                return Err("--batch-dir needs --ordering solana; under grpc no relay runs".into());
            }
            if receipt_ttl_ms.is_some() {
                return Err("--receipt-ttl-ms needs --ordering solana; under grpc no relay runs".into());
            }
            if pruning_interval_ms.is_some() {
                return Err("--pruning-interval-ms needs --ordering solana; under grpc no relay runs".into());
            }
        }
        let receipt_ttl_ms = receipt_ttl_ms
            .unwrap_or(crate::relay::DEFAULT_RECEIPT_TTL.as_millis() as u64);
        let pruning_interval_ms = pruning_interval_ms
            .unwrap_or(crate::relay::DEFAULT_PRUNING_INTERVAL.as_millis() as u64);
        let chain = chain.resolve()?;
        Ok(SyncConfig { listen, topology_keypair, next_topology_keypairs, confirmation_timeout_ms, deadline_backstop_ms, lock_ttl,
            mediator, ordering, chain, relay_keypair, batch_dir, receipt_ttl_ms, pruning_interval_ms, domain })
    }

    /// The mediator's own view of this config, with the listen address dropped.
    /// `topology` is the state the mediator folds into, and `signers` the
    /// topology keys, which sign every verdict (K11): the genesis key first.
    pub fn mediator_config(&self, topology: SharedTopology, signers: impl Into<TopologySigners>) -> MediatorConfig {
        let signers = signers.into();
        let key = signers.genesis();
        MediatorConfig {
            mediator: self.mediator.clone(),
            parties: topology,
            confirmation_timeout_ms: self.confirmation_timeout_ms,
            deadline_backstop_ms: self.deadline_backstop_ms,
            topology_key: Some(TopologyKey { domain: self.domain.clone(), key }),
            domain: self.domain.clone(),
            signers,
        }
    }
}
