use altcanton_chain::reader;
use altcanton_chain::solana::SolanaOrderer;
use altcanton_chain::{Delivery, Orderer};
use altcanton_participant::client;
use altcanton_participant::config::{DomainConfig, ParticipantConfig};
use altcanton_participant::run::{self, Route};
use altcanton_participant::submission::{SubmissionService, SubmitRoute};
use altcanton_participant::topology::Topologies;
use altcanton_proto::participant::submission_server::SubmissionServer;
use altcanton_proto::{Envelope, SubscribeRequest};
use altcanton_store::SurrealStore;
use altcanton_view::ParticipantStore;
use std::collections::BTreeMap;
use std::sync::Arc;
use altcanton_validation::topology::SigningKey;
use std::time::Duration;
use tokio_stream::{Stream, StreamExt};
use tonic::transport::Server;

type BoxError = Box<dyn std::error::Error>;

#[tokio::main]
async fn main() -> Result<(), BoxError> {
    // Newline-delimited JSON to `log/<id>.log` in full and to stderr from WARN up
    // (issue #363, Canton's layout), each through a background writer (issue
    // #62), so a stalled reader or disk drops events rather than stalling the
    // apply loop or a request. `logging` says what that trades, and why the guard
    // lives as long as `main`. The configuration is parsed first, for the id that
    // names the file; a parse error has no event to write anyway.
    let (log, args) = altcanton_participant::logging::LogOptions::split(std::env::args().skip(1))?;
    let mut cfg = ParticipantConfig::parse(args)?;
    let logging = altcanton_participant::logging::init(&log, format!("log/{}.log", cfg.id))?;

    // Joined rather than recorded with `?`, for the reason submission.rs gives:
    // `Debug` on a `Vec<String>` puts escaped Rust syntax into the JSON.
    tracing::info!(
        node = %cfg.id,
        domains = %cfg.domains.iter().map(|d| d.id.as_str()).collect::<Vec<_>>().join(","),
        "participant starting"
    );
    logging.report_drops(cfg.id.clone());
    for d in &cfg.domains {
        tracing::info!(
            node = %cfg.id,
            domain = %d.id,
            // The chain path has no synchronizer to name, and the relay is what it talks to.
            synchronizer = %d.synchronizer.clone().unwrap_or_default(),
            ordering = ?d.ordering,
            mediator = %d.mediator,
            "domain configured"
        );
    }
    // Without a store every component is loaded once here, so a refused one stops the node at
    // startup: admission, a module configured twice, one set of bytes under two names, or a
    // component whose `module()` names another module. With a store, `serve` loads them into the
    // package table and runs the same checks there (issue #315, R10).
    if cfg.store_uri.is_none() {
        altcanton_execution::host::ComponentRegistry::new(cfg.components.clone())
            .map_err(|e| format!("node {}: {e:#}", cfg.id))?;
    }
    // Issue #315, R2 and Q7: one member key on every domain, so a party has one id everywhere.
    cfg.check_one_member_key().map_err(|e| format!("node {}: {e}", cfg.id))?;
    if cfg.store_uri.is_some() {
        return serve(cfg).await;
    }
    // The 3a transport path. `ParticipantConfig::parse` refuses a second domain without a store.
    let domain = cfg.domains.pop().expect("parse gives at least one domain");
    match domain.chain {
        Some(_) => unreachable!("ParticipantConfig::parse refuses --ordering solana without --store-uri"),
        None => {
            let synchronizer = domain.synchronizer.as_deref().expect("--ordering grpc requires --synchronizer");
            // Issue #387: with a member key, as a member; without one, only a sequencer under
            // `--member-auth off` will have it.
            if let Some(path) = &cfg.signing_keypair {
                let signer = Arc::new(SigningKey::read_key_file(path).map_err(|e| format!("--signing-keypair {e}"))?);
                let mut c = client::MemberClient::connect(synchronizer, domain.synchronizer_tls.as_ref(),
                    cfg.id.clone(), domain.id.clone(), signer).await.map_err(|e| -> BoxError { e })?;
                let stream = c.subscribe().await?;
                return report(cfg, &domain.id, stream, c).await;
            }
            let mut c = client::connect_with(synchronizer, domain.synchronizer_tls.as_ref()).await
                .map_err(|e| -> BoxError { e })?;
            // Subscribe first (live-only), so the node observes its own submission in the
            // ordered stream, then report what arrives.
            let stream = c
                .subscribe(SubscribeRequest { subscriber: cfg.id.clone() })
                .await?
                .into_inner();
            report(cfg, &domain.id, stream, c).await
        }
    }
}

