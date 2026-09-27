//! Minimal CLI config for the participant binary (spec §5):
//! `--id <node-id> --parties <p1,p2,...> --synchronizer <addr> [--submit <payload>]`,
//! where `<addr>` is an `http://host:port` URI (a tonic client endpoint — note
//! this differs from the synchronizer's bare-`host:port` `--listen`).
//! `--parties` names the parties this node hosts. From 3b it is load-bearing:
//! it is the set the view projects to. It stays **optional** (defaults to
//! empty), which leaves the 3a transport-only behaviour available.
//! `--store-uri`/`--store-user`/`--store-pass` address the participant's own
//! Neo4j store (3b). Without `--store-uri` the node keeps the 3a behaviour and
//! only logs the ordered stream.
//! `--submit <payload>` is optional: if given, the node submits that payload
//! (as UTF-8 bytes) once after subscribing (spec §5 — the participant `Submit`s).
//! `--listen <host:port>` binds the submission service (3c). Requires `--store-uri`
//! and at least one `--component`.
//! `--component <package>=<path>` adds a package and its wasm component (3c).
//! Repeatable, and required with `--store-uri`: from 3d a recipient
//! re-interprets every view it receives, so a store-backed node with no
//! component would reject every transaction it received.
//! `--party-map <alice=p1,...>` is §13's party-to-participant map, the same one
//! the synchronizer takes. Required with `--listen`, which is what makes a node
//! a submitter.
//! `--mediator <name>` is §13's mediator identifier, defaulting to `mediator`.
//!
//! **`--domain <id>` opens a block** (piece 2a). The flags after it, until the next `--domain`,
//! belong to that domain: `--synchronizer` or the chain flags, `--mediator` and `--party-map`.
//! Every other flag is the node's own. **A command line with no `--domain` is one domain named
//! `default`**, so every command line written before 2a behaves as it did.

use altcanton_chain::config::{ChainConfig, ChainOptions, Ordering};
use altcanton_model::DomainId;

#[derive(Debug)]
pub struct ParticipantConfig {
    pub id: String,
    pub parties: Vec<String>,
    pub submit: Option<String>,
    pub store_uri: Option<String>,
    pub store_user: Option<String>,
    pub store_pass: Option<String>,
    /// The address the submission service binds (3c). A bare `host:port`, matching
    /// the synchronizer's `--listen` rather than `--synchronizer`, which is a URI.
    pub listen: Option<String>,
    /// One package and the wasm component that serves it, repeatable (3c). Feeds
    /// `Interpreter::new` directly.
    pub components: Vec<(String, std::path::PathBuf)>,
    /// The ordering authorities this node reads, in command-line order, never empty.
    pub domains: Vec<DomainConfig>,
}

/// One `--domain` block: one ordering authority and what this node needs to use it.
#[derive(Debug)]
pub struct DomainConfig {
    pub id: DomainId,
    /// The synchronizer's gRPC endpoint. **`None` under `--ordering solana`**, where this node
    /// talks to the relay and the chain instead and the synchronizer runs no sequencer.
    pub synchronizer: Option<String>,
    /// Which ordering path this domain runs. `grpc` is the default.
    pub ordering: Ordering,
    /// Everything `--ordering solana` needs, and `None` under `--ordering grpc`.
    pub chain: Option<ChainConfig>,
    /// §13's party-to-participant map, the same one the synchronizer takes.
    /// **The map does not travel on the wire**, and §19 point 14 records why a
    /// `Topology` RPC returning it was designed and refused: it hands the whole
    /// map to any caller, and it makes this node trust the synchronizer for
    /// confidentiality routing.
    ///
    /// This node's `--parties` names the parties it *hosts*; this names who
    /// hosts *every* party. One concept, one name: the synchronizer spells this
    /// map `--party-map` too.
    pub party_map: altcanton_model::Topology,
    /// §13's mediator identifier. A submitter addresses the informee tree to
    /// it. One misspelling between the two processes sends every tree nowhere
    /// and every transaction to a timeout, so the default matches
    /// `SyncConfig`'s.
    pub mediator: String,
    /// The parties this node declares when it subscribes on this domain. The
    /// synchronizer refuses a declaration its own map disagrees with, so a named
    /// block with a map declares the parties that map places on this node. The
    /// implicit block, and a block with no map, declare `--parties`, as before 2a.
    pub parties: Vec<String>,
}

