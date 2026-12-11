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
//! `--tls-cert <pem>` and `--tls-key <pem>` put TLS on `--listen` (issue #317's design, D1), on
//! either ordering path. `--tls-client-ca <pem>` then requires a client certificate that CA
//! signed for the `TopologyAdmin` service only: the sequencer and the relay on the same port take
//! none, as Canton's public sequencer API takes none, because members authenticate otherwise.
//! `--auth <verifier>` (the participant's verifiers: `unsafe-hmac256=<secret file>`,
//! `rs256-crt=<pem>`, `es256-crt=<pem>`, `jwks=<url>`; `none` by default) makes `TopologyAdmin`
//! require a bearer token whose user is one of the `--admin-user <id>`s, repeatable (issue #317's
//! design, D10). The audience defaults to `https://daml.com/jwt/aud/synchronizer/<domain>`;
//! `--auth-target-audience`, `--auth-max-token-lifetime` and `--auth-leeway` work as on the
//! participant. The ordering service on the same port takes no token.
//! `--member-auth on|off`, gRPC only, `on` by default (issue #387): the sequencer requires a
//! member's token on every `Submit` and `Subscribe` (`crate::member_auth`). `off` believes every
//! `sender` and `subscriber`, as before, for a test that drives the sequencer with a bare client.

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
    /// `--listen`'s TLS (issue #317's design, D1). `None` serves plaintext.
    pub tls: Option<altcanton_auth::tls::ServerTls>,
    /// `--auth*` (issue #317's design, D10): the verifier `TopologyAdmin` checks tokens with,
    /// loaded at startup by [`SyncConfig::admin_auth`]. `--auth none` by default.
    pub auth: altcanton_auth::jwt::AuthFlags,
    /// `--admin-user <id>`, repeatable: the users `TopologyAdmin` admits under `--auth`. Like
    /// Canton's Admin API `users` list, they exist only here.
    pub admin_users: Vec<String>,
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
    /// Piece 4, N9's `D`, in record time since issue #310: a lock may be taken over by
    /// an order stamped strictly more than this many milliseconds after the lock was
    /// taken. `--lock-ttl-ms`, default 60 000, always above `--confirmation-timeout-ms`.
    /// The gRPC sequencer reads it, and under `--ordering solana` it is fixed in the
    /// counter when the counter is created. The old `--lock-ttl`, in sequences, is refused.
    pub lock_ttl_ms: u64,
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
    /// `--retention-ms`, `--ordering solana` only: how old in record time an ordered batch may be
    /// compacted without every member's acknowledgement (issue #128's design, D6, Q5).
    pub retention_ms: u64,
    /// `--retention-min-sequences`, `--ordering solana` only: the last this many sequences are
    /// never force-compacted (Q8).
    pub retention_min_sequences: u64,
    /// `--member-auth` (issue #387), read under `--ordering grpc` only, where a sequencer runs.
    pub member_auth: crate::member_auth::MemberAuthMode,
    /// The one domain this process orders (D1). Stamped on every message the gRPC sequencer
    /// delivers, and on every message the mediator's chain reader builds.
    pub domain: DomainId,
    /// What the mediator holds at most (issues #95 and #165). `--max-live-requests`,
    /// `--max-live-bytes`, `--max-tree-views`, `--max-settled-roots` and `--max-settled-bytes`.
    pub limits: MediatorLimits,
}

