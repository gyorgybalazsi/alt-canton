//! Issue #315, stage P3: a participant takes packages while it runs (the runtime party allocation
//! design, R9 to R12). p1 and p2 each run an apply loop on one in-process sequencer; p1's package
//! admin stores, loads and vets, and its submission service shares the registry it extends.
//!
//! Needs the `surreal` program, for each participant's store. Run with `-- --test-threads=1`, as
//! the rest of this crate.

use altcanton_chain::Delivery;
use altcanton_execution::host::Packages;
use altcanton_execution::testing::{fixture_package, fixture_path, fixture_source};
use altcanton_model::topology::MappingKey;
use altcanton_model::{DomainId, PackageId, Topology};
use altcanton_participant::admin::{AdminError, PartyAdmin};
use altcanton_participant::packages::{load_at_start, PackageAdmin};
use altcanton_participant::run;
use altcanton_participant::submission::{SubmissionService, SubmitRoute};
use altcanton_participant::topology::{Topologies, LATEST};
use altcanton_proto::admin::package_management_service_client::PackageManagementServiceClient;
use altcanton_proto::admin::package_management_service_server::PackageManagementServiceServer;
use altcanton_proto::admin::{upload_package_request::VettingChange, vetted_packages_change, ListKnownPackagesRequest,
    RemovePackageRequest, UpdateVettedPackagesRequest, UploadPackageRequest, ValidatePackageRequest, VettedPackagesChange, VettedPackagesRef};
use altcanton_store::testing::TestServer;
use altcanton_store::SurrealStore;
use altcanton_sync::SequencerHandle;
use altcanton_validation::testing::{keyed, signer, topology_public};
use altcanton_view::ParticipantStore;
use futures_util::StreamExt;
use std::collections::BTreeMap;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_stream::wrappers::{ReceiverStream, TcpListenerStream};
use tonic::Code;

fn dom() -> DomainId { DomainId::default_domain() }

fn genesis() -> Topology { keyed(Topology::parse("alice=p1,bob=p2").unwrap()) }

fn bytes(fixture: &str) -> Vec<u8> { std::fs::read(fixture_path(fixture)).unwrap() }

fn hostile(name: &str) -> Vec<u8> {
    std::fs::read(format!("{}/../altcanton-execution/tests/fixtures/hostile/{name}.wasm", env!("CARGO_MANIFEST_DIR")))
        .unwrap()
}

/// One participant: its store, and an apply loop on `handle` over [`genesis`] that runs `packages`.
async fn node(server: &TestServer, handle: &SequencerHandle, id: &str, packages: Packages)
    -> (Topologies, SurrealStore)
{
    let (topologies, store, _) = node_reporting(server, handle, id, packages).await;
    (topologies, store)
}

/// [`node`], and a receiver of what its apply loop reports, for a submission service.
async fn node_reporting(server: &TestServer, handle: &SequencerHandle, id: &str, packages: Packages)
    -> (Topologies, SurrealStore, tokio::sync::broadcast::Receiver<run::ReportedOutcome>)
{
    let uri = server.database(id).await;
    let store = ParticipantStore::connect(id, &uri).await.unwrap();
    store.bootstrap().await.unwrap();
    let inner = store.inner.clone();
    let inbox = handle.subscribe(id.to_string()).await;
    let stream = Box::pin(ReceiverStream::new(inbox).map(|m| Ok::<Delivery, tonic::Status>(Delivery::from(m))));
    let topologies = Topologies::from_genesis([(dom(), genesis())]);
    let routes = run::default_route("mediator".into(), handle.clone(), topology_public(), signer(id));
    let (outcomes, received) = tokio::sync::broadcast::channel(run::QUEUE);
    tokio::spawn(run::apply_stream(vec![(dom(), stream)], store, id.to_string(), routes, packages, outcomes,
        Duration::from_secs(30), topologies.clone()));
    (topologies, inner, received)
}

fn admin(id: &str, handle: &SequencerHandle, topologies: &Topologies, store: &SurrealStore, packages: &Packages)
    -> PackageAdmin
{
    let parties = PartyAdmin::new(id.to_string(), BTreeMap::from([(dom(), (handle.clone(), signer(id)))]),
        topologies.clone());
    PackageAdmin::new(parties, store.clone(), packages.clone())
}

