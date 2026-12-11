use altcanton_chain::config::{ChainConfig, Ordering};
use altcanton_proto::SequencerServer;
use altcanton_model::Topology;
use altcanton_sync::on_chain::{self, ChainDomainConfig, Running};
use altcanton_sync::{SequencerHandle, SequencerService, SharedTopology, SyncConfig, TopologyAdminService,
    TopologySigners,
    INBOX, SYNCHRONIZER};
use altcanton_validation::topology::SigningKey;
use std::sync::Arc;
use tonic::transport::Server;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

#[tokio::main]
async fn main() -> Result<(), BoxError> {
    // Newline-delimited JSON to `log/synchronizer.log` in full and to stderr from
    // WARN up (issue #363, Canton's layout), each through a background writer
    // (issue #62), so a stalled reader or disk drops events rather than stalling
    // the ordering actor. `logging` says what that trades, and why the guard
    // lives as long as `main`.
    let (log, args) = altcanton_sync::logging::LogOptions::split(std::env::args().skip(1))?;
    let logging = altcanton_sync::logging::init(&log, format!("log/{SYNCHRONIZER}.log"))?;
    logging.report_drops(SYNCHRONIZER);

    let mut cfg = SyncConfig::parse(args)?;
    // Issue #317, D10: loaded before anything binds, so a bad verifier stops the node at once.
    let admin_auth = cfg.admin_auth().await?;
    tracing::info!(node = SYNCHRONIZER, auth = admin_auth.is_on(), admin_users = cfg.admin_users.len(),
        "admin service authentication");
    // D1, as on the participant: a token over plaintext can be read off the wire by anyone between
    // the admin and this node, and replayed until it expires.
    if cfg.tokens_in_clear() {
        tracing::warn!(node = SYNCHRONIZER, listen = %cfg.listen,
            "--auth is on and --listen is plaintext on a non-loopback address: admin tokens cross the network \
             in clear; give --tls-cert and --tls-key");
    }
    match cfg.ordering {
        Ordering::Grpc => on_grpc(cfg, admin_auth).await,
        Ordering::Solana => {
            let chain = cfg.chain.take().expect("--ordering solana resolves a chain config");
            on_chain(cfg, chain, admin_auth).await
        }
    }
}

/// `--ordering grpc`: the in-memory sequencer serves `--listen`, and the mediator subscribes to it.
async fn on_grpc(cfg: SyncConfig, admin_auth: altcanton_auth::admin::AdminAuth) -> Result<(), BoxError> {
    let addr = cfg.listen.parse()?;
    let path = cfg.topology_keypair.as_ref().expect("--ordering grpc requires it");
    // #285 stage B: a Solana keypair file for an Ed25519 key, or an `ml-dsa-65:` file.
    let genesis_key = SigningKey::read_key_file(path).map_err(|e| format!("--topology-keypair {e}"))?;
    altcanton_model::topology::check_genesis_key(genesis_key.public_key())
        .map_err(|e| format!("--topology-keypair {}: {e}", path.display()))?;
    // Piece 3: the domain starts empty, and every member and hosting arrives as a
    // topology transaction this process orders and folds.
    let topology = SharedTopology::new(Topology::genesis());
    // Piece 4: the sequencer holds the in-flight lock set, and only this mediator releases.
    let handle = SequencerHandle::spawn_with(cfg.domain.clone(), INBOX,
        altcanton_sync::order_locks::OrderLocks::new(cfg.mediator.clone(), cfg.lock_ttl_ms));
    // Subscribe, then spawn. Delivery is live-only, so a mediator that subscribed
    // inside its own spawned future could miss a tree submitted meanwhile: the
    // rule `altcanton_participant::run::subscribe` states, applied here. The event
    // sits between the two, so a line saying the mediator subscribed is written
    // only once it has.
    // #306 A4a: every key the topology key may rotate to, beside the genesis key.
    let mut next = Vec::new();
    for path in &cfg.next_topology_keypairs {
        next.push(SigningKey::read_key_file(path).map_err(|e| format!("--next-topology-keypair {e}"))?);
    }
    let signers = TopologySigners::new(genesis_key, next);
    let mediator_cfg = cfg.mediator_config(topology.clone(), signers.clone());
    let inbox = handle.subscribe(mediator_cfg.mediator.clone()).await;
    tracing::info!(node = SYNCHRONIZER, mediator = %cfg.mediator, "mediator subscribed");
    let mut mediator =
        tokio::spawn(altcanton_sync::mediator::run(handle.clone(), mediator_cfg, inbox));
    // Issue #387: the sequencer checks a member's token on every call, against the topology the
    // mediator folds, and drops tokens and streams that a fold revokes.
    let member_auth = altcanton_sync::MemberAuth::new(cfg.member_auth, cfg.domain.clone(), &cfg.mediator,
        topology.clone(), altcanton_sync::member_auth::Limits::default());
    tracing::info!(node = SYNCHRONIZER, member_auth = ?cfg.member_auth, "sequencer member authentication");
    let svc = SequencerService::with_member_auth(handle.clone(), member_auth.clone());
    let admin = TopologyAdminService { orderer: handle, sender: SYNCHRONIZER.to_string(),
        signers, domain: cfg.domain.clone(), state: topology };
    // `node` here too. This event is outside the actor, so it has no span, and it
    // is the one event a reader of this binary's stream sees first.
    let listener = tokio::net::TcpListener::bind::<std::net::SocketAddr>(addr).await
        .map_err(|e| format!("--listen {}: {e}", cfg.listen))?;
    tracing::info!(node = SYNCHRONIZER, listen = %cfg.listen, domain = %cfg.domain,
        tls = cfg.tls.is_some(), "sequencer listening");
    // Issue #317: under `--tls-client-ca` the admin service alone requires a client certificate,
    // and under `--auth` an admin user's token (D10). The sequencer takes neither: its members
    // authenticate with their topology keys instead (issue #387).
    let router = Server::builder().add_service(SequencerServer::new(svc))
        .add_service(altcanton_proto::SequencerAuthenticationServer::new(
            altcanton_sync::MemberAuthService::new(member_auth)))
        .add_service(altcanton_sync::topology::admin_service(admin, cfg.tls.as_ref(), &admin_auth));
    let serving = altcanton_auth::tls::serve(router, listener, cfg.tls.clone(), SYNCHRONIZER.to_string());
    // **A stopped mediator stops the binary.** It returns when a verdict fails to
    // order, which can strand every recipient's locks, or when its inbox closes. The
    // inbox closes when the sequencer drops the mediator as a slow subscriber (§7),
    // or when the sequencer stops. A synchronizer serving submits with no mediator
    // behind it would sequence requests that never draw a verdict.
    tokio::select! {
        served = serving => served?,
        stopped = &mut mediator => {
            stopped??;
            return Err("the mediator's inbox closed".into());
        }
    }
    Ok(())
}