/// **What the mediator holds at most** (issue #95). Without these, any process that
/// reaches the sequencer opens one aggregation per distinct root and the mediator holds
/// each until its deadline, so its memory grows with the rate a sender submits trees,
/// times the deadline, times whatever each tree declares.
///
/// **Canton bounds the same memory differently, and none of these three is Canton's.**
/// Its mediator keeps no count of pending requests at all. Every request is bounded by
/// the synchronizer's `maxRequestSize` (10 MiB by default), and the rate a member submits
/// at by the sequencer's traffic control (`DynamicSynchronizerParameters`, canton
/// 3694e3f, read 2026-12-07). Neither exists here: the transport is deliberately
/// unauthenticated and charges nobody. Its `TransactionProtocolLimits` does carry
/// `maxTransactionRootViews` (1 000 000) and `maxTransactionSubViews` (10 000 000), and a
/// comment in `EncryptedViewMessage.scala` says the first is not enforced on receipt.
/// `max_tree_views` is the same kind of bound, enforced, at a default sized to what a
/// guest can produce.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediatorLimits {
    /// Aggregations live at once. A tree arriving while this many are live is
    /// rejected as `mediator_overloaded`. `--max-live-requests`, at least 1.
    pub max_live: usize,
    /// The encoded informee trees of every live aggregation, summed, in bytes. A tree
    /// that would take the sum past it is rejected as `mediator_overloaded`. The
    /// count above bounds the map; this bounds what each entry holds, which the sender
    /// chooses, informee lists included. **The encoded bytes are a proxy, not a
    /// measurement:** an `Aggregator` also copies each confirming party's hosts from
    /// the topology, and the item's nullifiers wait beside it, so its memory can be a
    /// multiple of its tree's. `--max-live-bytes`, at least 1.
    pub max_live_bytes: usize,
    /// Views one informee tree may carry. More is `malformed_tree`, judged before
    /// `check_tree`'s own work, which is linear in the views. `--max-tree-views`, at
    /// least 1.
    pub max_tree_views: usize,
    /// Settled roots the mediator remembers at once (issue #165). A root is kept for
    /// twice the ledger time tolerance, and this bounds the memory a flood of trees can
    /// take within that window; past it the root settled first is forgotten early, with
    /// a warning. `--max-settled-roots`, at least 1.
    pub max_settled_roots: usize,
    /// The envelope bytes the settled roots keep, summed (issue #165). A rejected root
    /// keeps its whole verdict batch, whose rejection details a confirmer wrote, so the
    /// count alone does not bound it. `--max-settled-bytes`, at least 1.
    pub max_settled_bytes: usize,
}

/// `--max-live-requests`'s default. Requests that nobody answers stay live for §13's
/// 30 s deadline, so the mediator refuses none until they arrive at about 330 a second,
/// three times the ~108 one-create transactions a second a participant's store applied
/// in the scale benchmarks (#274). Answered requests settle sooner and leave more room.
pub const DEFAULT_MAX_LIVE: usize = 10_000;
/// `--max-live-bytes`'s default: 256 MiB of encoded trees, the same figure as a
/// guest transaction's memory budget (`altcanton-execution::limits`).
pub const DEFAULT_MAX_LIVE_BYTES: usize = 256 * 1024 * 1024;
/// `--max-tree-views`'s default: a guest transaction records at most
/// `altcanton_execution::limits::MAX_NODES` (1 000) actions and every view is rooted at
/// one, so no honest transaction carries more views. A reassignment carries one.
pub const DEFAULT_MAX_TREE_VIEWS: usize = 1_000;
/// `--max-settled-roots`'s default. A root is kept for twice the ledger time tolerance,
/// 120 s at the default 60 s, so the record forgets none early until roots settle at
/// about 830 a second, two and a half times the rate `DEFAULT_MAX_LIVE` admits. An
/// approved root keeps its settlement notice, a few hundred bytes; a rejected one keeps
/// its whole verdict batch, which `DEFAULT_MAX_SETTLED_BYTES` bounds.
pub const DEFAULT_MAX_SETTLED_ROOTS: usize = 100_000;
/// `--max-settled-bytes`'s default: 256 MiB, as `--max-live-bytes`.
pub const DEFAULT_MAX_SETTLED_BYTES: usize = 256 * 1024 * 1024;

impl Default for MediatorLimits {
    fn default() -> MediatorLimits {
        MediatorLimits { max_live: DEFAULT_MAX_LIVE, max_live_bytes: DEFAULT_MAX_LIVE_BYTES,
            max_tree_views: DEFAULT_MAX_TREE_VIEWS, max_settled_roots: DEFAULT_MAX_SETTLED_ROOTS,
            max_settled_bytes: DEFAULT_MAX_SETTLED_BYTES }
    }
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
    /// What the mediator holds at most (issue #95).
    pub limits: MediatorLimits,
}