async fn serve(admin: PackageAdmin) -> PackageManagementServiceClient<tonic::transport::Channel> {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(tonic::transport::Server::builder().add_service(PackageManagementServiceServer::new(admin))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    PackageManagementServiceClient::connect(format!("http://{addr}")).await.unwrap()
}

async fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    for _ in 0..600 {
        if done() { return; }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("timed out waiting until {what}");
}

fn vets(t: &Topologies, node: &str, package: PackageId) -> bool {
    t.read()[&dom()].vets(node, "counter", &package, LATEST)
}

fn upload(fixture: &str, vetting: VettingChange) -> UploadPackageRequest {
    UploadPackageRequest { component: bytes(fixture), vetting_change: vetting as i32, domain: String::new(),
        source: fixture_source(fixture).0.to_vec() }
}

/// R9 to R12 over gRPC: p1 starts with no package, takes `counter`, stores it, loads it into the
/// registry its apply loop runs, and vets it; p2 sees the vetting from its own stream, and the
/// list says what p1 holds. A second upload stores nothing and orders nothing.
#[tokio::test(flavor = "multi_thread")]
async fn an_uploaded_package_is_stored_loaded_and_vetted() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let packages = Packages::from(vec![]);
    let (p1, store) = node(&server, &handle, "p1", packages.clone()).await;
    let (p2, _) = node(&server, &handle, "p2", Packages::from(vec![])).await;
    let mut client = serve(admin("p1", &handle, &p1, &store, &packages)).await;
    let counter = fixture_package("counter");

    let answer = client.upload_package(upload("counter", VettingChange::Unspecified)).await.unwrap().into_inner();
    assert!(answer.stored);
    assert!(answer.vetting_sequence.is_some(), "an upload vets by default (R11, Canton's default)");
    let details = answer.package_details.unwrap();
    assert_eq!((details.package_id.as_str(), details.name.as_str()), (counter.to_hex().as_str(), "counter"));
    assert_eq!(details.vetted_on, vec!["default".to_string()]);
    assert!(packages.current().component(&counter).is_some(), "loaded into the shared registry");
    assert!(vets(&p1, "p1", counter), "p1 folded its vetting when the call answered");
    wait_until("p2 folds p1's vetting", || vets(&p2, "p1", counter)).await;

    let listed = client.list_known_packages(ListKnownPackagesRequest {}).await.unwrap().into_inner().package_details;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].package_id, counter.to_hex());
    assert_eq!(listed[0].package_size, bytes("counter").len() as u64);
    assert_eq!(listed[0].source, fixture_source("counter").0.to_vec());
    assert_eq!(listed[0].vetted_on, vec!["default".to_string()]);

    let again = client.upload_package(upload("counter", VettingChange::Unspecified)).await.unwrap().into_inner();
    assert!(!again.stored, "a package already known is not stored again");
    assert_eq!(again.vetting_sequence, None, "and a vetting already held is not ordered again");
    assert_eq!(p1.read()[&dom()].last_serial(&MappingKey::VettedPackage("p1".into(), counter)), Some(1));
}

/// R11: `DONT_VET` stores and loads and orders nothing; `UpdateVettedPackages` then vets, unvets,
/// and answers a change the state already holds with no sequence.
#[tokio::test(flavor = "multi_thread")]
async fn a_package_is_vetted_and_unvetted_on_request() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let packages = Packages::from(vec![]);
    let (p1, store) = node(&server, &handle, "p1", packages.clone()).await;
    let mut client = serve(admin("p1", &handle, &p1, &store, &packages)).await;
    let counter = fixture_package("counter");

    let answer = client.upload_package(upload("counter", VettingChange::DontVetAnyPackages)).await.unwrap().into_inner();
    assert!(answer.stored);
    assert_eq!(answer.vetting_sequence, None);
    assert!(answer.package_details.unwrap().vetted_on.is_empty());
    assert!(packages.current().component(&counter).is_some());
    assert!(!vets(&p1, "p1", counter));

    let change = |vet: bool| {
        let packages = vec![VettedPackagesRef { package_id: counter.to_hex() }];
        UpdateVettedPackagesRequest { domain: String::new(), changes: vec![VettedPackagesChange { operation: Some(
            if vet { vetted_packages_change::Operation::Vet(vetted_packages_change::Vet { packages }) }
            else { vetted_packages_change::Operation::Unvet(vetted_packages_change::Unvet { packages }) }) }] }
    };
    for (vet, ordered) in [(true, true), (true, false), (false, true), (false, false)] {
        let results = client.update_vetted_packages(change(vet)).await.unwrap().into_inner().results;
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].vetted, vet);
        assert_eq!(results[0].sequence.is_some(), ordered, "vet {vet}: ordered {ordered}");
        assert_eq!(vets(&p1, "p1", counter), vet);
    }

    client.update_vetted_packages(change(true)).await.unwrap();
    let known = client.upload_package(upload("counter", VettingChange::DontVetAnyPackages)).await.unwrap().into_inner();
    assert_eq!(known.package_details.unwrap().vetted_on, vec!["default".to_string()],
        "the answer reads the vetting from the topology, not from the request");
    let empty = UpdateVettedPackagesRequest { domain: String::new(), changes: vec![] };
    assert_eq!(client.update_vetted_packages(empty).await.unwrap_err().code(), Code::InvalidArgument);

    let unknown = UpdateVettedPackagesRequest { domain: String::new(), changes: vec![VettedPackagesChange {
        operation: Some(vetted_packages_change::Operation::Vet(vetted_packages_change::Vet {
            packages: vec![VettedPackagesRef { package_id: fixture_package("token").to_hex() }] })) }] };
    assert_eq!(client.update_vetted_packages(unknown).await.unwrap_err().code(), Code::InvalidArgument);
}

