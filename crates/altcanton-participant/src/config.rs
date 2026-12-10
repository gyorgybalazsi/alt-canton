//! Minimal CLI config for the participant binary (spec §5):
//! `--id <node-id> --synchronizer <addr> [--submit <payload>]`,
//! where `<addr>` is an `http://host:port` URI (a tonic client endpoint — note
//! this differs from the synchronizer's bare-`host:port` `--listen`).
//! **No `--parties` and no `--party-map`** since piece 3 (T7): the parties this
//! node hosts, and who hosts every other party, come from each domain's
//! topology ledger. `--topology-key <pubkey>` names the one key that ledger's
//! transactions must be signed by, per domain, and a node with a store needs it.
//! `--store-uri`/`--store-user`/`--store-pass` address the participant's own
//! SurrealDB store (3b): a `ws://host:port` server, signed in to as a database
//! user. `--store-ns` and `--store-db` name its namespace and database, by default
//! `altcanton` and this node's `--id`, so several participants can share one server
//! with a database each. `--store-user` defaults to the `--id` as well, and
//! `--store-pass` has no default. Without `--store-uri` the node keeps the 3a
//! behaviour and only logs the ordered stream.
//! `--submit <payload>` is optional: if given, the node submits that payload
//! (as UTF-8 bytes) once after subscribing (spec §5 — the participant `Submit`s).
//! `--listen <host:port>` binds the submission service (3c). Requires `--store-uri`
//! and at least one `--component`.
//! `--component <package>=<path>` adds a package and its wasm component (3c).
//! Repeatable, for one module too, once per build the node vets, and required with `--store-uri`: from 3d a recipient
//! re-interprets every view it receives, so a store-backed node with no
//! component would reject every transaction it received.
//! `--mediator <name>` is §13's mediator identifier, defaulting to `mediator`.
//! `--signing-keypair <path>` is this node's member key on its gRPC domains, a
//! Solana keypair file (piece 5-2, K2). It signs every request and response the
//! node sends there, and a node with a store and a gRPC domain needs it. On a
//! chain domain the domain's own `--keypair` is that key.
//!
//! `--auto-assign-delay <seconds>` is `d` in issue #245's automatic assignment: a contract left
//! in transit to a domain where this node hosts a stakeholder is assigned at a time drawn from
//! `[d, 2d)` after its unassignment's record time. 60 by default, as Canton's
//! `automaticAssignmentDelay`; fractions are allowed, and 0 fires at once. `--no-auto-assign`
//! turns it off, as Canton's `enableAutomaticAssignment = false`.
//!
//! `--admin-listen <host:port>` binds the participant's admin services, its party management
//! today (issue #315's design, R13). Requires `--store-uri`. **Never the `--listen` address**: the
//! admin calls change the domain's shared state, so they get an address of their own, which the
//! demos bind to loopback. Under `--auth` it verifies tokens as `--listen` does, and every call
//! needs `ParticipantAdmin` (issue #415); it takes no TLS. Without `--admin-listen` nothing serves
//! them.
//!
//! **`--domain <id>` opens a block** (piece 2a). The flags after it, until the next `--domain`,
//! belong to that domain: `--synchronizer` or the chain flags, `--mediator`, `--topology-key` and
//! `--priority`, the domain's routing priority (an integer, 0 by default, higher wins: the router's
//! G2, Canton's per-connection `priority`).
//! Every other flag is the node's own. **A command line with no `--domain` is one domain named
//! `default`**, so every command line written before 2a behaves as it did.
//!
//! **TLS** (issue #317's design, D1, stage A1). `--tls-cert <pem>` and `--tls-key <pem>` put TLS
//! on `--listen`, and `--tls-client-ca <pem>` then requires every client to present a certificate
//! that CA signed. Inside a `--domain` block, `--synchronizer-ca <pem>` is the CA an `https://`
//! `--synchronizer` is checked by, with an optional `--synchronizer-client-cert` and
//! `--synchronizer-client-key`; `--relay-ca` does the same for a chain domain's `--relay`.
//! Without them every connection is plaintext, as before.
//!
//! **Authentication** (issue #317's design, D2 to D4, stage A2). `--auth <verifier>` turns on
//! bearer tokens on `--listen`: `none` (the default, Canton's `Wildcard`),
//! `unsafe-hmac256=<secret file>`, `rs256-crt=<pem>`, `es256-crt=<pem>` or `jwks=<url>`.
//! `--auth-target-audience <aud>` replaces the default audience,
//! `https://daml.com/jwt/aud/participant/<id>`; `--auth-max-token-lifetime <seconds>` bounds `exp`,
//! which is required, 24 h when the flag is absent, and `none` makes it optional;
//! `--auth-leeway <seconds>` tolerates clock skew. With `--auth` on, the
//! node also serves `UserManagementService` on `--listen`. `--admin-user <id>`, repeatable,
//! creates one more user with `ParticipantAdmin` at startup beside `participant_admin`, when
//! absent (Canton's `additional-admin-user-id`).

