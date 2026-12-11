//! #264, stage I-4 end to end: a client exercises and fetches through the `asset` interface,
//! naming no template, and reads contracts by interface with their views, through one
//! participant's gRPC services on an in-process synchronizer. `acme`, `alice` and `bob` are all
//! hosted on `node`. Needs the `surreal` program and the WASM fixtures; run with
//! `-- --test-threads=1`.

use altcanton_chain::Delivery;
use altcanton_contract::{Int, Interface};
use altcanton_model::{DomainId, Topology};
use altcanton_participant::client;
use altcanton_participant::interface_views::ServedViews;
use altcanton_participant::ledger_api::LedgerApi;
use altcanton_participant::ledger_client::{self as lc, interface_for};
use altcanton_participant::run::{self, Route};
use altcanton_participant::submission::{SubmissionService, SubmitRoute};
use altcanton_participant::topology::Topologies;
use altcanton_proto::ledger::{self as pb, event::Event, state_service_client::StateServiceClient,
    state_service_server::StateServiceServer, update_service_client::UpdateServiceClient,
    update_service_server::UpdateServiceServer};
use altcanton_proto::participant::submission_client::SubmissionClient;
use altcanton_proto::participant::submission_server::SubmissionServer;
use altcanton_proto::participant::{Command, Outcome, SubmitAndWaitForTransactionRequest, SubmitCommandsRequest};
use altcanton_proto::transaction as tx;
use altcanton_proto::SequencerServer;
use altcanton_store::testing::TestServer;
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::{SequencerHandle, SequencerService};
use altcanton_view::ParticipantStore;
use asset_lib::{Asset, AssetView, Describe, Give};
use std::collections::BTreeMap;
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tokio_stream::StreamExt;
use tonic::transport::{Channel, Server};
use token_lib::Token;

const MAP: &str = "acme=node,alice=node,bob=node";
const NODE: &str = "node";

fn fixture(m: &str) -> (String, std::path::PathBuf) {
    (m.to_string(), altcanton_execution::testing::fixture_path(m).into())
}

struct Node {
    submit: SubmissionClient<Channel>,
    state: StateServiceClient<Channel>,
    updates: UpdateServiceClient<Channel>,
}

