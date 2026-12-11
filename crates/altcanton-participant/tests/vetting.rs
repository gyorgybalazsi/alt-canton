//! Code identity C4(b) and C5 at the submitter: a create runs the build the submitting node
//! vetted, and a request whose package an informee's host never vetted is refused before it
//! is ordered, as Canton's submitter refuses with `PackageNotVettedByRecipients`.
//!
//! Every case goes through `Prepare`, which runs the whole of §8's preparation and orders
//! nothing. Needs the `surreal` program, for the store the submission service reads. Run with
//! `-- --test-threads=1`, as the rest of this crate.

use altcanton_execution::testing::{fixture_package, fixture_path, fixture_source};
use altcanton_model::{DomainId, Topology};
use altcanton_participant::submission::{SubmissionService, SubmitRoute};
use altcanton_participant::topology::Topologies;
use altcanton_proto::participant::submission_client::SubmissionClient;
use altcanton_proto::participant::submission_server::SubmissionServer;
use altcanton_proto::participant::{command::Kind, Arguments, Command, CreateCommand, SubmitCommandsRequest};
use altcanton_proto::transaction as tx;
use altcanton_store::testing::TestServer;
use altcanton_sync::SequencerHandle;
use altcanton_validation::testing::{keyed, signer};
use altcanton_view::ParticipantStore;
use std::collections::BTreeMap;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::{Channel, Server};
use tonic::Code;

fn dom() -> DomainId { DomainId::default_domain() }

/// alice on p1, bob on p2, each vetting the modules named. p1 loads the given builds.
async fn p1(server: &TestServer, components: &[(&str, &str)], p1_vets: &[(&str, &str)], p2_vets: &[(&str, &str)])
    -> SubmissionClient<Channel>
{
    p1_on(server, &[dom()], components, p1_vets, p2_vets).await
}

/// [`p1`], ordering on each of `domains`, with the same topology on each.
async fn p1_on(server: &TestServer, domains: &[DomainId], components: &[(&str, &str)], p1_vets: &[(&str, &str)],
    p2_vets: &[(&str, &str)]) -> SubmissionClient<Channel>
{
    let mut t = keyed(Topology::parse("alice=p1,bob=p2").unwrap());
    for (node, vets) in [("p1", p1_vets), ("p2", p2_vets)] {
        for (module, build) in vets { t = t.with_vetting(node, module, fixture_package(build), altcanton_execution::testing::fixture_version(build), fixture_source(build)); }
    }
    serve(server, domains, components, t).await
}

/// p1's submission service over `t` on each of `domains`, loading the given builds.
async fn serve(server: &TestServer, domains: &[DomainId], components: &[(&str, &str)], t: Topology)
    -> SubmissionClient<Channel>
{
    serve_each(server, &domains.iter().map(|d| (d.clone(), t.clone())).collect::<Vec<_>>(), components).await
}