/// The error an apply stream's item carries, whichever ordering path raised it.
type SendError = Box<dyn std::error::Error + Send + Sync>;

/// One domain's deliveries, boxed so that a gRPC domain and a chain domain fit one `Vec`.
type Deliveries = std::pin::Pin<Box<dyn Stream<Item = Result<Delivery, SendError>> + Send>>;

/// One domain's orderer, either path. **An enum rather than `dyn Orderer`**, because
/// `Orderer::submit` returns `impl Future` and so is not dyn-compatible.
#[derive(Clone)]
enum AnyOrderer {
    /// Issue #387: a member's client, whose submits carry its token.
    Grpc(client::MemberClient),
    Chain(SolanaOrderer),
}

impl Orderer for AnyOrderer {
    fn order(&self, item: altcanton_chain::OrderItem)
        -> impl std::future::Future<Output = Result<u64, altcanton_chain::OrderError>> + Send
    {
        let this = self.clone();
        async move {
            match this {
                // The path form: see `altcanton_chain`'s own note on method syntax.
                AnyOrderer::Grpc(c) => Orderer::order(&c, item).await,
                AnyOrderer::Chain(o) => Orderer::order(&o, item).await,
            }
        }
    }

    fn domain_time(&self)
        -> impl std::future::Future<Output = Result<i64, altcanton_chain::OrderError>> + Send
    {
        let this = self.clone();
        async move {
            match this {
                AnyOrderer::Grpc(c) => Orderer::domain_time(&c).await,
                AnyOrderer::Chain(o) => Orderer::domain_time(&o).await,
            }
        }
    }
}

/// One domain, prepared but not yet subscribed on the gRPC path.
enum Opened {
    Chain { stream: Deliveries, orderer: AnyOrderer, wait: Duration },
    Grpc { client: client::MemberClient },
}

/// Prepare one domain: a chain domain's reader starts, a gRPC domain's client connects.
///
/// **A persisted store resumes, a fresh one starts live, and a mixed one is refused**, on the
/// chain path, per domain. The watermark alone is not enough: the reader pages by signature.
/// `start_from` holds the decision and its reasons, because no test here runs a binary.
///
/// **A gRPC domain is not subscribed here.** Its sequencer drops a subscriber whose channel
/// fills (§7), and nothing drains it until the apply loop starts, so `serve` subscribes every
/// gRPC domain only after every domain is prepared. A chain reader waits for its reader instead.
async fn open(id: &str, store: &ParticipantStore, domain: &DomainConfig, topologies: &Topologies,
    grpc_signer: Option<&Arc<SigningKey>>) -> Result<Opened, BoxError>
{
    let name = &domain.id;
    Ok(match &domain.chain {
        Some(chain) => {
            let members = topologies.members(name);
            let orderer = chain.orderer(id, &members)?;
            let start = reader::start_from(
                store.applied_seq(name).await?, store.last_signature(name).await?.as_deref())?;
            tracing::info!(node = %id, domain = %name, start = ?start, "reading the chain");
            let stream = reader::read(chain.reader(id, name.as_str(), &members), start).await?;
            Opened::Chain {
                stream: Box::pin(stream.map(|item| item.map_err(SendError::from))),
                orderer: AnyOrderer::Chain(orderer),
                wait: chain.fetch_timeout,
            }
        }
        None => {
            let synchronizer = domain.synchronizer.as_deref().expect("--ordering grpc requires --synchronizer");
            // Issue #387: this node authenticates to the sequencer with its member key.
            let signer = grpc_signer.expect("the config requires --signing-keypair on a gRPC domain").clone();
            Opened::Grpc { client: client::MemberClient::connect(synchronizer, domain.synchronizer_tls.as_ref(),
                id.to_string(), name.clone(), signer).await.map_err(|e| -> BoxError { e })? }
        }
    })
}