/// One domain's flags as read, before any check runs.
struct Block {
    /// `None` for the implicit block a command line with no `--domain` fills.
    id: Option<DomainId>,
    synchronizer: Option<String>,
    party_map: Option<String>,
    mediator: String,
    chain: ChainOptions,
    /// The first per-domain flag this block read, for the refusal below.
    first_flag: Option<String>,
}

impl Block {
    fn new(id: Option<DomainId>) -> Block {
        Block {
            id,
            synchronizer: None,
            party_map: None,
            mediator: "mediator".to_string(),
            chain: ChainOptions::default(),
            first_flag: None,
        }
    }

    /// Read one per-domain flag. `Ok(false)` means the flag is not one.
    fn parse_arg(&mut self, flag: &str, it: &mut impl Iterator<Item = String>) -> Result<bool, String> {
        match flag {
            "--synchronizer" => self.synchronizer = Some(it.next().ok_or("--synchronizer needs a value")?),
            "--party-map" => self.party_map = Some(it.next().ok_or("--party-map needs a value")?),
            "--mediator" => self.mediator = it.next().ok_or("--mediator needs a value")?,
            // The Solana ordering design's nine shared flags. `altcanton-sync` hands its own
            // unrecognised flags to the same parser, so the two binaries cannot drift.
            other => {
                if !self.chain.parse_arg(other, it)? {
                    return Ok(false);
                }
            }
        }
        self.first_flag.get_or_insert_with(|| flag.to_string());
        Ok(true)
    }

    /// The checks one domain's flags carry on their own, as they ran before 2a. `listen` and
    /// `id` are the node's own.
    fn resolve(self, id: &str, listen: bool) -> Result<DomainConfig, String> {
        let party_map = match self.party_map {
            Some(spec) => altcanton_model::Topology::parse(&spec)
                .map_err(|e| format!("--party-map: {e}"))?,
            None => altcanton_model::Topology::from_pairs([]),
        };
        let mediator = self.mediator;
        // A submitter addresses one envelope per recipient participant and
        // resolves a recipient through this map, so a node that serves
        // submissions cannot work without one. A recipient needs no map: it
        // receives what it is sent and answers the mediator.
        if listen && party_map.is_empty() {
            return Err("--listen requires --party-map: a submitter resolves every recipient through it".into());
        }
        // The Solana ordering design's batch commitment keys its broadcast leaf by the empty
        // string, so no node may take that name. `Topology::parse` refuses an empty participant,
        // and nothing refused an empty `--id` or `--mediator` until this check.
        if mediator.is_empty() {
            return Err("--mediator must not be empty: a batch reserves the empty name for its broadcasts".into());
        }
        // §19 point 14. The mediator's identifier must appear in no map value:
        // a participant whose identifier collides with it receives every
        // informee tree.
        if !party_map.parties_of(&mediator, 0).is_empty() {
            return Err(format!("--mediator {mediator} collides with a participant in --party-map"));
        }
        // The same collision seen from this node's own identifier. Nothing in
        // the map need name it for the two to clash.
        if mediator == id {
            return Err(format!("--mediator {mediator} collides with this node's own --id"));
        }
        let chain = self.chain;
        let ordering = chain.ordering;
        // **Before `resolve`**, which reports a flag that is missing. An error about a flag the
        // operator did type beats one about a flag they left out.
        // Under `--ordering solana` the synchronizer starts no sequencer, so there is nothing to
        // dial. Refused rather than ignored: a node given both would look connected to a process
        // it never talks to.
        let synchronizer = match ordering {
            Ordering::Grpc => Some(self.synchronizer.ok_or("--synchronizer is required")?),
            Ordering::Solana => {
                if self.synchronizer.is_some() {
                    return Err("--synchronizer is not supported with --ordering solana: this node reads the chain and fetches from the relay".into());
                }
                None
            }
        };
        // The same silent drop as `SyncConfig::parse` refuses. `--synchronizer is required`
        // catches the usual mistake here; a node given both that and the chain flags would not
        // trip it.
        if ordering == Ordering::Grpc
            && let Some(flag) = chain.given()
        {
            return Err(format!("{flag} needs --ordering solana; under grpc it is ignored"));
        }
        let chain = chain.resolve()?;
        Ok(DomainConfig {
            id: self.id.unwrap_or_else(DomainId::default_domain),
            synchronizer,
            ordering,
            chain,
            party_map,
            mediator,
            parties: Vec::new(),
        })
    }
}