/// One node on one domain `a`, every fixture vetted, serving interface filters and views.
async fn start() -> (TestServer, Node) {
    let server = TestServer::start().await;
    let map = altcanton_execution::testing::vet_fixtures(altcanton_validation::testing::keyed(Topology::parse(MAP).unwrap()));
    let domain = DomainId::new("a").unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let seq_addr = format!("http://{}", listener.local_addr().unwrap());
    let handle = SequencerHandle::spawn_on(domain.clone(), "med", 1024);
    let cfg = MediatorConfig {
        mediator: "med".into(), parties: map.clone().into(), confirmation_timeout_ms: 30_000,
        deadline_backstop_ms: 30_000, topology_key: None, domain: domain.clone(),
        signers: altcanton_validation::testing::topology_key().into(),
        limits: altcanton_sync::MediatorLimits::default(),
    };
    let inbox = handle.subscribe("med".to_string()).await;
    tokio::spawn(altcanton_sync::mediator::run(handle.clone(), cfg, inbox));
    tokio::spawn(Server::builder().add_service(SequencerServer::new(SequencerService::new(handle)))
        .serve_with_incoming(TcpListenerStream::new(listener)));

    let uri = server.database(NODE).await;
    let store = ParticipantStore::connect(NODE, &uri).await.unwrap();
    store.bootstrap().await.unwrap();
    let reader = || ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let (api_store, svc_store) = (reader(), reader());
    let mut c = client::connect(seq_addr).await.unwrap();
    let stream = run::subscribe(&mut c, NODE).await.unwrap().map(|i| i.map(Delivery::from));
    let routes = BTreeMap::from([(domain.clone(), Route { mediator: "med".into(), orderer: c.clone(),
        topology_key: altcanton_validation::testing::topology_public(),
        signer: altcanton_validation::testing::signer(NODE) })]);
    let submit_routes = BTreeMap::from([(domain.clone(), SubmitRoute { orderer: c, mediator: "med".into(),
        signer: altcanton_validation::testing::signer(NODE) })]);
    let topologies = Topologies::from_genesis([(domain.clone(), map)]);
    let components = vec![fixture("asset"), fixture("token"), fixture("iou"), fixture("counter")];
    // One registry for the node, as the binary shares it (#315 R10).
    let packages: altcanton_execution::host::Packages = components.into();
    let views = Arc::new(ServedViews::new(packages.clone(), NODE, Some(topologies.clone())));
    let (outcomes, _) = tokio::sync::broadcast::channel(run::QUEUE);
    let api = Arc::new(LedgerApi::new(api_store, outcomes.subscribe()).with_views(views.clone()));
    let svc = SubmissionService::new(NODE.to_string(), submit_routes, svc_store.inner.clone(),
        packages.clone(), outcomes.subscribe(), topologies.clone()).with_views(views);
    tokio::spawn(run::apply_stream(vec![(domain, stream)], store, NODE.to_string(), routes, packages, outcomes,
        altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT, topologies));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(Server::builder().add_service(SubmissionServer::new(svc))
        .add_service(StateServiceServer::from_arc(api.clone()))
        .add_service(UpdateServiceServer::from_arc(api))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    let channel = Channel::from_shared(addr).unwrap().connect().await.unwrap();
    (server, Node { submit: SubmissionClient::new(channel.clone()), state: StateServiceClient::new(channel.clone()),
        updates: UpdateServiceClient::new(channel) })
}

/// Submits `command` as `act_as` and waits for its transaction under `format`.
async fn submit(n: &mut Node, act_as: &[&str], seed: u8, command: Command, format: Option<pb::TransactionFormat>)
    -> pb::Transaction
{
    let r = n.submit.submit_and_wait_for_transaction(SubmitAndWaitForTransactionRequest {
        commands: Some(SubmitCommandsRequest { disclosed_contracts: vec![],
            command_id: altcanton_participant::dedup::fresh_command_id(), domain: None,
            act_as: act_as.iter().map(|p| p.to_string()).collect(), seed: vec![seed; 32],
            commands: vec![command], user_id: String::new() }),
        transaction_format: format,
    }).await.unwrap().into_inner();
    let result = r.result.expect("a result");
    assert_eq!(Outcome::try_from(result.outcome).unwrap(), Outcome::Applied, "{}", result.reason);
    r.transaction.expect("the applied transaction")
}

fn create(module: &str, name: &str, fields: Vec<(&str, altcanton_model::Value)>) -> Command {
    use altcanton_proto::participant::{command::Kind, Arguments, CreateCommand};
    Command { kind: Some(Kind::Create(CreateCommand {
        code_ref: Some(tx::CodeRef { module: module.into(), name: name.into() }),
        arguments: Some(Arguments { fields: fields.into_iter().map(|(k, v)| tx::FieldEntry {
            key: k.into(), value: Some(altcanton_proto::codec::value_to_proto(&v)) }).collect() }) })) }
}

fn party(p: &str) -> altcanton_model::Value { altcanton_model::Value::Party(p.into()) }

fn asset_ref() -> tx::CodeRef { tx::CodeRef { module: "asset".into(), name: "Asset".into() } }

/// One party's format with one interface filter.
fn by_interface(p: &str, interface: tx::CodeRef, include_interface_view: bool) -> pb::EventFormat {
    pb::EventFormat { filters_by_party: [(p.to_string(), pb::Filters { cumulative: vec![pb::CumulativeFilter {
        identifier_filter: Some(pb::cumulative_filter::IdentifierFilter::InterfaceFilter(pb::InterfaceFilter {
            interface_id: Some(interface), include_interface_view, include_created_event_blob: false })) }] })].into(),
        filters_for_any_party: None, verbose: false }
}

async fn acs(n: &mut Node, format: pb::EventFormat) -> Result<Vec<pb::CreatedEvent>, tonic::Status> {
    let at = n.state.get_ledger_end(pb::GetLedgerEndRequest {}).await.unwrap().into_inner().offset;
    let mut s = n.state.get_active_contracts(pb::GetActiveContractsRequest { active_at_offset: at,
        event_format: Some(format), include_incomplete_reassignments: false }).await?.into_inner();
    let mut out = Vec::new();
    while let Some(m) = s.next().await {
        let pb::get_active_contracts_response::ContractEntry::ActiveContract(c) = m?.contract_entry.unwrap();
        out.push(c.created_event.unwrap());
    }
    Ok(out)
}

/// A token acme issues to alice, an IOU alice signs, and a counter that implements nothing.
async fn seed(n: &mut Node) -> (altcanton_contract::ContractId<Token>, String) {
    let t = submit(n, &["acme"], 1, lc::create_command(&Token { issuer: "acme".into(), owner: "alice".into(),
        amount: Int::new(7) }), None).await;
    let token = lc::created::<Token>(&t).unwrap()[0].0.clone();
    let t = submit(n, &["alice"], 2, create("iou", "Iou", vec![("owner", party("alice")),
        ("amount", altcanton_model::Value::Int64(5))]), None).await;
    let Some(Event::Created(iou)) = &t.events[0].event else { panic!("expected the IOU's create") };
    submit(n, &["alice"], 3, create("counter", "Counter", vec![("owner", party("alice")),
        ("count", altcanton_model::Value::Int64(0))]), None).await;
    (token, iou.contract_id.clone())
}

/// The acceptance criterion "the read API filters by interface and serves interface views": the
/// filter matches the token and the IOU, of two templates, and not the counter; each carries the
/// `Asset` view, computed by its creation build, which the event names.
#[tokio::test(flavor = "multi_thread")]
async fn the_active_contracts_filter_by_interface_and_carry_their_views() {
    let (_s, mut n) = start().await;
    let (token, iou) = seed(&mut n).await;
    let found = acs(&mut n, interface_for::<dyn Asset>(["alice"])).await.unwrap();
    let mut ids: Vec<&str> = found.iter().map(|c| c.contract_id.as_str()).collect();
    ids.sort();
    let mut want = vec![token.as_str(), iou.as_str()];
    want.sort();
    assert_eq!(ids, want, "the counter implements no Asset");
    for c in &found {
        let (_, view) = lc::interface_view::<dyn Asset>(c).unwrap();
        let expected = if c.contract_id == token.as_str() { (7, "token") } else { (5, "iou") };
        assert_eq!(view, AssetView { owner: "alice".into(), amount: Int::new(expected.0) });
        let [v] = c.interface_views.as_slice() else { panic!("one view per asked interface: {:?}", c.interface_views) };
        assert_eq!(v.implementation_package, altcanton_execution::testing::fixture_package(expected.1).0.to_vec(),
            "the creation build computed it, since no newer build is loaded");
    }
}

/// A filter that does not ask for the view matches the same contracts and carries none; a
/// template filter carries none either.
#[tokio::test(flavor = "multi_thread")]
async fn a_view_comes_only_when_its_filter_asks() {
    let (_s, mut n) = start().await;
    seed(&mut n).await;
    let found = acs(&mut n, by_interface("alice", asset_ref(), false)).await.unwrap();
    assert_eq!(found.len(), 2);
    assert!(found.iter().all(|c| c.interface_views.is_empty()), "{found:?}");
    let found = acs(&mut n, lc::template_for::<Token>(["alice"])).await.unwrap();
    assert_eq!(found.len(), 1);
    assert!(found[0].interface_views.is_empty());
}

/// Canton refuses a filter naming an interface no known package defines.
#[tokio::test(flavor = "multi_thread")]
async fn a_filter_naming_an_unknown_interface_is_refused() {
    let (_s, mut n) = start().await;
    for bad in [tx::CodeRef { module: "asset".into(), name: "Nothing".into() },
        tx::CodeRef { module: "token".into(), name: "Token".into() }]
    {
        let err = acs(&mut n, by_interface("alice", bad.clone(), true)).await.unwrap_err();
        assert_eq!(err.code(), tonic::Code::NotFound, "{bad:?}: {err:?}");
    }
}

/// The acceptance criterion "a client exercises and fetches a contract through the interface
/// without naming its template": `Give` on the IOU, by interface, through the gRPC client; the
/// exercise reads back with its interface, and the archive carries the interface the filter
/// asked a view of, as Canton's `implemented_interfaces`.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_exercises_and_fetches_through_the_interface() {
    let (_s, mut n) = start().await;
    let (token, iou) = seed(&mut n).await;
    let iou: altcanton_contract::ContractId<dyn Asset> = altcanton_contract::ContractId::new(iou);
    let effects = || pb::TransactionFormat { event_format: Some(by_interface("alice", asset_ref(), true)),
        transaction_shape: pb::TransactionShape::LedgerEffects as i32 };
    let t = submit(&mut n, &["alice", "bob"], 4, lc::interface_exercise_command(&iou, &Give { to: "bob".into() }),
        Some(effects())).await;
    let exercised: Vec<&pb::ExercisedEvent> = t.events.iter()
        .filter_map(|e| match &e.event { Some(Event::Exercised(x)) => Some(x), _ => None }).collect();
    let [give] = exercised.as_slice() else { panic!("one exercise: {:?}", t.events) };
    assert_eq!((give.choice.as_str(), give.interface_id.as_ref()), ("Give", Some(&asset_ref())));
    assert_eq!(give.template_id.as_ref().map(|t| t.name.as_str()), Some("Iou"));
    assert_eq!(give.implemented_interfaces, vec![asset_ref()], "a consuming exercise names the matched interface");
    // The IOU `give_to` created is an asset too, and its created event in this transaction,
    // which the submission waited for, carries its view.
    let created: Vec<&pb::CreatedEvent> = t.events.iter()
        .filter_map(|e| match &e.event { Some(Event::Created(c)) => Some(c), _ => None }).collect();
    let [new_iou] = created.as_slice() else { panic!("one create: {:?}", t.events) };
    assert_eq!(lc::interface_view::<dyn Asset>(new_iou).unwrap().1, AssetView { owner: "bob".into(), amount: Int::new(5) });

    // A nonconsuming interface choice names its interface, and no implemented interface,
    // which Canton gives a consuming exercise only.
    let token_iface: altcanton_contract::ContractId<dyn Asset> = altcanton_contract::ContractId::new(token.as_str().to_string());
    let td = submit(&mut n, &["alice"], 6, lc::interface_exercise_command(&token_iface, &Describe), Some(effects())).await;
    let described: Vec<&pb::ExercisedEvent> = td.events.iter()
        .filter_map(|e| match &e.event { Some(Event::Exercised(x)) => Some(x), _ => None }).collect();
    let [d] = described.as_slice() else { panic!("one exercise: {:?}", td.events) };
    assert_eq!((d.consuming, d.interface_id.as_ref(), d.implemented_interfaces.len()), (false, Some(&asset_ref()), 0));

    // The same transaction under ACS_DELTA: the archive names the interface too.
    let offset = t.offset;
    let mut s = n.updates.get_updates(pb::GetUpdatesRequest { begin_exclusive: offset - 1, end_inclusive: Some(offset),
        update_format: Some(pb::UpdateFormat { include_transactions: Some(pb::TransactionFormat {
            event_format: Some(by_interface("alice", asset_ref(), true)),
            transaction_shape: pb::TransactionShape::AcsDelta as i32 }), include_reassignments: None }) })
        .await.unwrap().into_inner();
    let Some(pb::get_updates_response::Update::Transaction(delta)) = s.next().await.unwrap().unwrap().update else {
        panic!("expected a transaction") };
    let archived: Vec<&pb::ArchivedEvent> = delta.events.iter()
        .filter_map(|e| match &e.event { Some(Event::Archived(a)) => Some(a), _ => None }).collect();
    let [a] = archived.as_slice() else { panic!("one archive: {:?}", delta.events) };
    assert_eq!((a.contract_id.as_str(), a.implemented_interfaces.as_slice()), (iou.as_str(), &[asset_ref()][..]));
    // bob's new IOU, created by the interface's `give_to`, is an asset bob sees with its view.
    let bobs = acs(&mut n, interface_for::<dyn Asset>(["bob"])).await.unwrap();
    let views: Vec<AssetView> = bobs.iter().map(|c| lc::interface_view::<dyn Asset>(c).unwrap().1).collect();
    assert!(views.contains(&AssetView { owner: "bob".into(), amount: Int::new(5) }), "{views:?}");

    // A fetch through the interface, by a client that names no template, runs; the same fetch
    // of the counter, which implements no Asset, is refused, so the interface reached the host.
    submit(&mut n, &["alice"], 5, lc::interface_fetch_command(&token_iface), None).await;
    let counter = acs(&mut n, lc::wildcard_for(["alice"])).await.unwrap().into_iter()
        .find(|c| c.template_id.as_ref().is_some_and(|t| t.name == "Counter")).expect("the counter");
    let counter: altcanton_contract::ContractId<dyn Asset> = altcanton_contract::ContractId::new(counter.contract_id);
    let err = refused(&mut n, &["alice"], 7, lc::interface_fetch_command(&counter)).await;
    assert!(err.contains("does not implement interface asset:Asset"), "{err}");
}