/// p1's submission service on each domain, each over its own topology, loading the given builds.
async fn serve_each(server: &TestServer, topologies: &[(DomainId, Topology)], components: &[(&str, &str)])
    -> SubmissionClient<Channel>
{
    let domains: Vec<DomainId> = topologies.iter().map(|(d, _)| d.clone()).collect();
    let store = ParticipantStore::connect("p1", &server.database("p1").await).await.unwrap();
    store.bootstrap().await.unwrap();
    let routes = domains.iter().map(|d| (d.clone(), SubmitRoute { orderer: SequencerHandle::spawn(16),
        mediator: "mediator".into(), signer: signer("p1") })).collect::<BTreeMap<_, _>>();
    let components: Vec<(String, std::path::PathBuf)> = components.iter().map(|(m, b)| (m.to_string(), fixture_path(b).into())).collect();
    let (_outcomes, received) = tokio::sync::broadcast::channel(16);
    let svc = SubmissionService::new("p1".into(), routes, store.inner.clone(), components, received,
        Topologies::from_genesis(topologies.iter().cloned()));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(Server::builder().add_service(SubmissionServer::new(svc))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    SubmissionClient::connect(format!("http://{addr}")).await.unwrap()
}

fn entry(key: &str, v: altcanton_model::Value) -> tx::FieldEntry {
    tx::FieldEntry { key: key.into(), value: Some(altcanton_proto::codec::value_to_proto(&v)) }
}

fn create(module: &str, name: &str, fields: Vec<tx::FieldEntry>) -> SubmitCommandsRequest {
    SubmitCommandsRequest { disclosed_contracts: vec![],
        command_id: altcanton_participant::dedup::fresh_command_id(),
        domain: None,
        act_as: vec!["alice".into()],
        seed: vec![5; 32],
        commands: vec![Command { kind: Some(Kind::Create(CreateCommand {
            code_ref: Some(tx::CodeRef { module: module.into(), name: name.into() }),
            arguments: Some(Arguments { fields }),
        })) }],
        user_id: String::new(),
    }
}

/// alice's `Shared` contract, which bob watches: an informee on p2.
fn shared_watched_by_bob() -> SubmitCommandsRequest {
    create("disclosure", "Shared", vec![entry("owner", altcanton_model::Value::Party("alice".into())),
        entry("watcher", altcanton_model::Value::Party("bob".into())), entry("amount", altcanton_model::Value::Int64(3))])
}

fn counter() -> SubmitCommandsRequest {
    create("counter", "Counter", vec![entry("owner", altcanton_model::Value::Party("alice".into())),
        entry("count", altcanton_model::Value::Int64(0))])
}

/// C5 before ordering: bob's host p2 has not vetted `disclosure`, so p1 refuses to prepare a
/// request bob is an informee of, naming p2. With p2's vetting the same request prepares.
#[tokio::test]
async fn a_request_an_informees_host_never_vetted_is_refused_before_ordering() {
    let server = TestServer::start().await;
    let disclosure = [("disclosure", "disclosure")];
    let mut client = p1(&server, &disclosure, &disclosure, &[("counter", "counter")]).await;
    let refused = client.prepare(shared_watched_by_bob()).await.unwrap_err();
    assert_eq!(refused.code(), Code::FailedPrecondition, "{refused:?}");
    assert!(refused.message().contains("not every recipient will run this code")
        && refused.message().contains("participant p2"), "{}", refused.message());
    let mut client = p1(&server, &disclosure, &disclosure, &disclosure).await;
    client.prepare(shared_watched_by_bob()).await.expect("every informee's host vets disclosure");
}

/// C4(b) at the submitter: a module p1 vets no build of cannot be created, although its
/// component is loaded, and a module p1 vets is created under the build it vetted.
#[tokio::test]
async fn a_create_runs_the_build_its_submitter_vetted() {
    let server = TestServer::start().await;
    let mut client = p1(&server, &[("counter", "counter")], &[], &[]).await;
    let refused = client.prepare(counter()).await.unwrap_err();
    assert_eq!(refused.code(), Code::FailedPrecondition, "{refused:?}");
    assert!(refused.message().contains("vets no build"), "{}", refused.message());

    // Two builds loaded; the vetting picks the unchecked one, and the prepared view says so.
    let builds = [("counter", "counter"), ("counter", "counter_unchecked")];
    for vetted in ["counter_unchecked", "counter"] {
        let mut client = p1(&server, &builds, &[("counter", vetted)], &[]).await;
        let prepared = client.prepare(counter()).await.unwrap().into_inner();
        let view = altcanton_proto::confirmation::decode_full_view(&prepared.views[0]).unwrap();
        let altcanton_validation::CoreKind::Create(c) = &view.core[0].kind else { panic!("expected a create") };
        assert_eq!(c.package, fixture_package(vetted), "the create runs the vetted build, {vetted}");
    }
}

/// Several domains and none named: each domain's vettings are tried, so a module with two
/// builds loaded is never judged under the configured components, where it has no build.
/// A create with no inputs goes to the best admissible domain (the router's G4: priorities
/// tied, the lower id), and prepares under the build that domain's vettings pick; named
/// another domain, under that one's.
#[tokio::test]
async fn an_unnamed_request_on_several_domains_resolves_through_a_domains_vettings() {
    let server = TestServer::start().await;
    let builds = [("counter", "counter"), ("counter", "counter_unchecked")];
    let domains = [DomainId::new("domain-a").unwrap(), DomainId::new("domain-b").unwrap()];
    let mut client = p1_on(&server, &domains, &builds, &[("counter", "counter_unchecked")], &[]).await;
    let prepared = client.prepare(counter()).await.unwrap().into_inner();
    assert_eq!(prepared.domain, "domain-a");
    let view = altcanton_proto::confirmation::decode_full_view(&prepared.views[0]).unwrap();
    let altcanton_validation::CoreKind::Create(c) = &view.core[0].kind else { panic!("expected a create") };
    assert_eq!(c.package, fixture_package("counter_unchecked"));
    let mut named = counter();
    named.domain = Some("domain-b".into());
    let prepared = client.prepare(named).await.unwrap().into_inner();
    let view = altcanton_proto::confirmation::decode_full_view(&prepared.views[0]).unwrap();
    let altcanton_validation::CoreKind::Create(c) = &view.core[0].kind else { panic!("expected a create") };
    assert_eq!(c.package, fixture_package("counter_unchecked"));
}

/// **#315 R16 at the submitter.** Another member, p2, vets the counter package at a version it
/// is not. p1 vets it as it is, and its create still prepares: p1 runs each package at its own
/// vetting's version, so p2's wrong claim binds only p2.
#[tokio::test]
async fn another_members_wrong_version_does_not_reach_this_submitter() {
    let server = TestServer::start().await;
    let package = fixture_package("counter");
    let t = keyed(Topology::parse("alice=p1,bob=p2").unwrap())
        .with_vetting("p1", "counter", package, altcanton_execution::testing::fixture_version("counter"),
            fixture_source("counter"))
        .with_vetting("p2", "counter", package, altcanton_model::schema::Version::parse("9.0.0").unwrap(),
            fixture_source("counter"));
    let mut client = serve(&server, &[dom()], &[("counter", "counter")], t).await;
    client.prepare(counter()).await.expect("p1 runs counter at its own vetting's version");
}

/// **Issue #393.** p1 vets the counter package at its own version, 1.0.0, on domain-a, and at
/// 9.0.0, which it is not, on domain-b. A request on domain-a runs the package at domain-a's
/// version, as domain-a's recipients will check it, and prepares, unnamed too; one named to
/// domain-b is refused there. Before the fix, the versions of every domain were merged, the
/// last domain in order (domain-b) won, and the domain-a request was refused as well.
#[tokio::test]
async fn a_package_runs_at_the_version_vetted_on_the_domain_it_orders_on() {
    let server = TestServer::start().await;
    let package = fixture_package("counter");
    let at = |version: &str| keyed(Topology::parse("alice=p1,bob=p2").unwrap())
        .with_vetting("p1", "counter", package, altcanton_model::schema::Version::parse(version).unwrap(),
            fixture_source("counter"));
    let (a, b) = (DomainId::new("domain-a").unwrap(), DomainId::new("domain-b").unwrap());
    let mut client = serve_each(&server, &[(a, at("1.0.0")), (b, at("9.0.0"))], &[("counter", "counter")]).await;
    let mut on_a = counter();
    on_a.domain = Some("domain-a".into());
    let prepared = client.prepare(on_a).await.expect("domain-a vets counter at its own version").into_inner();
    assert_eq!(prepared.domain, "domain-a");
    let prepared = client.prepare(counter()).await.expect("unnamed, domain-a's vettings serve").into_inner();
    assert_eq!(prepared.domain, "domain-a");
    let mut on_b = counter();
    on_b.domain = Some("domain-b".into());
    let refused = client.prepare(on_b).await.expect_err("domain-b vets counter at a version it is not");
    assert_eq!(refused.code(), Code::FailedPrecondition, "{refused:?}");
    assert!(refused.message().contains("9.0.0"), "{refused:?}");
}

/// **Issue #393, the other way round.** The misstated version is on domain-a, the first in
/// order. A request named to domain-a is refused at the submitter, where before the fix
/// domain-b's correct version won and let it through to be rejected by domain-a's recipients;
/// one named to domain-b prepares there.
#[tokio::test]
async fn a_version_misstated_on_one_domain_leaves_the_other_usable() {
    let server = TestServer::start().await;
    let package = fixture_package("counter");
    let at = |version: &str| keyed(Topology::parse("alice=p1,bob=p2").unwrap())
        .with_vetting("p1", "counter", package, altcanton_model::schema::Version::parse(version).unwrap(),
            fixture_source("counter"));
    let (a, b) = (DomainId::new("domain-a").unwrap(), DomainId::new("domain-b").unwrap());
    let mut client = serve_each(&server, &[(a, at("9.0.0")), (b, at("1.0.0"))], &[("counter", "counter")]).await;
    let mut on_a = counter();
    on_a.domain = Some("domain-a".into());
    let refused = client.prepare(on_a).await.expect_err("domain-a vets counter at a version it is not");
    assert_eq!(refused.code(), Code::FailedPrecondition, "{refused:?}");
    assert!(refused.message().contains("9.0.0"), "{refused:?}");
    let mut on_b = counter();
    on_b.domain = Some("domain-b".into());
    let prepared = client.prepare(on_b).await.expect("domain-b vets counter at its own version").into_inner();
    assert_eq!(prepared.domain, "domain-b");
}

/// **Issue #405.** domain-a, first in order, states a version the counter is not (9.0.0), and
/// domain-b states it right. An unnamed request used to be refused: domain-a's pass failed the
/// version check, and domain-b's pass routed to domain-a (priorities tied, lower id). The router
/// now drops domain-a, so the request prepares on domain-b.
#[tokio::test]
async fn an_unnamed_request_skips_a_domain_whose_vetting_misstates_the_version() {
    let server = TestServer::start().await;
    let package = fixture_package("counter");
    let at = |version: &str| keyed(Topology::parse("alice=p1,bob=p2").unwrap())
        .with_vetting("p1", "counter", package, altcanton_model::schema::Version::parse(version).unwrap(),
            fixture_source("counter"));
    let (a, b) = (DomainId::new("domain-a").unwrap(), DomainId::new("domain-b").unwrap());
    let mut client = serve_each(&server, &[(a, at("9.0.0")), (b, at("1.0.0"))], &[("counter", "counter")]).await;
    let prepared = client.prepare(counter()).await.expect("domain-b states the version right").into_inner();
    assert_eq!(prepared.domain, "domain-b");
}