impl ParticipantConfig {
    /// Parse args (excluding argv[0]). Returns a human-readable error string.
    pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<ParticipantConfig, String> {
        let mut id = None;
        let mut parties: Option<Vec<String>> = None;
        let mut submit = None;
        let mut store_uri = None;
        let mut store_user = None;
        let mut store_pass = None;
        let mut listen = None;
        let mut components: Vec<(String, std::path::PathBuf)> = Vec::new();
        let mut blocks = vec![Block::new(None)];
        let mut it = args.into_iter();
        while let Some(a) = it.next() {
            match a.as_str() {
                "--id" => id = Some(it.next().ok_or("--id needs a value")?),
                "--parties" => {
                    let raw = it.next().ok_or("--parties needs a value")?;
                    parties = Some(
                        raw.split(',')
                            .filter(|s| !s.is_empty())
                            .map(String::from)
                            .collect(),
                    );
                }
                "--submit" => submit = Some(it.next().ok_or("--submit needs a value")?),
                "--store-uri" => store_uri = Some(it.next().ok_or("--store-uri needs a value")?),
                "--store-user" => store_user = Some(it.next().ok_or("--store-user needs a value")?),
                "--store-pass" => store_pass = Some(it.next().ok_or("--store-pass needs a value")?),
                "--listen" => listen = Some(it.next().ok_or("--listen needs a value")?),
                "--component" => {
                    let raw = it.next().ok_or("--component needs a value")?;
                    let (pkg, path) = raw
                        .split_once('=')
                        .ok_or("--component needs <package>=<path>")?;
                    // `ComponentRegistry::new` rejects a duplicate module id as well, but
                    // only once the participant is already starting up. Failing here names
                    // the flag rather than the module.
                    if components.iter().any(|(p, _)| p == pkg) {
                        return Err(format!("--component names package {pkg} twice"));
                    }
                    components.push((pkg.to_string(), std::path::PathBuf::from(path)));
                }
                "--domain" => {
                    let raw = it.next().ok_or("--domain needs a value")?;
                    let domain = DomainId::new(&raw).map_err(|e| format!("--domain: {e}"))?;
                    if blocks.iter().any(|b| b.id.as_ref() == Some(&domain)) {
                        return Err(format!("--domain {domain} is given twice"));
                    }
                    let first = &mut blocks[0];
                    if first.id.is_none() {
                        // **A per-domain flag before the first `--domain` belongs to no
                        // block.** Read as the first block's, it would move with the order of
                        // the flags; read as a second domain's, it would start one nobody named.
                        if let Some(flag) = &first.first_flag {
                            return Err(format!("{flag} comes before the first --domain, so it names no domain"));
                        }
                        first.id = Some(domain);
                    } else {
                        blocks.push(Block::new(Some(domain)));
                    }
                }
                other => {
                    let block = blocks.last_mut().expect("never empty");
                    if !block.parse_arg(other, &mut it)? {
                        return Err(format!("unexpected arg: {other}"));
                    }
                }
            }
        }
        let parties = parties.unwrap_or_default();
        // **A config error must not write to the store.** The view path owns the subscription and
        // never returns, so it cannot also submit. This lived in `main.rs` until a code review on
        // 2026-09-20 found that Task 5's rewrite had moved it after `bootstrap()` — a write — and
        // after the node had registered a subscription. It belongs here, where nothing has
        // happened yet.
        if submit.is_some() && store_uri.is_some() {
            return Err("--submit is not supported with --store-uri: a node applying the stream cannot also submit".into());
        }
        // The view projects to the hosted parties. With none, the participant
        // witnesses nothing, stores nothing, and still looks healthy.
        if store_uri.is_some() && parties.is_empty() {
            return Err("--parties is required with --store-uri: it is the set the view projects to".into());
        }
        // The submission service interprets against the participant's own store, and a
        // participant with no component can interpret nothing.
        if listen.is_some() {
            if store_uri.is_none() {
                return Err("--listen requires --store-uri: the service interprets against this participant's store".into());
            }
            if components.is_empty() {
                return Err("--listen requires at least one --component: a participant with none can interpret nothing".into());
            }
        }
        // §9's check 3 has a recipient re-interpret every view it receives, and
        // that needs an interpreter. A store-backed node is a recipient, so a
        // node with a store and no component would start clean and then reject
        // every transaction it received under `conformance`. Fail at startup
        // instead, where the message can say why.
        //
        // **`--component` no longer requires `--listen`.** It did while only the
        // submission service read `components`; from B2 the apply loop reads them
        // too.
        if store_uri.is_some() && components.is_empty() {
            return Err("--store-uri requires at least one --component: a recipient re-interprets every view it receives".into());
        }
        let id = id.ok_or("--id is required")?;
        if id.is_empty() {
            return Err("--id must not be empty: a batch reserves the empty name for its broadcasts".into());
        }
        // The transport-only path reports one stream and has no apply loop to merge several.
        if blocks.len() > 1 && store_uri.is_none() {
            return Err("more than one --domain requires --store-uri: only the apply loop reads several streams".into());
        }
        let explicit = blocks[0].id.is_some();
        let mut domains = Vec::with_capacity(blocks.len());
        for block in blocks {
            let name = block.id.clone();
            let domain = block.resolve(&id, listen.is_some()).map_err(|e| match &name {
                // Unprefixed for the implicit block, so a command line written before 2a
                // reads the error it always read.
                Some(d) => format!("--domain {d}: {e}"),
                None => e,
            })?;
            domains.push(domain);
        }
        check_across_domains(&id, &parties, &domains, explicit)?;
        for d in &mut domains {
            d.parties = if explicit && !d.party_map.is_empty() {
                // `check_across_domains` has shown this is a subset of `--parties`.
                d.party_map.parties_of(&id, 0).into_iter().map(|p| p.0).collect()
            } else {
                parties.clone()
            };
        }
        Ok(ParticipantConfig {
            id,
            parties,
            submit,
            store_uri,
            store_user,
            store_pass,
            listen,
            components,
            domains,
        })
    }
}