/// Canton's startup users (D4): `participant_admin` and every `--admin-user`, each created with
/// `ParticipantAdmin` when absent and left exactly as it is when present.
async fn ensure_admins(cfg: &ParticipantConfig, store: &SurrealStore) -> Result<(), BoxError> {
    let mut admins = vec![altcanton_auth::rights::PARTICIPANT_ADMIN.to_string()];
    admins.extend(cfg.admin_users.iter().cloned());
    for admin in admins {
        let created = altcanton_view::users::ensure_admin(store, &admin).await
            .map_err(|e| format!("node {}: creating user {admin}: {e:?}", cfg.id))?;
        if created {
            tracing::info!(node = %cfg.id, user = %admin, "created an administrator user");
        }
    }
    Ok(())
}

async fn connect_store(cfg: &ParticipantConfig, uri: &str) -> Result<ParticipantStore, BoxError> {
    let store_cfg = altcanton_store::StoreConfig {
        url: uri.to_string(),
        namespace: cfg.store_ns.clone().unwrap_or_else(|| "altcanton".to_string()),
        database: cfg.store_db.clone().unwrap_or_else(|| cfg.id.clone()),
        username: cfg.store_user.clone().unwrap_or_else(|| cfg.id.clone()),
        password: cfg.store_pass.clone()
            .ok_or("--store-uri needs --store-pass: the store signs in as a database user")?,
    };
    let store = ParticipantStore::connect(&cfg.id, &store_cfg).await?;
    store.bootstrap().await?;
    Ok(store)
}