/// R9: a component the registry refuses is neither stored nor loaded, and `ValidatePackage` runs
/// the same checks and keeps nothing. A source that is not 32 bytes, or is all zeros, is refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_refused_component_leaves_nothing_behind() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let packages = Packages::from(vec![]);
    let (p1, store) = node(&server, &handle, "p1", packages.clone()).await;
    let mut client = serve(admin("p1", &handle, &p1, &store, &packages)).await;

    for (name, why) in [("std_counter", "imports"), ("counter_without_schema", "contract component")] {
        let e = client.upload_package(UploadPackageRequest { component: hostile(name), source: vec![1; 32],
            ..UploadPackageRequest::default() }).await.unwrap_err();
        assert_eq!(e.code(), Code::InvalidArgument, "{name}: {e:?}");
        assert!(e.message().contains(why), "{name}: {}", e.message());
        let e = client.validate_package(ValidatePackageRequest { component: hostile(name), ..Default::default() })
            .await.unwrap_err();
        assert_eq!(e.code(), Code::InvalidArgument, "{name}: {e:?}");
    }
    for source in [vec![], vec![1; 31], vec![0; 32]] {
        let e = client.upload_package(UploadPackageRequest { component: bytes("counter"), source,
            ..UploadPackageRequest::default() }).await.unwrap_err();
        assert_eq!(e.code(), Code::InvalidArgument, "{e:?}");
    }
    let e = client.upload_package(UploadPackageRequest { component: bytes("counter"), domain: "elsewhere".into(),
        source: fixture_source("counter").0.to_vec(), ..UploadPackageRequest::default() }).await.unwrap_err();
    assert_eq!(e.code(), Code::InvalidArgument, "a domain this node is not on fails before anything is stored: {e:?}");
    let valid = client.validate_package(ValidatePackageRequest { component: bytes("token"), ..Default::default() })
        .await.unwrap().into_inner();
    assert_eq!((valid.package_id, valid.name.as_str()), (fixture_package("token").to_hex(), "token"));

    assert!(client.list_known_packages(ListKnownPackagesRequest {}).await.unwrap().into_inner().package_details.is_empty());
    assert!(packages.current().component(&fixture_package("counter")).is_none());
    assert!(packages.current().component(&fixture_package("token")).is_none(), "validation loads nothing");
}

/// R10: a restart loads every uploaded package from the store, with no `--component` for it. A
/// `--component` file is imported into the table with no source; the same file on the next start
/// is a no-op, and under another module name it is refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_restart_keeps_uploaded_packages_and_imports_component_files() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let packages = Packages::from(vec![]);
    let (p1, store) = node(&server, &handle, "p1", packages.clone()).await;
    let package_admin = admin("p1", &handle, &p1, &store, &packages);
    package_admin.upload(bytes("token"), &fixture_source("token").0, false, "").await.unwrap();

    let counter_file = vec![("counter".to_string(), std::path::PathBuf::from(fixture_path("counter")))];
    let restarted = load_at_start("p1", &store, &counter_file).await.unwrap();
    let registry = restarted.current();
    assert!(registry.component(&fixture_package("token")).is_some(), "the uploaded package comes back");
    assert!(registry.component(&fixture_package("counter")).is_some(), "the --component file is loaded");
    let stored = altcanton_view::packages::list(&store).await.unwrap();
    assert_eq!(stored.iter().map(|p| (p.module.as_str(), p.source.is_some())).collect::<Vec<_>>(),
        vec![("token", true), ("counter", false)], "in the order they became known");

    let again = load_at_start("p1", &store, &counter_file).await.unwrap();
    assert!(again.current().component(&fixture_package("counter")).is_some());
    assert_eq!(altcanton_view::packages::list(&store).await.unwrap().len(), 2, "a stored file is not stored again");

    let renamed = vec![("token".to_string(), std::path::PathBuf::from(fixture_path("counter")))];
    let e = load_at_start("p1", &store, &renamed).await.err().expect("a stored package under another module name");
    assert!(e.contains("as module counter"), "{e}");
    // A file under a name its component does not serve is refused, as before #315.
    let wrong = vec![("token".to_string(), std::path::PathBuf::from(fixture_path("iou")))];
    let e = load_at_start("p1", &store, &wrong).await.err().expect("iou does not serve token");
    assert!(e.contains("serves module"), "{e}");
}