use altcanton_auth::jwt::{AuthFlags, AuthKind};
use altcanton_auth::tls::{ClientCertificates, ClientTls, ClientTlsFlags, ServerTls, ServerTlsFlags,
    SYNCHRONIZER_FLAGS};
use altcanton_chain::config::{ChainConfig, ChainOptions, Ordering};
use altcanton_model::DomainId;
use solana_address::Address;

/// A key on the command line: `<scheme>:<hex>` (#285 A1), or a Solana
/// address, which is an Ed25519 key in base58, as every key was before.
/// `altcanton-topology`'s `key` is its twin: neither crate may depend on the other.
pub fn parse_public_key(raw: &str) -> Result<altcanton_model::PublicKey, String> {
    if raw.contains(':') { return altcanton_model::PublicKey::parse(raw); }
    let key: Address = raw.parse().map_err(|e| format!("not a public key: {e}"))?;
    Ok(altcanton_model::PublicKey::ed25519(key.to_bytes()))
}

#[derive(Debug)]
pub struct ParticipantConfig {
    pub id: String,
    pub submit: Option<String>,
    pub store_uri: Option<String>,
    pub store_user: Option<String>,
    pub store_pass: Option<String>,
    pub store_ns: Option<String>,
    pub store_db: Option<String>,
    /// The address the submission service binds (3c). A bare `host:port`, matching
    /// the synchronizer's `--listen` rather than `--synchronizer`, which is a URI.
    pub listen: Option<String>,
    /// `--listen`'s TLS (issue #317's design, D1). `None` serves plaintext.
    pub tls: Option<ServerTls>,
    /// The address the admin services bind (issue #315's design, R13). A bare `host:port`.
    pub admin_listen: Option<String>,
    /// One package and the wasm component that serves it, repeatable (3c). Feeds
    /// `Interpreter::new` directly.
    pub components: Vec<(String, std::path::PathBuf)>,
    /// The ordering authorities this node reads, in command-line order, never empty.
    pub domains: Vec<DomainConfig>,
    /// This node's member key on its gRPC domains (piece 5-2, K2). Required with
    /// `--store-uri` when any domain orders over gRPC.
    pub signing_keypair: Option<std::path::PathBuf>,
    /// Issue #245: the automatic assignment's delay `d`, or `None` under `--no-auto-assign`.
    pub auto_assign_delay: Option<std::time::Duration>,
    /// `--ack-interval-ms`: how often this node acknowledges its watermark to each chain domain's
    /// relay (issue #128's design, D4).
    pub ack_interval: std::time::Duration,
    /// `--pruning-batch-size`: how many offsets one batch of a prune deletes (#254, design
    /// section 6.2, Q8).
    pub pruning_batch_size: u64,
    /// `--auth*` (issue #317, stage A2): the verifier, loaded at startup. `--auth none` by default.
    pub auth: AuthFlags,
    /// `--admin-user`: users created with `ParticipantAdmin` at startup when absent, beside
    /// `participant_admin`.
    pub admin_users: Vec<String>,
}

