//! Piece 6 demo: one party on three participants, confirming at 2 of 3, where one host
//! rejects and the transaction still commits.
//!
//! 1. Start the server and its databases: `just surreal`
//! 2. Pack the guest's source bundle, which the demo uploads (issue #444): `just demo-bundles demo_multihost`
//!    (`DEMO_BUNDLES` names another folder)
//! 3. Run this demo: `cargo run -p altcanton-participant --example demo_multihost`
//!    (or `just demo-multihost-up` for both steps at once, which also opens SurrealDB Explorer on
//!    each participant's database)
//!
//! dave is an external party, hosted by `p1`, `p2` and `p3`, each with a confirming permission,
//! at threshold 2 (H1). A local party at threshold 2 has no submitting host (H5), so dave submits
//! through his own wallet, which signs with his key, as an external party does in piece 5.
//!
//! **`p3` is configured without the contract's code**: it vets the build in the topology, as every
//! host of an informee must (code identity C5), but loads no guest component. It receives
//! dave's view like every host (piece 6 addresses every host), cannot re-interpret it, and rejects.
//! `p1` and `p2` approve, so the mediator settles dave at 2 approves out of 3 and the verdict
//! approves (H4). `p1` and `p2` write the contract. `p3`, outvoted, drops the view it could not
//! check and logs why: a failure to re-interpret blocks, and only a rejection at check 5 or 6 is
//! written over (H9).
//!
//! gRPC only, and in one process, as `demo_network` runs: the sequencer and its mediator, three
//! apply loops and one submission service talk over real gRPC on localhost.
//!
//! Override the connection with env vars: SURREAL_URL, SURREAL_NAMESPACE, STORE_PASSWORD. Each
//! participant signs in as its own database's user, `p1`, `p2` or `p3`.

use altcanton_contract::{create_args, Template as _};
use altcanton_model::topology::{Mapping, Op, Permission};
use altcanton_model::{ContractId, DomainId, PartyId, Topology};
use altcanton_participant::client;
use altcanton_participant::run;
use altcanton_participant::submission::SubmissionService;
use altcanton_participant::topology::{Topologies, LATEST};
use altcanton_proto::participant::submission_client::SubmissionClient;
use altcanton_proto::participant::submission_server::SubmissionServer;
use altcanton_proto::participant::{command::Kind, Arguments, Command, CreateCommand, Outcome,
    SubmitCommandsRequest};
use altcanton_proto::topology_proto::topology_admin_server::TopologyAdminServer;
use altcanton_proto::transaction as tx;
use altcanton_proto::{codec, SequencerServer};
use altcanton_store::StoreConfig;
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::topology::{describe as topology_line, order_remote};
use altcanton_sync::{SequencerHandle, SequencerService, SharedTopology, TopologyAdminService, TopologyKey};
use altcanton_validation::topology::SigningKey;
use altcanton_view::ParticipantStore;
use disclosure_lib::Private;
use solana_keypair::Keypair;
use solana_signer::Signer as _;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::Server;

type BoxError = Box<dyn std::error::Error + Send + Sync>;

const MEDIATOR: &str = "mediator";
/// The three hosts, each a participant with a database of its own name.
const HOSTS: [&str; 3] = ["p1", "p2", "p3"];
/// The host configured without the contract's code.
const DISSENTER: &str = "p3";

/// The sequencer and its mediator, starting from an empty topology, with the admin call beside
/// them. Returns the address and the topology key's public half.
async fn start_sequencer() -> Result<(String, altcanton_model::PublicKey), BoxError> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let handle = SequencerHandle::spawn(1024);
    let signer = Arc::new(Keypair::new());
    let key = altcanton_model::PublicKey::ed25519(signer.pubkey().to_bytes());
    let state = SharedTopology::new(Topology::genesis());
    let cfg = MediatorConfig {
        mediator: MEDIATOR.to_string(),
        parties: state.clone(),
        confirmation_timeout_ms: 30_000,
        deadline_backstop_ms: 30_000,
        topology_key: Some(TopologyKey { domain: DomainId::default_domain(), key: key.clone() }),
        domain: DomainId::default_domain(),
        signers: SigningKey::from_bytes(signer.secret_bytes()).into(),
        limits: altcanton_sync::MediatorLimits::default(),
    };
    // Subscribe, then spawn: delivery is live-only.
    let inbox = handle.subscribe(MEDIATOR.to_string()).await;
    tokio::spawn(altcanton_sync::mediator::run(handle.clone(), cfg, inbox));
    let svc = SequencerService::new(handle.clone());
    let admin = TopologyAdminService { orderer: handle, sender: "synchronizer".to_string(),
        signers: signer.into(), domain: DomainId::default_domain(), state };
    tokio::spawn(async move {
        Server::builder()
            .add_service(SequencerServer::new(svc))
            .add_service(TopologyAdminServer::new(admin))
            .serve_with_incoming(TcpListenerStream::new(listener))
            .await
            .unwrap();
    });
    Ok((format!("http://{addr}"), key))
}