/// R10 and Q4: a package imported from a file has no source bundle, so it cannot be vetted until
/// an upload names its source, which fills it in once. Another source after that is refused.
#[tokio::test(flavor = "multi_thread")]
async fn an_imported_package_takes_its_source_from_an_upload() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let uri = server.database("p1").await;
    let pre = ParticipantStore::connect("p1", &uri).await.unwrap();
    pre.bootstrap().await.unwrap();
    let counter_file = vec![("counter".to_string(), std::path::PathBuf::from(fixture_path("counter")))];
    let packages = load_at_start("p1", &pre.inner, &counter_file).await.unwrap();
    let (p1, store) = node(&server, &handle, "p1", packages.clone()).await;
    let package_admin = admin("p1", &handle, &p1, &store, &packages);
    let counter = fixture_package("counter");

    let e = package_admin.update_vetted(vec![(counter, true)], "").await.unwrap_err();
    assert!(matches!(&e, AdminError::Refused(m) if m.contains("source bundle is unknown")), "{e:?}");
    let up = package_admin.upload(bytes("counter"), &fixture_source("counter").0, true, "").await.unwrap();
    assert!(!up.stored);
    assert_eq!(up.package.source, Some(fixture_source("counter")));
    assert!(up.vetting_sequence.is_some());
    assert!(vets(&p1, "p1", counter));
    let e = package_admin.upload(bytes("counter"), &[9; 32], false, "").await.unwrap_err();
    assert!(matches!(&e, AdminError::Invalid(m) if m.contains("is known with source")), "{e:?}");
}

/// R10: a request takes the registry in place when it starts, so one in flight during an upload
/// keeps its own, and the next sees the new package. Two uploads at once both land: neither
/// builds from a registry the other is replacing.
#[tokio::test(flavor = "multi_thread")]
async fn an_upload_replaces_the_registry_for_later_requests_only() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let packages = Packages::from(vec![]);
    let (p1, store) = node(&server, &handle, "p1", packages.clone()).await;
    let package_admin = admin("p1", &handle, &p1, &store, &packages);
    let in_flight = packages.current();
    let (counter_source, token_source) = (fixture_source("counter"), fixture_source("token"));
    let (a, b) = tokio::join!(
        package_admin.upload(bytes("counter"), &counter_source.0, false, ""),
        package_admin.upload(bytes("token"), &token_source.0, false, ""));
    a.unwrap();
    b.unwrap();
    assert!(in_flight.component(&fixture_package("counter")).is_none(), "the earlier registry is unchanged");
    let now = packages.current();
    assert!(now.component(&fixture_package("counter")).is_some() && now.component(&fixture_package("token")).is_some(),
        "both concurrent uploads are loaded");
}