/// One `--domain` block: one ordering authority and what this node needs to use it.
#[derive(Debug)]
pub struct DomainConfig {
    pub id: DomainId,
    /// The synchronizer's gRPC endpoint. **`None` under `--ordering solana`**, where this node
    /// talks to the relay and the chain instead and the synchronizer runs no sequencer.
    pub synchronizer: Option<String>,
    /// The synchronizer's TLS, for an `https://` `synchronizer` (issue #317's design, D1).
    pub synchronizer_tls: Option<ClientTls>,
    /// Which ordering path this domain runs. `grpc` is the default.
    pub ordering: Ordering,
    /// Everything `--ordering solana` needs, and `None` under `--ordering grpc`.
    pub chain: Option<ChainConfig>,
    /// The domain's topology key (piece 3, T6): every topology transaction on
    /// this domain must carry its signature. Required with `--store-uri`.
    pub topology_key: Option<altcanton_model::PublicKey>,
    /// §13's mediator identifier. A submitter addresses the informee tree to
    /// it. One misspelling between the two processes sends every tree nowhere
    /// and every transaction to a timeout, so the default matches
    /// `SyncConfig`'s.
    pub mediator: String,
    /// The router's priority for this domain (G2): higher wins, and it ranks
    /// before the number of reassignments. 0 by default, as Canton's is.
    pub priority: i32,
}

/// One domain's flags as read, before any check runs.
struct Block {
    /// `None` for the implicit block a command line with no `--domain` fills.
    id: Option<DomainId>,
    synchronizer: Option<String>,
    synchronizer_tls: ClientTlsFlags,
    topology_key: Option<altcanton_model::PublicKey>,
    mediator: String,
    priority: i32,
    chain: ChainOptions,
    /// The first per-domain flag this block read, for the refusal below.
    first_flag: Option<String>,
}

impl Block {
    fn new(id: Option<DomainId>) -> Block {
        Block {
            id,
            synchronizer: None,
            synchronizer_tls: ClientTlsFlags::new(SYNCHRONIZER_FLAGS),
            topology_key: None,
            mediator: "mediator".to_string(),
            priority: 0,
            chain: ChainOptions::default(),
            first_flag: None,
        }
    }

    /// Read one per-domain flag. `Ok(false)` means the flag is not one.
    fn parse_arg(&mut self, flag: &str, it: &mut impl Iterator<Item = String>) -> Result<bool, String> {
        match flag {
            "--synchronizer" => self.synchronizer = Some(it.next().ok_or("--synchronizer needs a value")?),
            "--topology-key" => {
                let raw = it.next().ok_or("--topology-key needs a value")?;
                let key = parse_public_key(&raw).map_err(|e| format!("--topology-key: {e}"))?;
                // #285 stage B: the configured key is the genesis key, which no fold checks.
                altcanton_model::topology::check_genesis_key(&key)
                    .map_err(|e| format!("--topology-key: {e}"))?;
                self.topology_key = Some(key);
            }
            "--mediator" => self.mediator = it.next().ok_or("--mediator needs a value")?,
            "--priority" => {
                let raw = it.next().ok_or("--priority needs a value")?;
                self.priority = raw.parse().map_err(|e| format!("--priority: not an integer: {e}"))?;
            }
            // The Solana ordering design's nine shared flags. `altcanton-sync` hands its own
            // unrecognised flags to the same parser, so the two binaries cannot drift.
            other => {
                if !self.synchronizer_tls.parse_arg(other, it)? && !self.chain.parse_arg(other, it)? {
                    return Ok(false);
                }
            }
        }
        self.first_flag.get_or_insert_with(|| flag.to_string());
        Ok(true)
    }

