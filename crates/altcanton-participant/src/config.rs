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

use altcanton_chain::config::{ChainConfig, ChainOptions, Ordering};

#[derive(Debug)]
pub struct ParticipantConfig {
    pub id: String,
    pub parties: Vec<String>,
    /// The synchronizer's gRPC endpoint. **`None` under `--ordering solana`**, where this node
    /// talks to the relay and the chain instead and the synchronizer runs no sequencer.
    pub synchronizer: Option<String>,
    /// Which ordering path this node runs. `grpc` is the default.
    pub ordering: Ordering,
    /// Everything `--ordering solana` needs, and `None` under `--ordering grpc`.
    pub chain: Option<ChainConfig>,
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
}

impl ParticipantConfig {
    /// Parse args (excluding argv[0]). Returns a human-readable error string.
    pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<ParticipantConfig, String> {
        let mut id = None;
        let mut parties: Option<Vec<String>> = None;
        let mut synchronizer = None;
        let mut submit = None;
        let mut store_uri = None;
        let mut store_user = None;
        let mut store_pass = None;
        let mut listen = None;
        let mut components: Vec<(String, std::path::PathBuf)> = Vec::new();
        let mut party_map: Option<String> = None;
        let mut mediator = "mediator".to_string();
        let mut chain = ChainOptions::default();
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
                "--synchronizer" => synchronizer = Some(it.next().ok_or("--synchronizer needs a value")?),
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
                "--party-map" => party_map = Some(it.next().ok_or("--party-map needs a value")?),
                "--mediator" => mediator = it.next().ok_or("--mediator needs a value")?,
                // The Solana ordering design's nine shared flags. `altcanton-sync` hands its own
                // unrecognised flags to the same parser, so the two binaries cannot drift.
                other => {
                    if !chain.parse_arg(other, &mut it)? {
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
        let party_map = match party_map {
            Some(spec) => altcanton_model::Topology::parse(&spec)
                .map_err(|e| format!("--party-map: {e}"))?,
            None => altcanton_model::Topology::from_pairs([]),
        };
        // A submitter addresses one envelope per recipient participant and
        // resolves a recipient through this map, so a node that serves
        // submissions cannot work without one. A recipient needs no map: it
        // receives what it is sent and answers the mediator.
        if listen.is_some() && party_map.is_empty() {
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
        let id = id.ok_or("--id is required")?;
        if id.is_empty() {
            return Err("--id must not be empty: a batch reserves the empty name for its broadcasts".into());
        }
        if mediator == id {
            return Err(format!("--mediator {mediator} collides with this node's own --id"));
        }
        let ordering = chain.ordering;
        // **Before `resolve`**, which reports a flag that is missing. An error about a flag the
        // operator did type beats one about a flag they left out.
        // Under `--ordering solana` the synchronizer starts no sequencer, so there is nothing to
        // dial. Refused rather than ignored: a node given both would look connected to a process
        // it never talks to.
        let synchronizer = match ordering {
            Ordering::Grpc => Some(synchronizer.ok_or("--synchronizer is required")?),
            Ordering::Solana => {
                if synchronizer.is_some() {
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
        Ok(ParticipantConfig {
            id,
            parties,
            synchronizer,
            ordering,
            chain,
            submit,
            store_uri,
            store_user,
            store_pass,
            listen,
            components,
            party_map,
            mediator,
        })
    }
}