/// The submission service runs on the shared registry: p1 cannot prepare a `counter` create
/// before the upload, and can right after it, with no restart.
#[tokio::test(flavor = "multi_thread")]
async fn the_submission_service_sees_an_uploaded_package() {
    use altcanton_proto::participant::{command::Kind, submission_client::SubmissionClient,
        submission_server::SubmissionServer, Arguments, Command, CreateCommand, SubmitCommandsRequest};
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let packages = Packages::from(vec![]);
    let (p1, store) = node(&server, &handle, "p1", packages.clone()).await;
    let routes = BTreeMap::from([(dom(), SubmitRoute { orderer: handle.clone(), mediator: "mediator".into(),
        signer: signer("p1") })]);
    let (_outcomes, received) = tokio::sync::broadcast::channel(16);
    let svc = SubmissionService::new("p1".into(), routes, store.clone(), packages.clone(), received, p1.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(tonic::transport::Server::builder().add_service(SubmissionServer::new(svc))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    let mut client = SubmissionClient::connect(format!("http://{addr}")).await.unwrap();
    let entry = |key: &str, v: altcanton_model::Value| altcanton_proto::transaction::FieldEntry {
        key: key.into(), value: Some(altcanton_proto::codec::value_to_proto(&v)) };
    let create = || SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: altcanton_participant::dedup::fresh_command_id(), domain: None, act_as: vec!["alice".into()],
        seed: vec![5; 32], user_id: String::new(),
        commands: vec![Command { kind: Some(Kind::Create(CreateCommand {
            code_ref: Some(altcanton_proto::transaction::CodeRef { module: "counter".into(), name: "Counter".into() }),
            arguments: Some(Arguments { fields: vec![entry("owner", altcanton_model::Value::Party("alice".into())),
                entry("count", altcanton_model::Value::Int64(0))] }),
        })) }] };

    client.prepare(create()).await.expect_err("no counter build is loaded or vetted yet");
    admin("p1", &handle, &p1, &store, &packages).upload(bytes("counter"), &fixture_source("counter").0, true, "")
        .await.unwrap();
    client.prepare(create()).await.expect("the uploaded, vetted build serves the next request");
}

/// R10, the apply loop's half: p1 and p2 start with no package, take `disclosure` by upload, and
/// a request whose views both re-interpret commits, with no restart. The apply loop reads the
/// shared registry for each delivered request, so a registry it froze at its start would reject
/// p1's own view under `conformance`.
#[tokio::test(flavor = "multi_thread")]
async fn a_request_on_an_uploaded_package_commits_through_the_apply_loops() {
    use altcanton_proto::participant::{command::Kind, submission_client::SubmissionClient,
        submission_server::SubmissionServer, Arguments, Command, CreateCommand, Outcome, SubmitCommandsRequest};
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn_on(dom(), "mediator", 1024);
    let cfg = altcanton_sync::config::MediatorConfig {
        mediator: "mediator".into(), parties: genesis().into(), confirmation_timeout_ms: 30_000,
        deadline_backstop_ms: 30_000, topology_key: None, domain: dom(),
        signers: altcanton_validation::testing::topology_key().into(), limits: altcanton_sync::MediatorLimits::default(),
    };
    let inbox = handle.subscribe("mediator".into()).await;
    tokio::spawn(altcanton_sync::mediator::run(handle.clone(), cfg, inbox));
    let (p1_packages, p2_packages) = (Packages::from(vec![]), Packages::from(vec![]));
    let (p1, p1_store, received) = node_reporting(&server, &handle, "p1", p1_packages.clone()).await;
    let (p2, p2_store) = node(&server, &handle, "p2", p2_packages.clone()).await;
    for (id, t, store, packages) in [("p1", &p1, &p1_store, &p1_packages), ("p2", &p2, &p2_store, &p2_packages)] {
        admin(id, &handle, t, store, packages).upload(bytes("disclosure"), &fixture_source("disclosure").0, true, "")
            .await.unwrap();
    }
    wait_until("p1 sees p2's vetting", || p1.read()[&dom()].vets("p2", "disclosure", &fixture_package("disclosure"), LATEST))
        .await;

    let routes = BTreeMap::from([(dom(), SubmitRoute { orderer: handle.clone(), mediator: "mediator".into(),
        signer: signer("p1") })]);
    let svc = SubmissionService::new("p1".into(), routes, p1_store.clone(), p1_packages.clone(), received, p1.clone());
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(tonic::transport::Server::builder().add_service(SubmissionServer::new(svc))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    let mut client = SubmissionClient::connect(format!("http://{addr}")).await.unwrap();
    let entry = |key: &str, v: altcanton_model::Value| altcanton_proto::transaction::FieldEntry {
        key: key.into(), value: Some(altcanton_proto::codec::value_to_proto(&v)) };
    let shared = SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: altcanton_participant::dedup::fresh_command_id(), domain: None, act_as: vec!["alice".into()],
        seed: vec![5; 32], user_id: String::new(),
        commands: vec![Command { kind: Some(Kind::Create(CreateCommand {
            code_ref: Some(altcanton_proto::transaction::CodeRef { module: "disclosure".into(), name: "Shared".into() }),
            arguments: Some(Arguments { fields: vec![entry("owner", altcanton_model::Value::Party("alice".into())),
                entry("watcher", altcanton_model::Value::Party("bob".into())), entry("amount", altcanton_model::Value::Int64(3))] }),
        })) }] };
    let r = client.submit_commands(shared).await.unwrap().into_inner();
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
}

/// R10: a store that fails during an upload leaves the running registry as it was, so nothing
/// runs a package a restart might not load. A later upload loads it. The paused server may still
/// commit the timed-out write once it resumes, so the later upload may find the row already there:
/// it then loads the package all the same, under the row's source.
#[tokio::test(flavor = "multi_thread")]
async fn a_store_failure_during_an_upload_loads_nothing() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let packages = Packages::from(vec![]);
    let (p1, store) = node(&server, &handle, "p1", packages.clone()).await;
    let bounded = store.clone().with_timeout(Duration::from_millis(500));
    let package_admin = admin("p1", &handle, &p1, &bounded, &packages);
    {
        let _paused = server.pause();
        let e = package_admin.upload(bytes("counter"), &fixture_source("counter").0, false, "").await.unwrap_err();
        assert!(matches!(&e, AdminError::Unavailable(m) if m.contains("package store")), "{e:?}");
    }
    assert!(packages.current().component(&fixture_package("counter")).is_none(), "nothing was loaded");
    let up = package_admin.upload(bytes("counter"), &fixture_source("counter").0, false, "").await.unwrap();
    assert_eq!(up.package.source, Some(fixture_source("counter")));
    assert!(packages.current().component(&fixture_package("counter")).is_some());
    assert_eq!(altcanton_view::packages::list(&store).await.unwrap().len(), 1);
}