/// What a refused submission says: the gRPC error's message, or the outcome's reason.
async fn refused(n: &mut Node, act_as: &[&str], seed: u8, command: Command) -> String {
    let r = n.submit.submit_commands(SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: altcanton_participant::dedup::fresh_command_id(), domain: None,
        act_as: act_as.iter().map(|p| p.to_string()).collect(), seed: vec![seed; 32],
        commands: vec![command], user_id: String::new() }).await;
    match r {
        Err(s) => s.message().to_string(),
        Ok(r) => {
            let r = r.into_inner();
            assert_ne!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "the command applied");
            r.reason
        }
    }
}

/// A command that names a template and an interface could be read two ways: refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_command_naming_a_template_and_an_interface_is_refused() {
    let (_s, mut n) = start().await;
    let (token, _) = seed(&mut n).await;
    let iface: altcanton_contract::ContractId<dyn Asset> = altcanton_contract::ContractId::new(token.as_str().to_string());
    let mut cmd = lc::interface_exercise_command(&iface, &Describe);
    let Some(altcanton_proto::participant::command::Kind::Exercise(x)) = &mut cmd.kind else { unreachable!() };
    x.code_ref = Some(tx::CodeRef { module: "token".into(), name: "Token".into() });
    let err = refused(&mut n, &["alice"], 8, cmd).await;
    assert!(err.contains("name one"), "{err}");
}