/// The 3b view path: project, validate and apply every domain's deliveries through one
/// worker, and serve submissions when `--listen` is given. **One function for every
/// ordering**, because only the streams and the orderers differ between them.
async fn serve(mut cfg: ParticipantConfig) -> Result<(), BoxError> {
    let uri = cfg.store_uri.clone().expect("serve runs with a store");
    let store = connect_store(&cfg, &uri).await?;
    // Issue #315, R10: one registry for the node's whole life, from the store's package table
    // after each `--component` file is imported into it. The apply loop, the submission service
    // and the package admin share it, and an upload replaces it whole.
    let packages = altcanton_participant::packages::load_at_start(&cfg.id, &store.inner, &cfg.components).await
        .map_err(|e| format!("node {}: {e}", cfg.id))?;
    // Issue #317, stage A2: the verifier, loaded before anything listens, so a bad key file or an
    // unreachable JWKS URL stops the node at startup.
    let verifier = cfg.auth.load(altcanton_auth::jwt::participant_audience(&cfg.id)).await
        .map_err(|e| format!("node {}: {e}", cfg.id))?;
    // Users mean something only with tokens on, so `--auth none` writes none and runs as before.
    if verifier.is_some() {
        ensure_admins(&cfg, &store.inner).await?;
    }
    let guard = Arc::new(match &verifier {
        Some(v) => altcanton_participant::auth::Guard::users(store.inner.clone(), v.leeway()),
        None => altcanton_participant::auth::Guard::wildcard(),
    });
    let mut streams = Vec::new();
    let mut routes = BTreeMap::new();
    let mut submit_routes = BTreeMap::new();
    // Issue #315: the admin service orders each domain's topology through its orderer, signed
    // with this node's member key there.
    let mut admin_routes = BTreeMap::new();
    // **The longest domain's bound.** It bounds how long a delivery with a cursor waits for
    // room in the one queue, and a chain domain's backlog is what that bound was set for.
    let mut queue_wait = Duration::ZERO;
    let domains = std::mem::take(&mut cfg.domains);
    // The router's ranking (G2), read before the blocks move into the loop below.
    let priorities: BTreeMap<_, _> = domains.iter().map(|d| (d.id.clone(), d.priority)).collect();
    // Each domain's genesis. Every member needs a key (piece 5, K2); a chain reader also
    // attributes an order by it (the topology ledger design, section 4, check 6), and a chain genesis
    // admits the mediator under the topology key, which is what the synchronizer signs its
    // topology orders with (T6). Built before the readers start, which read their members here.
    let topologies = Topologies::from_genesis(domains.iter().map(|d| {
        let genesis = match (&d.chain, d.topology_key.clone()) {
            (Some(_), key) => altcanton_model::Topology::genesis_with_members(
                [(d.mediator.clone(), key)]),
            (None, _) => altcanton_model::Topology::genesis(),
        };
        (d.id.clone(), genesis)
    }));
    // Piece 5-2, K2: the key this node signs with on its gRPC domains. A chain domain signs
    // with its own `--keypair`, below.
    let grpc_signer = match &cfg.signing_keypair {
        // #285 stage B: a Solana keypair file for an Ed25519 key, or an `ml-dsa-65:` file.
        Some(path) => Some(Arc::new(SigningKey::read_key_file(path)
            .map_err(|e| format!("--signing-keypair {e}"))?)),
        None => None,
    };
    let mut opened = Vec::with_capacity(domains.len());
    for domain in &domains {
        opened.push(open(&cfg.id, &store, domain, &topologies, grpc_signer.as_ref()).await?);
    }
    for (domain, opened) in domains.into_iter().zip(opened) {
        let name = domain.id.clone();
        let signer = match &domain.chain {
            Some(chain) => Arc::new(SigningKey::from_bytes(chain.keypair.secret_bytes())),
            None => grpc_signer.clone().expect("the config requires --signing-keypair on a gRPC domain"),
        };
        let topology_key = domain.topology_key.expect("the config requires --topology-key with a store");
        // Issue #128, R3: a chain domain's relay hears this node's watermark every interval.
        if let Some(chain) = &domain.chain {
            let watermark_store = ParticipantStore { inner: store.inner.clone(), node: cfg.id.clone() };
            let watermark_domain = name.clone();
            tokio::spawn(altcanton_participant::acknowledge::run(
                cfg.id.clone(),
                name.to_string(),
                chain.relay_client()?,
                chain.keypair.insecure_clone(),
                altcanton_chain::solana::counter_address(&chain.relay_key),
                cfg.ack_interval,
                move || {
                    let (store, domain) = (ParticipantStore { inner: watermark_store.inner.clone(),
                        node: watermark_store.node.clone() }, watermark_domain.clone());
                    async move { store.applied_seq(&domain).await.map_err(|e| format!("{e:?}")) }
                },
            ));
        }
        let (stream, orderer, wait): (Deliveries, AnyOrderer, Duration) = match opened {
            Opened::Chain { stream, orderer, wait } => (stream, orderer, wait),
            Opened::Grpc { mut client } => {
                // Delivery is live-only. A submission sequenced before this participant
                // subscribes never reaches it, and the request then waits for an outcome
                // that cannot arrive. So register first, and bind the listener only after.
                // Issue #387: authenticated, as a candidate until the domain admits this node.
                let stream = client.subscribe().await?;
                // The gRPC stream carries no cursor, so no delivery ever reads this bound.
                (Box::pin(stream.map(|item| item.map(Delivery::from).map_err(SendError::from))),
                    AnyOrderer::Grpc(client), reader::DEFAULT_FETCH_TIMEOUT)
            }
        };
        queue_wait = queue_wait.max(wait);
        streams.push((name.clone(), stream));
        admin_routes.insert(name.clone(), (orderer.clone(), signer.clone()));
        submit_routes.insert(name.clone(), SubmitRoute {
            orderer: orderer.clone(),
            mediator: domain.mediator.clone(),
            signer: signer.clone(),
        });
        routes.insert(name, Route { mediator: domain.mediator, orderer, topology_key, signer });
    }

    let (outcomes, _) = tokio::sync::broadcast::channel(run::QUEUE);
    // Taken before `store` moves into the apply loop. `SurrealStore` clones as a
    // handle onto one client, so the service opens no second connection.
    let submission_store: SurrealStore = store.inner.clone();

    // The apply loop takes the sender itself, not a clone, so it holds the last
    // one. A broadcast channel closes only when every sender drops, and a sender
    // kept here would leave a request waiting on a loop that has stopped.
    //
    // **The service exists whenever something uses it**: `--listen` serves it, and
    // issue #245's automatic assignment orders through it, so `--no-auto-assign`
    // without `--listen` builds none. Without either, nothing would ever read its
    // receiver, and a live, never-read receiver would make `send`'s "nothing is
    // subscribed" comment in `run.rs` false for this binary.
    // #264 (I11): interface filters and views, over the node's shared registry, read by both
    // the read services and a submission that waits for its transaction.
    let views = cfg.listen.is_some().then(|| Arc::new(altcanton_participant::interface_views::ServedViews::new(
        packages.clone(), &cfg.id, Some(topologies.clone()))));
    let svc = (cfg.listen.is_some() || cfg.auto_assign_delay.is_some()).then(|| {
        let s = SubmissionService::new(
            cfg.id.clone(),
            submit_routes,
            submission_store,
            packages.clone(),
            outcomes.subscribe(),
            topologies.clone(),
        )
        .with_priorities(&priorities)
        .with_guard(guard.clone());
        Arc::new(match &views { Some(v) => s.with_views(v.clone()), None => s })
    });
    // #260's read services, on the same address. Their receiver only wakes a stream with
    // no end; built only when something serves them.
    let ledger_api = cfg.listen.is_some().then(|| {
        let api = altcanton_participant::ledger_api::LedgerApi::new(
            ParticipantStore { inner: store.inner.clone(), node: store.node.clone() }, outcomes.subscribe())
            .with_guard(guard.clone());
        Arc::new(match &views { Some(v) => api.with_views(v.clone()), None => api })
    });
    // Issue #317: users mean something only with tokens on, and an open door here would let
    // anyone grant themselves rights before authentication is turned on.
    let user_management = verifier.is_some().then(|| altcanton_proto::user_management::user_management_service_server
        ::UserManagementServiceServer::new(altcanton_participant::users::UserManagement::new(
            store.inner.clone(), guard.clone())));
    // #254's pruning service, on the same address. Under --auth every call needs ParticipantAdmin
    // (issue #415, `altcanton_participant::pruning`). Its commitment step runs in the apply
    // worker, which takes the receiver.
    let (prune_control, prune_steps) = match &cfg.listen {
        Some(_) => { let (tx, rx) = tokio::sync::mpsc::channel(1); (Some(tx), Some(rx)) }
        None => (None, None),
    };
    let pruning_api = prune_control.map(|control| altcanton_participant::pruning::PruningApi::new(
        ParticipantStore { inner: store.inner.clone(), node: store.node.clone() }, topologies.clone())
        .with_control(control).with_batch_size(cfg.pruning_batch_size).with_guard(guard.clone()));
    let assigner = match (&svc, cfg.auto_assign_delay) {
        (Some(svc), Some(delay)) => {
            tracing::info!(node = %cfg.id, delay_ms = delay.as_millis() as u64, "automatic assignment on");
            Some(altcanton_participant::auto_assign::spawn(svc.clone(),
                altcanton_participant::auto_assign::Policy::new(delay)))
        }
        _ => None,
    };

    // Issue #315 (R13): the admin services, on an address of their own. Built before the apply
    // loop takes the topologies, and bound before it starts, so a port in use stops the node
    // with the flag's name before it reads anything.
    let admin = match &cfg.admin_listen {
        Some(addr) => {
            // Issue #415: under --auth every call needs ParticipantAdmin.
            let admin = altcanton_participant::admin::PartyAdmin::new(cfg.id.clone(), admin_routes, topologies.clone())
                .with_guard(guard.clone());
            // The package service asks the party service's guard, so both take one rule.
            let package_admin = altcanton_participant::packages::PackageAdmin::new(admin.clone(), store.inner.clone(),
                packages.clone());
            let parsed: std::net::SocketAddr = addr.parse().map_err(|e| format!("--admin-listen {addr}: {e}"))?;
            let listener = tokio::net::TcpListener::bind(parsed).await
                .map_err(|e| format!("--admin-listen {addr}: {e}"))?;
            tracing::info!(node = %cfg.id, admin_listen = %addr, "admin services starting");
            // Without --auth anyone who reaches the address may allocate parties and upload
            // packages; with it, the address is plaintext (no --tls-* reaches it), so a token
            // crosses the network in clear. Say which when it is reachable from beyond this machine.
            if !parsed.ip().is_loopback() {
                match verifier.is_some() {
                    false => tracing::warn!(node = %cfg.id, admin_listen = %addr,
                        "the admin services are plaintext and unauthenticated, and listen beyond loopback"),
                    true => tracing::warn!(node = %cfg.id, admin_listen = %addr,
                        "the admin services are plaintext and listen beyond loopback: tokens cross the network in clear"),
                }
            }
            Some((admin, package_admin, listener))
        }
        None => None,
    };
    let mut admin_serving = match admin {
        Some((admin, package_admin, listener)) => {
            // Issue #415: the same layer as --listen's, so a call without a valid token is
            // refused before the service sees it, and a service added here later is behind it.
            let router = Server::builder().layer(altcanton_auth::layer::AuthLayer::new(verifier.clone()))
                .add_service(altcanton_proto::admin::party_management_service_server::PartyManagementServiceServer::new(admin))
                .add_service(altcanton_proto::admin::package_management_service_server::PackageManagementServiceServer::new(
                    package_admin));
            tokio::spawn(altcanton_auth::tls::serve(router, listener, None, cfg.id.clone()))
        }
        // Never finishes: a node without `--admin-listen` serves no admin call.
        None => tokio::spawn(std::future::pending::<Result<(), tonic::transport::Error>>()),
    };

    let mut apply = tokio::spawn(run::apply_stream_controlled(
        streams,
        store,
        cfg.id.clone(),
        routes,
        packages.clone(),
        outcomes,
        queue_wait,
        topologies,
        assigner,
        prune_steps,
    ));

    let Some(listen) = cfg.listen.clone() else {
        return tokio::select! {
            applied = &mut apply => applied?.map_err(|e| -> BoxError { e }),
            served = &mut admin_serving => { served??; Err("the admin service stopped".into()) }
        };
    };
    let svc = svc.expect("--listen was Some, so the service was built above");
    let addr: std::net::SocketAddr = listen.parse()?;
    // Bound here rather than inside the spawned task, so a port in use stops the node with
    // the flag's name. Issue #317 needed the listener in hand to wrap it in TLS.
    let listener = tokio::net::TcpListener::bind(addr).await
        .map_err(|e| format!("--listen {listen}: {e}"))?;
    tracing::info!(node = %cfg.id, listen = %listen, tls = cfg.tls.is_some(), auth = verifier.is_some(),
        "submission service starting");
    // D1: tokens over plaintext can be read off the wire by anyone between client and node.
    if verifier.is_some() && cfg.tls.is_none() && !addr.ip().is_loopback() {
        tracing::warn!(node = %cfg.id, listen = %listen,
            "--auth is on and --listen is plaintext on a non-loopback address: tokens cross the network in clear; \
             give --tls-cert and --tls-key");
    }
    let ledger_api = ledger_api.expect("--listen was Some");
    // D8: the layer verifies every call's token before any service sees it, so a service added
    // here later is behind it too.
    let router = Server::builder()
        .layer(altcanton_auth::layer::AuthLayer::new(verifier.clone()))
        .add_optional_service(user_management)
        .add_service(SubmissionServer::from_arc(svc))
        .add_service(altcanton_proto::ledger::state_service_server::StateServiceServer::from_arc(ledger_api.clone()))
        .add_service(altcanton_proto::ledger::update_service_server::UpdateServiceServer::from_arc(ledger_api))
        .add_service(altcanton_proto::pruning::pruning_service_server::PruningServiceServer::new(
            pruning_api.expect("--listen was Some")));
    let mut serving = tokio::spawn(altcanton_auth::tls::serve(router, listener, cfg.tls.clone(), cfg.id.clone()));

    // A participant whose apply loop stopped would accept submissions whose
    // outcome it can never report, answering every one with Aborted. Stop
    // instead, with the apply loop's own error.
    tokio::select! {
        applied = &mut apply => {
            applied?.map_err(|e| -> BoxError { e })?;
            Ok(())
        }
        served = &mut serving => {
            served??;
            Ok(())
        }
        // The admin server returns only when it fails, so an `Ok` is an unexplained stop.
        served = &mut admin_serving => {
            served??;
            Err("the admin service stopped".into())
        }
    }
}