/// R10: a row whose bytes do not hash to its id is a store error at start, never a package.
#[tokio::test(flavor = "multi_thread")]
async fn a_stored_row_whose_bytes_are_not_its_package_stops_the_start() {
    use altcanton_store::script::{bytes as b, Script};
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let packages = Packages::from(vec![]);
    let (p1, store) = node(&server, &handle, "p1", packages.clone()).await;
    admin("p1", &handle, &p1, &store, &packages).upload(bytes("counter"), &fixture_source("counter").0, false, "")
        .await.unwrap();
    load_at_start("p1", &store, &[]).await.expect("an intact row loads");
    let mut s = Script::new();
    let id = s.bind(altcanton_store::script::string(fixture_package("counter").to_hex()));
    let token = s.bind(b(bytes("token")));
    s.stmt(format!("UPDATE type::record('package', {id}) SET component = {token} RETURN NONE"));
    store.run(s).await.unwrap();
    let e = load_at_start("p1", &store, &[]).await.err().expect("a row holding another package's bytes");
    assert!(e.contains("hash to another id"), "{e}");
}

fn remove_request(package: PackageId, force: bool) -> RemovePackageRequest {
    RemovePackageRequest { package_id: package.to_hex(), force }
}

/// Issue #443: without `force`, a package this node vets is refused and stays stored and loaded;
/// once unvetted it goes: its row, its place in the registry, and a restart does not load it.
/// A package that was never taken is refused as unknown, and a removed one is unknown too.
#[tokio::test(flavor = "multi_thread")]
async fn a_vetted_package_is_refused_and_an_unvetted_one_is_removed() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let packages = Packages::from(vec![]);
    let (p1, store) = node(&server, &handle, "p1", packages.clone()).await;
    let package_admin = admin("p1", &handle, &p1, &store, &packages);
    let mut client = serve(package_admin.clone()).await;
    let counter = fixture_package("counter");
    client.upload_package(upload("counter", VettingChange::Unspecified)).await.unwrap();
    client.upload_package(upload("token", VettingChange::DontVetAnyPackages)).await.unwrap();

    let e = client.remove_package(remove_request(counter, false)).await.unwrap_err();
    assert_eq!(e.code(), Code::FailedPrecondition, "{e:?}");
    assert!(e.message().contains("vetted on default"), "{}", e.message());
    assert!(packages.current().component(&counter).is_some(), "a refusal leaves it loaded");
    assert_eq!(altcanton_view::packages::list(&store).await.unwrap().len(), 2, "and stored");

    let unvet = UpdateVettedPackagesRequest { domain: String::new(), changes: vec![VettedPackagesChange {
        operation: Some(vetted_packages_change::Operation::Unvet(vetted_packages_change::Unvet {
            packages: vec![VettedPackagesRef { package_id: counter.to_hex() }] })) }] };
    client.update_vetted_packages(unvet).await.unwrap();
    let before = packages.current();
    let removed = client.remove_package(remove_request(counter, false)).await.unwrap().into_inner();
    assert!(removed.vetted_on.is_empty() && !removed.in_use);
    assert!(packages.current().component(&counter).is_none(), "later requests no longer see it");
    assert!(before.component(&counter).is_some(), "a request that started earlier keeps its own registry");
    assert!(packages.current().component(&fixture_package("token")).is_some(), "the other package stays");
    let listed = client.list_known_packages(ListKnownPackagesRequest {}).await.unwrap().into_inner().package_details;
    assert_eq!(listed.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), vec!["token"]);

    let restarted = load_at_start("p1", &store, &[]).await.unwrap().current();
    assert!(restarted.component(&counter).is_none(), "a restart does not load a removed package");
    assert!(restarted.component(&fixture_package("token")).is_some());

    for package in [counter, fixture_package("disclosure")] {
        let e = client.remove_package(remove_request(package, true)).await.unwrap_err();
        assert_eq!(e.code(), Code::InvalidArgument, "{e:?}");
    }
    let e = client.remove_package(RemovePackageRequest { package_id: "zz".into(), force: false }).await.unwrap_err();
    assert_eq!(e.code(), Code::InvalidArgument, "{e:?}");
    // Uploaded again, it is a new package as before: stored and loaded.
    assert!(package_admin.upload(bytes("counter"), &fixture_source("counter").0, false, "").await.unwrap().stored);
}