/// The three members, dave's own key, and dave's hosting on all three at 2 of 3, each signed by the
/// topology key and co-signed by those whose consent it needs (K7, H7). Between the members and
/// dave, p1 and p2 upload the guest, which vets it, and p3's vetting is ordered directly (issue #444). Waits until every node
/// has folded the hosting, and returns dave's id.
async fn order_topology(url: &str, members: &BTreeMap<&str, Arc<Keypair>>, dave: &Keypair,
    nodes: &[&Topologies], admin_urls: &BTreeMap<&str, String>) -> Result<PartyId, BoxError>
{
    println!("topology: three members, each vetting the contract's build, then dave, an external\n\
              party, on all three at 2 of 3.");
    for (id, key) in members {
        let m = Mapping::Member { id: id.to_string(), key: Some(altcanton_model::PublicKey::ed25519(key.pubkey().to_bytes())) };
        let (seq, _) = order_remote(url, None, None, Op::Replace, &m, &[key.as_ref()]).await?;
        println!("  {} at sequence {seq}", topology_line(&m));
    }
    // Code identity C5: every host of an informee must vet the build a view runs, so all three
    // vet it, each with its own key. Issue #444: p1 and p2 start with no `--component` and take
    // the guest by upload, as `just packages upload <admin-url> <bundle-dir>` does, which vets it.
    // p3 vets it too and still lacks the code, which is the dissent this demo stages; a host that
    // never vetted it would make p1 and p2 reject as well. It has no code to upload, so its
    // vetting is ordered directly, as `just topology vet p3 <module> <bundle-dir>` does.
    let (bundle_dir, bundle) = altcanton_participant::packages::client::rebuild_for_demo("disclosure-guest")?;
    for (id, url) in admin_urls {
        // A node orders its vetting under its admission, so it uploads once it has folded its own membership.
        for node in nodes {
            while !node.read()[&DomainId::default_domain()].members(LATEST).contains_key(*id) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
        altcanton_participant::packages::client::upload_for_demo(id, url, &bundle_dir, &bundle, "", None).await?;
    }
    println!("{DISSENTER} has no code to upload, so its vetting is ordered directly:");
    for (id, key) in members.iter().filter(|(id, _)| !admin_urls.contains_key(*id)) {
        let v = Mapping::VettedPackage { participant: id.to_string(), module: Private::MODULE.to_string(),
            package: bundle.package, version: bundle.version.clone(), source: bundle.source };
        let (seq, _) = order_remote(url, None, None, Op::Replace, &v, &[key.as_ref()]).await?;
        println!("  {} at sequence {seq}", topology_line(&v));
    }
    for node in nodes {
        for id in members.keys() {
            while !node.read()[&DomainId::default_domain()].vets(id, Private::MODULE, &bundle.package, LATEST) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        }
    }
    let party = PartyId::with_fingerprint("dave", &altcanton_model::PublicKey::ed25519(dave.pubkey().to_bytes()));
    let key = Mapping::PartyKey { party: party.clone(), keys: altcanton_model::topology::PartyKeys::single(altcanton_model::PublicKey::ed25519(dave.pubkey().to_bytes())) };
    let (seq, _) = order_remote(url, None, None, Op::Replace, &key, &[dave]).await?;
    println!("  {} at sequence {seq}", topology_line(&key));
    // H7: a party's first hosting needs its owner and every host it names.
    let hosting = Mapping::Hosting { party: party.clone(), threshold: 2,
        hosts: HOSTS.iter().map(|h| (h.to_string(), Permission::Confirmation)).collect() };
    let mut consent: Vec<&dyn altcanton_sync::topology::CoSigner> = vec![dave];
    consent.extend(members.values().map(|k| k.as_ref() as &dyn altcanton_sync::topology::CoSigner));
    let (seq, _) = order_remote(url, None, None, Op::Replace, &hosting, &consent).await?;
    println!("  {} at sequence {seq}\n", topology_line(&hosting));
    for node in nodes {
        while node.hosts_of(&DomainId::default_domain(), &party, LATEST).is_none() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
    Ok(party)
}

/// Wait until `store` has applied through `target`.
async fn wait_for(store: &ParticipantStore, name: &str, target: i64) -> Result<(), BoxError> {
    for _ in 0..100 {
        if store.applied_seq(&DomainId::default_domain()).await? >= target {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err(format!("{name} stopped at seq {} instead of {target}; see the log for why",
        store.applied_seq(&DomainId::default_domain()).await?).into())
}

#[tokio::main]
async fn main() -> Result<(), BoxError> {
    // The same subscriber as the binaries; the story stays on stdout.
    // The full stream goes to `.demo/log/demo-multihost.log` (issue #363), at the repository
    // root whatever the working folder, and stderr carries WARN and above.
    let logging = altcanton_participant::logging::init(&altcanton_participant::logging::LogOptions::from_env()?,
        concat!(env!("CARGO_MANIFEST_DIR"), "/../../.demo/log/demo-multihost.log"))?;
    logging.report_drops("demo-multihost");

    let url = std::env::var("SURREAL_URL").unwrap_or_else(|_| "ws://127.0.0.1:8000".into());
    let namespace = std::env::var("SURREAL_NAMESPACE").unwrap_or_else(|_| "altcanton".into());
    let pass = std::env::var("STORE_PASSWORD").unwrap_or_else(|_| "password".into());
    let store_cfg = |db: &str| StoreConfig { url: url.clone(), namespace: namespace.clone(),
        database: db.to_string(), username: db.to_string(), password: pass.clone() };

    let (addr, topology_key) = start_sequencer().await?;
    println!("sequencer: {addr}");
    let members: BTreeMap<&str, Arc<Keypair>> = HOSTS.iter().map(|h| (*h, Arc::new(Keypair::new()))).collect();
    let signer = |id: &str| Arc::new(SigningKey::from_bytes(members[id].secret_bytes()));

    // One apply loop per host. Each subscribes before anything is ordered, since delivery is
    // live-only, and each folds the topology on its own stream.
    let mut stores = BTreeMap::new();
    let mut topologies = BTreeMap::new();
    let mut p1_parts = None;
    // Issue #444: no host starts with a component. p1 and p2 serve admin services, take the guest
    // by upload, and share its registry with their apply loop; p3 serves none and never gets it.
    let mut packages = BTreeMap::new();
    let mut admin_urls = BTreeMap::new();
    for host in HOSTS {
        let store = ParticipantStore::connect(host, &store_cfg(host)).await?;
        store.bootstrap().await?;
        println!("{host}'s store: {url}, database {namespace}/{host}");
        let mut sequencer = client::connect(addr.clone()).await?;
        let stream = run::subscribe(&mut sequencer, host).await?;
        let t = Topologies::from_genesis([(DomainId::default_domain(), Topology::genesis())]);
        let (outcomes, _) = tokio::sync::broadcast::channel(run::QUEUE);
        if host == "p1" {
            p1_parts = Some((sequencer.clone(), outcomes.subscribe(), store.inner.clone()));
        }
        // **The dissenter's configuration**: no guest component, so it cannot re-interpret
        // dave's view and rejects it.
        let loaded = altcanton_participant::packages::client::empty_registry();
        if host != DISSENTER {
            let party_admin = altcanton_participant::admin::PartyAdmin::new(host.to_string(),
                BTreeMap::from([(DomainId::default_domain(), (sequencer.clone(), signer(host)))]), t.clone());
            let package_admin = altcanton_participant::packages::PackageAdmin::new(party_admin.clone(),
                store.inner.clone(), loaded.clone());
            let admin_url = altcanton_participant::packages::serve_admin(party_admin, package_admin).await?;
            println!("{host}'s admin services: {admin_url}");
            admin_urls.insert(host, admin_url);
        }
        packages.insert(host, loaded.clone());
        tokio::spawn(run::apply_stream(vec![(DomainId::default_domain(), stream)],
            ParticipantStore::connect(host, &store_cfg(host)).await?, host.to_string(),
            run::default_route(MEDIATOR.to_string(), sequencer, topology_key.clone(), signer(host)),
            loaded, outcomes, altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT, t.clone()));
        stores.insert(host, store);
        topologies.insert(host, t);
    }
    println!();

    // dave's wallet key. The demo plays his wallet, and no participant is given it.
    let dave_key = Keypair::new();
    let nodes: Vec<&Topologies> = topologies.values().collect();
    let dave = order_topology(&addr, &members, &dave_key, &nodes, &admin_urls).await?;

    // dave submits through p1's submission service.
    let (orderer, outcomes, store) = p1_parts.expect("p1 is one of the hosts");
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let svc_addr = listener.local_addr()?;
    let svc = SubmissionService::new("p1".to_string(),
        altcanton_participant::submission::one_route(DomainId::default_domain(), MEDIATOR.to_string(),
            orderer, signer("p1")),
        store, packages["p1"].clone(), outcomes, topologies["p1"].clone());
    tokio::spawn(Server::builder().add_service(SubmissionServer::new(svc))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    let mut submitter = SubmissionClient::connect(format!("http://{svc_addr}")).await?;

    let create = create_args(
        &Private { owner: dave.0.as_str().into(), amount: altcanton_contract::Int::new(42) },
        |module, name, fields| Command { kind: Some(Kind::Create(CreateCommand {
            code_ref: Some(tx::CodeRef { module: module.into(), name: name.into() }),
            arguments: Some(Arguments { fields: codec::args_to_proto(&altcanton_model::FieldMap::from_guest(fields).expect("a guest type writes valid values")) }),
        })) });
    let request = SubmitCommandsRequest { disclosed_contracts: vec![], command_id: altcanton_participant::dedup::fresh_command_id(),
        domain: None, act_as: vec![dave.0.clone()], seed: vec![1; 32], commands: vec![create], user_id: String::new() };
    let dave_signing = SigningKey::from_bytes(dave_key.secret_bytes());
    let (_, resp) = altcanton_participant::wallet::submit(&mut submitter, request, &dave, &[&dave_signing]).await?;
    assert_eq!(resp.outcome, Outcome::Applied as i32, "dave's Private: {}", resp.reason);
    println!("seq {}: dave's wallet creates a Private contract through p1. dave confirms, so all", resp.sequence);
    println!("        three hosts receive the view. p3 is configured with no code for it, so it rejects;");
    println!("        two approves are dave's threshold, and the mediator approved at seq {}.",
        resp.verdict_sequence);
    println!("        Look for p3's `discarded a view` warning on stderr.\n");

    for (host, store) in &stores {
        wait_for(store, host, resp.verdict_sequence as i64).await?;
    }
    let ids: Vec<String> = {
        let mut r = stores["p1"].inner.db.query("SELECT VALUE contract_id FROM created").await?;
        r.take(0)?
    };
    let cid = ContractId(ids.into_iter().next().ok_or("p1 holds no contract")?);
    // What each store holds, read rather than assumed: the demo fails if the outcome differs.
    for (host, store) in &stores {
        let held = store.inner.resolve_contract(&cid).await?.is_some();
        if held == (*host == DISSENTER) {
            return Err(format!("{host} {} dave's contract, which this demo does not expect",
                if held { "holds" } else { "does not hold" }).into());
        }
        println!("{host}: {}", if held {
            "holds dave's contract, committed by the vote"
        } else {
            "outvoted, and holds nothing: it could not check the view, so it does not write it"
        });
    }
    println!("\n`just explorer p1`, `p2` or `p3` opens a store's graph. `just demo-stop` stops everything.");
    loop {
        tokio::time::sleep(Duration::from_secs(3600)).await;
    }
}