/// The 3a transport path: submit once if asked, then report what arrives. No store, no apply.
/// It never returns `Ok`: a stream that ends is [`run::SubscriptionEnded`].
///
/// Every event below is INFO, and so is the default filter. This path's whole
/// output is one event per delivered message, and it printing nothing on an
/// unconfigured run is what settled the default level — see CLAUDE.md, "Logging
/// is `tracing`".
async fn report<S, M, E, O>(cfg: ParticipantConfig, domain: &altcanton_model::DomainId, mut stream: S,
    orderer: O) -> Result<(), BoxError>
where
    S: Stream<Item = Result<M, E>> + Unpin,
    M: Into<Delivery>,
    E: std::error::Error + Send + Sync + 'static,
    O: Orderer,
{
    if let Some(payload) = cfg.submit.clone() {
        let seq = orderer
            .submit(cfg.id.clone(), vec![Envelope::broadcast(payload.into_bytes())])
            .await?;
        tracing::info!(node = %cfg.id, seq, "submitted payload");
    }
    while let Some(item) = stream.next().await {
        let m = item?.into().message;
        // As in the apply loop: a stream stamping another domain is misconfigured.
        if m.domain != domain.as_str() {
            return Err(format!("the stream for domain {domain} delivered a message stamped with domain {:?}",
                m.domain).into());
        }
        // The 3a path has no store and no apply loop, so this event has no span to
        // sit in. `node` as a field is what carries the identity here.
        tracing::info!(
            node = %cfg.id,
            seq = m.sequence,
            sender = %m.sender,
            envelopes = m.envelopes.len(),
            bytes = m.envelopes.iter().map(|e| e.payload.len()).sum::<usize>(),
            "delivered"
        );
    }
    // As in the apply loop (issue #61): a clean end is how a reaped subscriber's
    // stream ends, so it is no orderly stop, and the process exits non-zero.
    tracing::error!(node = %cfg.id, %domain, "subscription ended");
    Err(Box::new(run::SubscriptionEnded { domain: domain.clone() }))
}