/// Issue #443: `force` removes a vetted package, answers what it left behind, and leaves the
/// vetting in the topology, as Canton's `RemovePackage` does.
#[tokio::test(flavor = "multi_thread")]
async fn a_forced_removal_takes_a_vetted_package_and_reports_it() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let packages = Packages::from(vec![]);
    let (p1, store) = node(&server, &handle, "p1", packages.clone()).await;
    let mut client = serve(admin("p1", &handle, &p1, &store, &packages)).await;
    let counter = fixture_package("counter");
    client.upload_package(upload("counter", VettingChange::Unspecified)).await.unwrap();

    let removed = client.remove_package(remove_request(counter, true)).await.unwrap().into_inner();
    assert_eq!(removed.vetted_on, vec!["default".to_string()]);
    assert!(packages.current().component(&counter).is_none());
    assert!(altcanton_view::packages::list(&store).await.unwrap().is_empty());
    assert!(vets(&p1, "p1", counter), "the vetting stays in the topology");
    let restarted = load_at_start("p1", &store, &[]).await.unwrap().current();
    assert!(restarted.component(&counter).is_none());
}

/// Issue #443: a package with a contract active here is refused without `force`, though it is no
/// longer vetted, and once the contract leaves the ACS it goes. A `created` record that is in no
/// `active` record (a contract seen only as a witness, or archived) does not hold a package.
/// Written as the store holds them: a `created` record, and the `active` record of an activation.
#[tokio::test(flavor = "multi_thread")]
async fn a_package_with_an_active_contract_is_refused() {
    use altcanton_store::script::{string, Script};
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let packages = Packages::from(vec![]);
    let (p1, store) = node(&server, &handle, "p1", packages.clone()).await;
    let mut client = serve(admin("p1", &handle, &p1, &store, &packages)).await;
    let counter = fixture_package("counter");
    client.upload_package(upload("counter", VettingChange::DontVetAnyPackages)).await.unwrap();
    let mut s = Script::new();
    let (c, pk) = (s.bind(string("1#0".to_string())), s.bind(string(counter.to_hex())));
    s.stmt(format!("CREATE type::record('created', {c}) SET package = {pk}, template_module = 'counter' RETURN NONE"));
    s.stmt(format!("CREATE type::record('active', [{c}, 'default', 1]) SET contract_id = {c} RETURN NONE"));
    let w = s.bind(string("2#0".to_string()));
    s.stmt(format!("CREATE type::record('created', {w}) SET package = {pk}, template_module = 'counter' RETURN NONE"));
    // An active contract of another package does not hold this one.
    let (o, other) = (s.bind(string("3#0".to_string())), s.bind(string(fixture_package("token").to_hex())));
    s.stmt(format!("CREATE type::record('created', {o}) SET package = {other}, template_module = 'token' RETURN NONE"));
    s.stmt(format!("CREATE type::record('active', [{o}, 'default', 1]) SET contract_id = {o} RETURN NONE"));
    store.run(s).await.unwrap();

    let e = client.remove_package(remove_request(counter, false)).await.unwrap_err();
    assert_eq!(e.code(), Code::FailedPrecondition, "{e:?}");
    assert!(e.message().contains("active here"), "{}", e.message());
    assert!(packages.current().component(&counter).is_some());

    let mut s = Script::new();
    s.stmt("DELETE active WHERE contract_id = '1#0' RETURN NONE");
    store.run(s).await.unwrap();
    let removed = client.remove_package(remove_request(counter, false)).await.unwrap().into_inner();
    assert!(!removed.in_use, "a contract that left the ACS does not hold a package");
    assert!(packages.current().component(&counter).is_none());
}