/// The refusals that need two domains, or this node's own flags beside one.
fn check_across_domains(
    id: &str,
    parties: &[String],
    domains: &[DomainConfig],
    explicit: bool,
) -> Result<(), String> {
    for (i, a) in domains.iter().enumerate() {
        for b in &domains[i + 1..] {
            // **The review's silence 7.** A verdict is honoured only from the delivering
            // domain's mediator, compared by name, so two domains sharing a name would let
            // either mediator's verdict settle the other's request. Both binaries default the
            // name to `mediator`, which is why this bites.
            if a.mediator == b.mediator {
                return Err(format!(
                    "--domain {} and --domain {} both name mediator {}: give each domain its own --mediator",
                    a.id, b.id, a.mediator));
            }
            // D2 and D4: a counter's address derives from its relay key, so two domains with
            // one key read one counter twice.
            if let (Some(ca), Some(cb)) = (&a.chain, &b.chain)
                && ca.relay_key == cb.relay_key
            {
                return Err(format!(
                    "--domain {} and --domain {} both name --relay-key {}: they would read one counter",
                    a.id, b.id, ca.relay_key));
            }
        }
    }
    // **Only for blocks the operator named.** A command line written before 2a keeps its
    // meaning, and several of those give a map that names this node without `--parties`.
    if explicit {
        for d in domains {
            for party in d.party_map.parties_of(id, 0) {
                if !parties.contains(&party.0) {
                    return Err(format!(
                        "--domain {}: --party-map hosts {} on this node, and --parties omits it",
                        d.id, party.0));
                }
            }
        }
    }
    Ok(())
}