/// `--ordering solana`: `--listen` serves the relay, the chain assigns every sequence, and the
/// mediator reads the chain rather than an in-process subscription. **No sequencer runs here.**
/// `altcanton_sync::on_chain::start` does the work once the keys are read.
async fn on_chain(cfg: SyncConfig, chain: ChainConfig, admin_auth: altcanton_auth::admin::AdminAuth)
    -> Result<(), BoxError>
{
    let relay_keypair = cfg.relay_keypair.as_ref().expect("--ordering solana requires it");
    let relay_keypair = Arc::new(
        solana_keypair::read_keypair_file(relay_keypair)
            .map_err(|e| format!("--relay-keypair {}: {e}", relay_keypair.display()))?,
    );
    // **The relay's key derives the counter**, so a `--relay-key` naming another one would point
    // every reader at a counter this process never writes. Refused here, where the message can
    // name both keys, rather than leaving every participant idling on an empty history.
    //
    // The comparison lives in `altcanton_chain::config` because that module already imports
    // `solana_address::Address`, and because a free function can be tested without a binary.
    let relay_key = solana_signer::Signer::pubkey(relay_keypair.as_ref());
    altcanton_chain::config::check_relay_key(&chain.relay_key, &relay_key)?;
    let batch_dir = cfg.batch_dir.clone().expect("--ordering solana requires it");
    // `RelayService::new` needs the directory to exist. Created here, with its parents, because
    // refusing to start over a missing directory helps nobody.
    std::fs::create_dir_all(&batch_dir)
        .map_err(|e| format!("--batch-dir {}: {e}", batch_dir.display()))?;
    let listener = tokio::net::TcpListener::bind(&cfg.listen).await
        .map_err(|e| format!("--listen {}: {e}", cfg.listen))?;

    let domain = ChainDomainConfig { mediator: cfg.mediator.clone(), domain: cfg.domain.clone(),
        relay_keypair, batch_dir, lock_ttl_ms: cfg.lock_ttl_ms, confirmation_timeout_ms: cfg.confirmation_timeout_ms,
        deadline_backstop_ms: cfg.deadline_backstop_ms, limits: cfg.limits, tls: cfg.tls.clone(), admin_auth,
        receipt_ttl: std::time::Duration::from_millis(cfg.receipt_ttl_ms),
        pruning_interval: std::time::Duration::from_millis(cfg.pruning_interval_ms),
        retention: altcanton_sync::relay::Retention { period: std::time::Duration::from_millis(cfg.retention_ms),
            min_sequences: cfg.retention_min_sequences } };
    let Running { serving, mut reading, mut mediator } = on_chain::start(&chain, domain, listener).await?;
    tokio::select! {
        served = serving => served??,
        stopped = &mut mediator => {
            stopped??;
            return Err("the mediator's inbox closed".into());
        }
        read = &mut reading => {
            read??;
            return Err("the chain reader ended".into());
        }
    }
    Ok(())
}