/// Issue #443: a store that fails during a removal leaves the registry as it was, so the running
/// node never holds fewer packages than a restart would load.
#[tokio::test(flavor = "multi_thread")]
async fn a_store_failure_during_a_removal_removes_nothing() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let packages = Packages::from(vec![]);
    let (p1, store) = node(&server, &handle, "p1", packages.clone()).await;
    let counter = fixture_package("counter");
    admin("p1", &handle, &p1, &store, &packages).upload(bytes("counter"), &fixture_source("counter").0, false, "")
        .await.unwrap();
    let bounded = store.clone().with_timeout(Duration::from_millis(500));
    let package_admin = admin("p1", &handle, &p1, &bounded, &packages);
    {
        let _paused = server.pause();
        let e = package_admin.remove(counter, false).await.unwrap_err();
        assert!(matches!(&e, AdminError::Unavailable(m) if m.contains("package store")), "{e:?}");
    }
    assert!(packages.current().component(&counter).is_some(), "the registry still holds it");
}

/// Issue #443: removing one module's package leaves the other modules' packages loaded, and
/// forgets the removed one's module.
#[tokio::test(flavor = "multi_thread")]
async fn removing_a_package_leaves_other_modules_loaded() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let packages = Packages::from(vec![]);
    let (p1, store) = node(&server, &handle, "p1", packages.clone()).await;
    let package_admin = admin("p1", &handle, &p1, &store, &packages);
    for m in ["counter", "token", "iou"] {
        package_admin.upload(bytes(m), &fixture_source(m).0, false, "").await.unwrap();
    }
    package_admin.remove(fixture_package("token"), false).await.unwrap();
    let r = packages.current();
    assert!(r.component(&fixture_package("token")).is_none());
    assert!(r.package_of("token").is_none());
    assert!(r.component(&fixture_package("counter")).is_some() && r.component(&fixture_package("iou")).is_some());
    assert!(r.package_of("counter").is_some() && r.package_of("iou").is_some());
}

/// Issue #443, the order: when the row cannot be deleted, the registry is not swapped. An event
/// that throws on delete makes the write fail while every read before it succeeds, which a paused
/// server cannot do.
#[tokio::test(flavor = "multi_thread")]
async fn a_row_that_cannot_be_deleted_keeps_the_package_loaded() {
    use altcanton_store::script::Script;
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let packages = Packages::from(vec![]);
    let (p1, store) = node(&server, &handle, "p1", packages.clone()).await;
    let package_admin = admin("p1", &handle, &p1, &store, &packages);
    let counter = fixture_package("counter");
    package_admin.upload(bytes("counter"), &fixture_source("counter").0, false, "").await.unwrap();
    let mut s = Script::new();
    s.stmt("DEFINE EVENT refuse_delete ON package WHEN $event = 'DELETE' THEN { THROW 'no deletes' }");
    store.run(s).await.unwrap();
    let e = package_admin.remove(counter, false).await.unwrap_err();
    assert!(matches!(&e, AdminError::Unavailable(m) if m.contains("package store")), "{e:?}");
    assert!(packages.current().component(&counter).is_some(), "a failed delete leaves the registry as it was");
    assert_eq!(altcanton_view::packages::list(&store).await.unwrap().len(), 1);
}

/// Issue #443: a package removed since is not vetted: a vetting asked for after the removal is
/// refused, as one for a package never taken is.
#[tokio::test(flavor = "multi_thread")]
async fn a_removed_package_cannot_be_vetted() {
    let server = TestServer::start().await;
    let handle = SequencerHandle::spawn(64);
    let packages = Packages::from(vec![]);
    let (p1, store) = node(&server, &handle, "p1", packages.clone()).await;
    let package_admin = admin("p1", &handle, &p1, &store, &packages);
    let counter = fixture_package("counter");
    package_admin.upload(bytes("counter"), &fixture_source("counter").0, false, "").await.unwrap();
    // The state a racing call sees: its read of the row came first, the removal ran, then it vets.
    let stale = altcanton_view::packages::get(&store, &counter).await.unwrap().unwrap();
    package_admin.remove(counter, false).await.unwrap();
    assert_eq!(altcanton_view::packages::get(&store, &counter).await.unwrap(), None);
    assert!(stale.source.is_some());
    let e = package_admin.update_vetted(vec![(counter, true)], "").await.unwrap_err();
    assert!(matches!(e, AdminError::Invalid(_)), "{e:?}");
    assert!(!vets(&p1, "p1", counter));
}
