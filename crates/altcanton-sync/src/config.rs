//! CLI config for the synchronizer binary: `--listen <addr>` (spec §5) and
//! `--party-map <alice=p1,...>`, plus §13's four settings for the mediator this
//! process now also runs.
//! `<addr>` is a bare `host:port` (parsed as a `SocketAddr` by the binary).
//! Note the asymmetry with the participant's `--synchronizer`, which is an
//! `http://host:port` URI (a tonic client endpoint).
//! `--domain <id>` names the one domain this process orders (piece 2a, D1),
//! defaulting to `default`. The sequencer stamps it on every message.

use crate::sequencer::SYNCHRONIZER;
use altcanton_chain::config::{ChainConfig, ChainOptions, Ordering};
use altcanton_model::{DomainId, Topology};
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
    pub parties: Topology,
    pub deadline_offset: u64,
    pub deadline_backstop_ms: u64,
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
    /// The one domain this process orders (D1). Stamped on every message the gRPC sequencer
    /// delivers, and on every message the mediator's chain reader builds.
    pub domain: DomainId,
}

/// The subset of `SyncConfig` the mediator's loop needs. It deliberately does
/// not carry `listen` — the mediator must never bind the address the sequencer
/// listens on.
#[derive(Debug)]
pub struct MediatorConfig {
    pub mediator: String,
    pub parties: Topology,
    pub deadline_offset: u64,
    pub deadline_backstop_ms: u64,
}

impl SyncConfig {
    /// Parse args (excluding argv[0]). Returns a human-readable error string.
    pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<SyncConfig, String> {
        let mut listen = None;
        let mut party_pairs: Option<String> = None;
        let mut deadline_offset = 20;
        let mut deadline_backstop_ms = 30_000;
        let mut mediator = "mediator".to_string();
        let mut relay_keypair: Option<PathBuf> = None;
        let mut batch_dir: Option<PathBuf> = None;
        let mut chain = ChainOptions::default();
        let mut domain = DomainId::default_domain();
        let mut it = args.into_iter();
        while let Some(a) = it.next() {
            match a.as_str() {
                "--listen" => listen = Some(it.next().ok_or("--listen needs a value")?),
                "--party-map" => party_pairs = Some(it.next().ok_or("--party-map needs a value")?),
                "--deadline-offset" => {
                    let v = it.next().ok_or("--deadline-offset needs a value")?;
                    deadline_offset = v.parse().map_err(|_| format!("--deadline-offset: not a number: {v}"))?;
                }
                "--deadline-backstop-ms" => {
                    let v = it.next().ok_or("--deadline-backstop-ms needs a value")?;
                    deadline_backstop_ms = v.parse().map_err(|_| format!("--deadline-backstop-ms: not a number: {v}"))?;
                }
                "--mediator" => mediator = it.next().ok_or("--mediator needs a value")?,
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
        let spec = party_pairs.ok_or("--party-map is required")?;
        let parties = Topology::parse(&spec).map_err(|e| format!("--party-map: {e}"))?;
        // The mediator's name must equal no participant in the map. `hosts`
        // looks a participant up by party and the mediator is neither, so the
        // question is whether the map assigns it anything at all.
        if !parties.parties_of(&mediator, 0).is_empty() {
            return Err(format!("--mediator {mediator} collides with a participant name"));
        }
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
        if ordering == Ordering::Solana {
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
        }
        let chain = chain.resolve()?;
        Ok(SyncConfig { listen, parties, deadline_offset, deadline_backstop_ms, mediator, ordering,
            chain, relay_keypair, batch_dir, domain })
    }

    /// The mediator's own view of this config, with the listen address dropped.
    pub fn mediator_config(&self) -> MediatorConfig {
        MediatorConfig {
            mediator: self.mediator.clone(),
            parties: self.parties.clone(),
            deadline_offset: self.deadline_offset,
            deadline_backstop_ms: self.deadline_backstop_ms,
        }
    }
}
