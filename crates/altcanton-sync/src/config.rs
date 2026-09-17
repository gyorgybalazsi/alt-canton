//! CLI config for the synchronizer binary: `--listen <addr>` (spec §5) and
//! `--party-map <alice=p1,...>`, plus §13's four settings for the mediator this
//! process now also runs.
//! `<addr>` is a bare `host:port` (parsed as a `SocketAddr` by the binary).
//! Note the asymmetry with the participant's `--synchronizer`, which is an
//! `http://host:port` URI (a tonic client endpoint).

use crate::sequencer::SYNCHRONIZER;
use altcanton_model::Topology;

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
                other => return Err(format!("unexpected arg: {other}")),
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
        Ok(SyncConfig { listen, parties, deadline_offset, deadline_backstop_ms, mediator })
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