impl SyncConfig {
    /// Parse args (excluding argv[0]). Returns a human-readable error string.
    pub fn parse<I: IntoIterator<Item = String>>(args: I) -> Result<SyncConfig, String> {
        let mut listen = None;
        let mut tls = altcanton_auth::tls::ServerTlsFlags::default();
        let mut auth = altcanton_auth::jwt::AuthFlags::default();
        let mut admin_users: Vec<String> = Vec::new();
        let mut topology_keypair: Option<PathBuf> = None;
        let mut next_topology_keypairs = Vec::new();
        let mut confirmation_timeout_ms = DEFAULT_CONFIRMATION_TIMEOUT_MS;
        let mut deadline_backstop_ms = DEFAULT_DEADLINE_BACKSTOP_MS;
        let mut lock_ttl_ms = crate::order_locks::DEFAULT_LOCK_TTL_MS;
        let mut mediator = "mediator".to_string();
        let mut relay_keypair: Option<PathBuf> = None;
        let mut batch_dir: Option<PathBuf> = None;
        let mut receipt_ttl_ms: Option<u64> = None;
        let mut pruning_interval_ms: Option<u64> = None;
        let mut retention_ms: Option<u64> = None;
        let mut retention_min_sequences: Option<u64> = None;
        let mut chain = ChainOptions::default();
        let mut domain = DomainId::default_domain();
        let mut limits = MediatorLimits::default();
        let mut member_auth: Option<crate::member_auth::MemberAuthMode> = None;
        // The three limits share one rule: a number of at least 1, since a zero
        // refuses every tree.
        fn limit(flag: &str, v: Option<String>) -> Result<usize, String> {
            let v = v.ok_or_else(|| format!("{flag} needs a value"))?;
            let n: usize = v.parse().map_err(|_| format!("{flag}: not a number: {v}"))?;
            if n == 0 { return Err(format!("{flag} must be at least 1: zero refuses every tree")); }
            Ok(n)
        }
        let mut it = args.into_iter();
        while let Some(a) = it.next() {
            if tls.parse_arg(&a, &mut it)? || auth.parse_arg(&a, &mut it)? {
                continue;
            }
            match a.as_str() {
                "--listen" => listen = Some(it.next().ok_or("--listen needs a value")?),
                "--member-auth" => member_auth = Some(crate::member_auth::MemberAuthMode::parse(
                    &it.next().ok_or("--member-auth needs a value: on or off")?)?),
                "--admin-user" => {
                    let raw = it.next().ok_or("--admin-user needs a value")?;
                    altcanton_auth::rights::check_user_id(&raw).map_err(|e| format!("--admin-user: {e}"))?;
                    if !admin_users.contains(&raw) { admin_users.push(raw); }
                }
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
                "--max-live-requests" => limits.max_live = limit(&a, it.next())?,
                "--max-live-bytes" => limits.max_live_bytes = limit(&a, it.next())?,
                "--max-tree-views" => limits.max_tree_views = limit(&a, it.next())?,
                "--max-settled-roots" => limits.max_settled_roots = limit(&a, it.next())?,
                "--max-settled-bytes" => limits.max_settled_bytes = limit(&a, it.next())?,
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
                "--retention-ms" => {
                    let v = it.next().ok_or("--retention-ms needs a value")?;
                    let ms: u64 = v.parse().map_err(|_| format!("--retention-ms: not a number: {v}"))?;
                    // A zero period would force-compact every batch a member has not read yet.
                    if ms == 0 { return Err("--retention-ms must be at least 1".into()); }
                    retention_ms = Some(ms);
                }
                "--retention-min-sequences" => {
                    let v = it.next().ok_or("--retention-min-sequences needs a value")?;
                    retention_min_sequences = Some(v.parse()
                        .map_err(|_| format!("--retention-min-sequences: not a number: {v}"))?);
                }
                "--lock-ttl-ms" => {
                    let v = it.next().ok_or("--lock-ttl-ms needs a value")?;
                    lock_ttl_ms = v.parse().map_err(|_| format!("--lock-ttl-ms: not a number: {v}"))?;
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
        // Issue #310: a lock that expired before its request's deadline could be taken over
        // while the request may still be approved, and its verdict's release would then be
        // stale. This also refuses zero.
        // Strictly above: an approve decided on a response stamped at the deadline is ordered
        // later still, and the difference is the time its verdict has to reach the orderer.
        if lock_ttl_ms <= confirmation_timeout_ms {
            return Err(format!("--lock-ttl-ms {lock_ttl_ms} is not above --confirmation-timeout-ms \
                {confirmation_timeout_ms}: a lock must outlive its request's deadline, with room for \
                the verdict to be ordered"));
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
            if retention_ms.is_some() {
                return Err("--retention-ms needs --ordering solana; under grpc no relay runs".into());
            }
            if retention_min_sequences.is_some() {
                return Err("--retention-min-sequences needs --ordering solana; under grpc no relay runs".into());
            }
        }
        // Issue #387: the relay has no member tokens; its members sign every request already.
        if ordering == Ordering::Solana && member_auth.is_some() {
            return Err("--member-auth needs --ordering grpc; under solana no sequencer runs".into());
        }
        let member_auth = member_auth.unwrap_or(crate::member_auth::MemberAuthMode::On);
        let receipt_ttl_ms = receipt_ttl_ms
            .unwrap_or(crate::relay::DEFAULT_RECEIPT_TTL.as_millis() as u64);
        let pruning_interval_ms = pruning_interval_ms
            .unwrap_or(crate::relay::DEFAULT_PRUNING_INTERVAL.as_millis() as u64);
        let retention_ms = retention_ms
            .unwrap_or(crate::relay::DEFAULT_RETENTION.as_millis() as u64);
        let retention_min_sequences = retention_min_sequences
            .unwrap_or(crate::relay::DEFAULT_RETENTION_MIN_SEQUENCES);
        // D10: a token without a list admits nobody, and a list without tokens means nothing.
        if auth.tuning_without_verifier() {
            return Err("--auth-target-audience, --auth-max-token-lifetime and --auth-leeway need --auth".into());
        }
        if !admin_users.is_empty() && auth.kind == altcanton_auth::jwt::AuthKind::None {
            return Err("--admin-user needs --auth: users mean nothing without tokens".into());
        }
        if admin_users.is_empty() && auth.kind != altcanton_auth::jwt::AuthKind::None {
            return Err("--auth needs at least one --admin-user: without one, nobody could call TopologyAdmin".into());
        }
        let chain = chain.resolve()?;
        // Read last, so a bad flag elsewhere is reported without reading a file.
        let tls = tls.resolve(altcanton_auth::tls::ClientCertificates::AdminOnly)?;
        Ok(SyncConfig { listen, tls, auth, admin_users, topology_keypair, next_topology_keypairs, confirmation_timeout_ms, deadline_backstop_ms,
            lock_ttl_ms, mediator, ordering, chain, relay_keypair, batch_dir, receipt_ttl_ms, pruning_interval_ms, retention_ms,
            retention_min_sequences, member_auth, domain, limits })
    }

    /// `TopologyAdmin`'s check (D10): open under `--auth none`, otherwise the verifier, loaded
    /// now, and the `--admin-user` list. A JWKS verifier fetches its keys here, so a wrong URL
    /// stops the synchronizer at startup.
    pub async fn admin_auth(&self) -> Result<altcanton_auth::admin::AdminAuth, String> {
        let audience = altcanton_auth::admin::synchronizer_audience(self.domain.as_str());
        Ok(match self.auth.load(audience).await? {
            None => altcanton_auth::admin::AdminAuth::open(),
            Some(verifier) => altcanton_auth::admin::AdminAuth::users(verifier, self.admin_users.iter().cloned())
                .for_node(SYNCHRONIZER),
        })
    }

    /// Whether admin tokens would cross the network in clear (D1): `--auth` on, `--listen`
    /// plaintext, and its address not loopback. A `host:port` that is not an IP address counts
    /// as not loopback, on the safe side.
    pub fn tokens_in_clear(&self) -> bool {
        self.auth.kind != altcanton_auth::jwt::AuthKind::None && self.tls.is_none()
            && !self.listen.parse::<std::net::SocketAddr>().is_ok_and(|a| a.ip().is_loopback())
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
            limits: self.limits,
        }
    }
}