/// An interface filter's own flags: its blob, and a view asked for by any party.
#[tokio::test(flavor = "multi_thread")]
async fn an_interface_filter_asks_for_blobs_and_serves_any_party() {
    let (_s, mut n) = start().await;
    let (token, _) = seed(&mut n).await;
    let found = acs(&mut n, lc::with_blobs(interface_for::<dyn Asset>(["alice"]))).await.unwrap();
    assert_eq!(found.len(), 2);
    for c in &found {
        assert_eq!(lc::blob_contract(c).unwrap().contract_id.0, c.contract_id, "the blob is the contract's own");
    }
    let mut any = interface_for::<dyn Asset>(["alice"]);
    any.filters_for_any_party = any.filters_by_party.remove("alice");
    let found = acs(&mut n, any).await.unwrap();
    let t = found.iter().find(|c| c.contract_id == token.as_str()).expect("the token");
    assert_eq!(lc::interface_view::<dyn Asset>(t).unwrap().1, AssetView { owner: "alice".into(), amount: Int::new(7) });
}

/// The design's Q8 through the participant's own vettings: a token created under 1.0.0 is viewed
/// under 1.0.0 while only it is vetted, and under 1.1.0 once that is vetted too; on a domain the
/// participant has no topology for, nothing is vetted.
#[tokio::test]
async fn the_build_a_view_runs_in_follows_the_participants_vettings() {
    use altcanton_execution::testing::{fixture_package, fixture_source};
    let base = altcanton_execution::testing::vet_fixtures(altcanton_validation::testing::keyed(Topology::parse(MAP).unwrap()));
    let newer = base.clone().with_vetting(NODE, "token", fixture_package("token_1_1"),
        altcanton_model::schema::Version::parse("1.1.0").unwrap(), fixture_source("token_1_1"));
    let (a, b) = (DomainId::new("a").unwrap(), DomainId::new("b").unwrap());
    let components = vec![fixture("asset"), fixture("token"),
        ("token".to_string(), altcanton_execution::testing::fixture_path("token_1_1").into())];
    let event = altcanton_view::reads::CreatedEvent {
        offset: 1, node_id: 0, contract_id: altcanton_model::ContractId("t".into()),
        package: fixture_package("token"), template: altcanton_model::CodeRef::new("token", "Token"),
        create_arguments: altcanton_model::fm!{"issuer" => party("acme"), "owner" => party("alice"), "amount" => 7i64},
        witness_parties: vec![], signatories: vec![], observers: vec![], created_at: 0,
        salt: altcanton_model::Salt([0; 32]), include_blob: false, interface_views: vec![] };
    let asset = altcanton_model::CodeRef::new("asset", "Asset");
    for (topology, domain, want) in [(base.clone(), &a, "token"), (newer.clone(), &a, "token_1_1"), (newer, &b, "token")] {
        let views = ServedViews::new(components.clone().into(), NODE, Some(Topologies::from_genesis([(a.clone(), topology)])));
        let v = views.view(&event, domain, &asset).await;
        assert_eq!(v.view_status.as_ref().map(|s| s.code), Some(0), "{v:?}");
        assert_eq!(v.implementation_package, fixture_package(want).0.to_vec(), "{domain}: expected {want}");
    }
}

/// The interface the typed helpers name is the trait's own module and name.
#[test]
fn the_helpers_name_the_interface() {
    assert_eq!((<dyn Asset as Interface>::MODULE, <dyn Asset as Interface>::NAME), ("asset", "Asset"));
    let f = interface_for::<dyn Asset>(["alice"]);
    let Some(pb::cumulative_filter::IdentifierFilter::InterfaceFilter(i)) =
        &f.filters_by_party["alice"].cumulative[0].identifier_filter else { panic!("{f:?}") };
    assert_eq!((i.interface_id.as_ref(), i.include_interface_view), (Some(&asset_ref()), true));
}