    /// The checks one domain's flags carry on their own, as they ran before 2a. `store` and
    /// `id` are the node's own.
    fn resolve(self, id: &str, store: bool) -> Result<DomainConfig, String> {
        let mediator = self.mediator;
        // A node with a store learns every member and hosting from the domain's topology
        // ledger, and checks each transaction against this key. Without it the node would
        // host nothing and apply nothing, and still look healthy.
        if store && self.topology_key.is_none() {
            return Err("--store-uri requires --topology-key: every member and hosting arrives signed by it".into());
        }
        // The Solana ordering design's batch commitment keys its broadcast leaf by the empty
        // string, so no node may take that name. The topology fold refuses an empty member,
        // and nothing refused an empty `--id` or `--mediator` until this check.
        if mediator.is_empty() {
            return Err("--mediator must not be empty: a batch reserves the empty name for its broadcasts".into());
        }
        // §19 point 14: a participant whose identifier collides with the
        // mediator's receives every informee tree.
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
        let (synchronizer, synchronizer_tls) = match ordering {
            Ordering::Grpc => {
                let synchronizer = self.synchronizer.ok_or("--synchronizer is required")?;
                let tls = self.synchronizer_tls.resolve()?;
                // Issue #317: TLS follows the URL's scheme, checked here so a CA given for an
                // `http://` synchronizer fails at startup rather than going unused.
                altcanton_auth::tls::endpoint(&synchronizer, tls.as_ref())
                    .map_err(|e| format!("--synchronizer: {e}"))?;
                (Some(synchronizer), tls)
            }
            Ordering::Solana => {
                if self.synchronizer.is_some() {
                    return Err("--synchronizer is not supported with --ordering solana: this node reads the chain and fetches from the relay".into());
                }
                if let Some(flag) = self.synchronizer_tls.given() {
                    return Err(format!("{flag} is not supported with --ordering solana: this node dials no synchronizer"));
                }
                (None, None)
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
        // Piece 3: the reader attributes each order by the members as of its sequence, which only
        // the apply loop folds. The transport-only path has none.
        if ordering == Ordering::Solana && !store {
            return Err("--ordering solana requires --store-uri: the chain's members come from the \
                topology the apply loop folds".into());
        }
        let chain = chain.resolve()?;
        Ok(DomainConfig {
            id: self.id.unwrap_or_else(DomainId::default_domain),
            synchronizer,
            synchronizer_tls,
            ordering,
            chain,
            topology_key: self.topology_key,
            mediator,
            priority: self.priority,
        })
    }
}

impl ParticipantConfig {
    /// Parse args (excluding argv[0]). Returns a human-readable error string.
    pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<ParticipantConfig, String> {
        let mut id = None;
        let mut submit = None;
        let mut store_uri = None;
        let mut store_user = None;
        let mut store_pass = None;
        let mut store_ns = None;
        let mut store_db = None;
        let mut listen = None;
        let mut admin_listen = None;
        let mut tls = ServerTlsFlags::default();
        let mut components: Vec<(String, std::path::PathBuf)> = Vec::new();
        let mut signing_keypair = None;
        let mut auto_assign_delay = Some(crate::auto_assign::DEFAULT_DELAY);
        let mut no_auto_assign = false;
        let mut ack_interval = crate::acknowledge::DEFAULT_ACK_INTERVAL;
        let mut pruning_batch_size = crate::pruning::DEFAULT_BATCH_SIZE;
        let mut auth = AuthFlags::default();
        let mut admin_users: Vec<String> = Vec::new();
        let mut blocks = vec![Block::new(None)];
        let mut it = args.into_iter();
        while let Some(a) = it.next() {
            // The node's own listener's TLS and auth, before the domain flags: none of these is
            // per domain.
            if tls.parse_arg(&a, &mut it)? || auth.parse_arg(&a, &mut it)? {
                continue;
            }
            match a.as_str() {
                "--id" => id = Some(it.next().ok_or("--id needs a value")?),
                "--submit" => submit = Some(it.next().ok_or("--submit needs a value")?),
                "--store-uri" => store_uri = Some(it.next().ok_or("--store-uri needs a value")?),
                "--store-user" => store_user = Some(it.next().ok_or("--store-user needs a value")?),
                "--store-pass" => store_pass = Some(it.next().ok_or("--store-pass needs a value")?),
                "--store-ns" => store_ns = Some(it.next().ok_or("--store-ns needs a value")?),
                "--store-db" => store_db = Some(it.next().ok_or("--store-db needs a value")?),
                "--listen" => listen = Some(it.next().ok_or("--listen needs a value")?),
                "--admin-listen" => admin_listen = Some(it.next().ok_or("--admin-listen needs a value")?),
                "--signing-keypair" => signing_keypair = Some(std::path::PathBuf::from(
                    it.next().ok_or("--signing-keypair needs a value")?)),
                "--auto-assign-delay" => {
                    let raw = it.next().ok_or("--auto-assign-delay needs a value")?;
                    let secs: f64 = raw.parse()
                        .map_err(|e| format!("--auto-assign-delay: not a number of seconds: {e}"))?;
                    auto_assign_delay = Some(std::time::Duration::try_from_secs_f64(secs)
                        .map_err(|e| format!("--auto-assign-delay: {e}"))?);
                }
                "--no-auto-assign" => no_auto_assign = true,
                "--admin-user" => {
                    let raw = it.next().ok_or("--admin-user needs a value")?;
                    altcanton_auth::rights::check_user_id(&raw).map_err(|e| format!("--admin-user: {e}"))?;
                    if !admin_users.contains(&raw) { admin_users.push(raw); }
                }
                "--ack-interval-ms" => {
                    let raw = it.next().ok_or("--ack-interval-ms needs a value")?;
                    let ms: u64 = raw.parse().map_err(|_| format!("--ack-interval-ms: not a number: {raw}"))?;
                    if ms == 0 { return Err("--ack-interval-ms must be above 0".into()); }
                    ack_interval = std::time::Duration::from_millis(ms);
                }
                "--pruning-batch-size" => {
                    let raw = it.next().ok_or("--pruning-batch-size needs a value")?;
                    let n: u64 = raw.parse().map_err(|_| format!("--pruning-batch-size: not a number: {raw}"))?;
                    if n == 0 { return Err("--pruning-batch-size must be above 0".into()); }
                    pruning_batch_size = n;
                }
                "--component" => {
                    let raw = it.next().ok_or("--component needs a value")?;
                    let (pkg, path) = raw
                        .split_once('=')
                        .ok_or("--component needs <package>=<path>")?;
                    // One module may name several builds, because a node runs every build it
                    // vets (code identity C4(b)): old contracts keep theirs while new ones get
                    // the newer. The same file twice is a typo, and failing here names the flag.
                    if components.iter().any(|(p, f)| p == pkg && f.as_os_str() == path) {
                        return Err(format!("--component names {pkg}={path} twice"));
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
        // **A config error must not write to the store.** The view path owns the subscription and
        // never returns, so it cannot also submit. This lived in `main.rs` until a code review on
        // 2026-09-20 found that Task 5's rewrite had moved it after `bootstrap()` — a write — and
        // after the node had registered a subscription. It belongs here, where nothing has
        // happened yet.
        if submit.is_some() && store_uri.is_some() {
            return Err("--submit is not supported with --store-uri: a node applying the stream cannot also submit".into());
        }
        // The submission service interprets against the participant's own store, and a
        // participant with no component can interpret nothing.
        let tls_given = tls.cert.is_some() || tls.key.is_some() || tls.client_ca.is_some();
        if tls_given && listen.is_none() {
            return Err("--tls-cert, --tls-key and --tls-client-ca need --listen: they configure its TLS".into());
        }
        if auth.kind != AuthKind::None && listen.is_none() {
            return Err("--auth needs --listen: it guards the services served there, and users are managed there".into());
        }
        if auth.tuning_without_verifier() {
            return Err("--auth-target-audience, --auth-max-token-lifetime and --auth-leeway need --auth".into());
        }
        if !admin_users.is_empty() && auth.kind == AuthKind::None {
            return Err("--admin-user needs --auth: users mean nothing without tokens".into());
        }
        if admin_listen.is_some() {
            if store_uri.is_none() {
                return Err("--admin-listen requires --store-uri: a party is allocated through the topology the apply loop folds".into());
            }
            let parsed = |flag: &str, a: &str| a.parse::<std::net::SocketAddr>().map_err(|e| format!("{flag} {a}: {e}"));
            let admin: std::net::SocketAddr = parsed("--admin-listen", admin_listen.as_deref().unwrap_or_default())?;
            if let Some(l) = &listen && parsed("--listen", l)? == admin {
                return Err("--admin-listen must differ from --listen: the admin services get an address of their own".into());
            }
        }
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
        let mut domains = Vec::with_capacity(blocks.len());
        for block in blocks {
            let name = block.id.clone();
            let domain = block.resolve(&id, store_uri.is_some()).map_err(|e| match &name {
                // Unprefixed for the implicit block, so a command line written before 2a
                // reads the error it always read.
                Some(d) => format!("--domain {d}: {e}"),
                None => e,
            })?;
            domains.push(domain);
        }
        check_across_domains(&domains)?;
        // Piece 5-2: every request and response is signed by this node's member key, and a
        // gRPC domain has no other place to find one. Without it the node could answer nothing.
        if store_uri.is_some() && signing_keypair.is_none()
            && domains.iter().any(|d| d.ordering == Ordering::Grpc)
        {
            return Err("--store-uri requires --signing-keypair on a gRPC domain: every request and \
                response this node sends is signed by its member key".into());
        }
        // Read last, so a node with a bad flag elsewhere reports that one without reading a file.
        let tls = tls.resolve(ClientCertificates::Required)?;
        Ok(ParticipantConfig {
            id,
            submit,
            store_uri,
            store_user,
            store_pass,
            store_ns,
            store_db,
            listen,
            tls,
            admin_listen,
            components,
            domains,
            signing_keypair,
            auto_assign_delay: if no_auto_assign { None } else { auto_assign_delay },
            ack_interval,
            pruning_batch_size,
            auth,
            admin_users,
        })
    }
}

impl ParticipantConfig {
    /// **This node's member key is one key on every domain** (issue #315's design, R2 and Q7). A
    /// local party's id names its creator's key, so a node signing with two keys would give one
    /// hint two ids, and its second domain would refuse the party's hosting as K12's
    /// `FingerprintMismatch`. Canton gets this from the participant's one namespace. A gRPC
    /// domain signs with `--signing-keypair` and a chain domain with its own `--keypair`, so they
    /// must name the same key. **Reads the `--signing-keypair` file**, which `parse` never does,
    /// so `main` calls this before it starts anything.
    pub fn check_one_member_key(&self) -> Result<(), String> {
        // Compared as scheme-tagged keys: since #306 B a gRPC member key may be ML-DSA-65,
        // while a chain domain's relay key is always Ed25519, so those two never match.
        let mut keys: Vec<(String, altcanton_model::PublicKey)> = Vec::new();
        if let Some(path) = &self.signing_keypair
            && self.domains.iter().any(|d| d.chain.is_none())
        {
            let key = altcanton_validation::signature::SigningKey::read_key_file(path)
                .map_err(|e| format!("--signing-keypair {e}"))?;
            keys.push(("--signing-keypair".into(), key.public_key().clone()));
        }
        for d in &self.domains {
            if let Some(chain) = &d.chain {
                keys.push((format!("--domain {}'s --keypair", d.id),
                    altcanton_model::PublicKey::ed25519(solana_signer::Signer::pubkey(&chain.keypair).to_bytes())));
            }
        }
        if let Some((first, key)) = keys.first()
            && let Some((other, _)) = keys.iter().find(|(_, k)| k != key)
        {
            return Err(format!("{first} and {other} name different keys: this node's member key must be one key \
                on every domain, so that a party it allocates has one id everywhere"));
        }
        Ok(())
    }
}

/// The refusals that need two domains, or this node's own flags beside one.
fn check_across_domains(domains: &[DomainConfig]) -> Result<(), String> {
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
    Ok(())
}
