//! Issue #317 stage A2 end to end: one participant on one in-process synchronizer, serving the
//! submission, read, user management and pruning services behind the auth layer, and its party
//! and package management on a second address behind a layer of its own, as the binary serves
//! them (#415),
//! under an `unsafe-hmac256` verifier whose tokens each test mints. alice and bob are both hosted
//! on `p1`. Needs the `surreal` program and the WASM fixtures; run with `-- --test-threads=1`.

use altcanton_auth::jwt::{now_secs, participant_audience, Verifier};
use altcanton_auth::layer::{AuthLayer, Bearer};
use altcanton_chain::Delivery;
use altcanton_model::{DomainId, Topology};
use altcanton_participant::admin::PartyAdmin;
use altcanton_participant::auth::Guard;
use altcanton_participant::packages::PackageAdmin;
use altcanton_participant::pruning::PruningApi;
use altcanton_participant::client;
use altcanton_participant::ledger_api::LedgerApi;
use altcanton_participant::ledger_client::{acs_delta_for, wildcard_for};
use altcanton_participant::run::{self, Route};
use altcanton_participant::submission::{SubmissionService, SubmitRoute};
use altcanton_participant::topology::Topologies;
use altcanton_participant::users::UserManagement;
use altcanton_proto::ledger::{self as pb, state_service_client::StateServiceClient,
    state_service_server::StateServiceServer, update_service_client::UpdateServiceClient,
    update_service_server::UpdateServiceServer};
use altcanton_proto::participant::submission_client::SubmissionClient;
use altcanton_proto::participant::submission_server::SubmissionServer;
use altcanton_proto::participant::{command::Kind, Arguments, Command, CreateCommand, ExecuteRequest, Outcome,
    SubmitCommandsRequest};
use altcanton_proto::user_management::{self as um, right::Kind as R,
    user_management_service_client::UserManagementServiceClient,
    user_management_service_server::UserManagementServiceServer};
use altcanton_proto::admin::{self as adm, package_management_service_client::PackageManagementServiceClient,
    package_management_service_server::PackageManagementServiceServer,
    party_management_service_client::PartyManagementServiceClient,
    party_management_service_server::PartyManagementServiceServer};
use altcanton_proto::pruning::{self as pr, pruning_service_client::PruningServiceClient,
    pruning_service_server::PruningServiceServer};
use altcanton_proto::SequencerServer;
use altcanton_store::testing::TestServer;
use altcanton_sync::config::MediatorConfig;
use altcanton_sync::{SequencerHandle, SequencerService};
use altcanton_view::ParticipantStore;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tokio_stream::StreamExt;
use tonic::transport::{Channel, Server};
use tonic::Code;

const COUNTER_WASM: &str = "../altcanton-execution/tests/fixtures/counter.wasm";
const NODE: &str = "p1";
const SECRET: &[u8] = b"a test secret for #317";
const ADMIN: &str = "participant_admin";

fn named(d: &str) -> DomainId { DomainId::new(d).unwrap() }

async fn start_domain(map: &Topology) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let handle = SequencerHandle::spawn_on(named("a"), "med-a", 1024);
    let cfg = MediatorConfig {
        mediator: "med-a".to_string(),
        parties: map.clone().into(),
        confirmation_timeout_ms: 30_000,
        deadline_backstop_ms: 30_000,
        topology_key: None,
        domain: named("a"),
        signers: altcanton_validation::testing::topology_key().into(),
        limits: altcanton_sync::MediatorLimits::default(),
    };
    let inbox = handle.subscribe("med-a".to_string()).await;
    tokio::spawn(altcanton_sync::mediator::run(handle.clone(), cfg, inbox));
    tokio::spawn(Server::builder().add_service(SequencerServer::new(SequencerService::new(handle)))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    format!("http://{addr}")
}

/// The participant's clients, none carrying a token: each call takes its own.
struct Node {
    _server: TestServer,
    store: ParticipantStore,
    submit: SubmissionClient<Channel>,
    state: StateServiceClient<Channel>,
    updates: UpdateServiceClient<Channel>,
    users: UserManagementServiceClient<Channel>,
    pruning: PruningServiceClient<Channel>,
    /// On the second address, as `--admin-listen` serves it.
    parties: PartyManagementServiceClient<Channel>,
    /// On the second address too.
    packages: PackageManagementServiceClient<Channel>,
}

/// `p1` behind the auth layer, its guard re-checking streams every `recheck`. Creates
/// `participant_admin`, as the binary does at startup.
async fn start(recheck: Duration) -> Node {
    let server = TestServer::start().await;
    let map = altcanton_execution::testing::vet_fixtures(altcanton_validation::testing::keyed(
        Topology::parse("alice=p1,bob=p1").unwrap()));
    let domain = start_domain(&map).await;
    let uri = server.database(NODE).await;
    let store = ParticipantStore::connect(NODE, &uri).await.unwrap();
    store.bootstrap().await.unwrap();
    assert!(altcanton_view::users::ensure_admin(&store.inner, ADMIN).await.unwrap());
    let reader = || ParticipantStore { inner: store.inner.clone(), node: store.node.clone() };
    let (api_store, svc_store, kept) = (reader(), reader(), reader());

    let mut c = client::connect(domain).await.unwrap();
    let stream = run::subscribe(&mut c, NODE).await.unwrap().map(|i| i.map(Delivery::from));
    let routes = BTreeMap::from([(named("a"), Route { mediator: "med-a".into(), orderer: c.clone(),
        topology_key: altcanton_validation::testing::topology_public(),
        signer: altcanton_validation::testing::signer(NODE) })]);
    let admin_routes = BTreeMap::from([(named("a"), (c.clone(), altcanton_validation::testing::signer(NODE)))]);
    let submit_routes = BTreeMap::from([(named("a"), SubmitRoute { orderer: c, mediator: "med-a".into(),
        signer: altcanton_validation::testing::signer(NODE) })]);
    let topologies = Topologies::from_genesis(vec![(named("a"), map)]);
    let components = vec![("counter".to_string(), COUNTER_WASM.into())];
    let (outcomes, _) = tokio::sync::broadcast::channel(run::QUEUE);

    let verifier = Arc::new(Verifier::hmac_for_tests(SECRET, &participant_audience(NODE)));
    let guard = Arc::new(Guard::users(store.inner.clone(), 0).with_intervals(recheck, recheck));
    let api = Arc::new(LedgerApi::new(api_store, outcomes.subscribe()).with_guard(guard.clone()));
    let svc = SubmissionService::new(NODE.to_string(), submit_routes, svc_store.inner.clone(),
        components.clone(), outcomes.subscribe(), topologies.clone()).with_guard(guard.clone());
    let pruning = PruningApi::new(reader(), topologies.clone()).with_guard(guard.clone());
    let parties = PartyAdmin::new(NODE.to_string(), admin_routes, topologies.clone()).with_guard(guard.clone());
    let loaded = altcanton_participant::packages::load_at_start(NODE, &store.inner, &components).await.unwrap();
    let package_admin = PackageAdmin::new(parties.clone(), store.inner.clone(), loaded);
    let users = UserManagement::new(store.inner.clone(), guard);
    tokio::spawn(run::apply_stream(vec![(named("a"), stream)], store, NODE.to_string(), routes, components,
        outcomes, altcanton_chain::reader::DEFAULT_FETCH_TIMEOUT, topologies));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    let admin_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let admin_addr = format!("http://{}", admin_listener.local_addr().unwrap());
    tokio::spawn(Server::builder().layer(AuthLayer::new(Some(verifier.clone())))
        .add_service(PartyManagementServiceServer::new(parties))
        .add_service(PackageManagementServiceServer::new(package_admin))
        .serve_with_incoming(TcpListenerStream::new(admin_listener)));
    tokio::spawn(Server::builder().layer(AuthLayer::new(Some(verifier)))
        .add_service(PruningServiceServer::new(pruning))
        .add_service(UserManagementServiceServer::new(users))
        .add_service(SubmissionServer::new(svc))
        .add_service(StateServiceServer::from_arc(api.clone()))
        .add_service(UpdateServiceServer::from_arc(api))
        .serve_with_incoming(TcpListenerStream::new(listener)));
    let channel = Channel::from_shared(addr).unwrap().connect().await.unwrap();
    Node { _server: server, store: kept, submit: SubmissionClient::new(channel.clone()),
        state: StateServiceClient::new(channel.clone()), updates: UpdateServiceClient::new(channel.clone()),
        users: UserManagementServiceClient::new(channel.clone()), pruning: PruningServiceClient::new(channel),
        parties: PartyManagementServiceClient::connect(admin_addr.clone()).await.unwrap(),
        packages: PackageManagementServiceClient::connect(admin_addr).await.unwrap() }
}

/// A token for `user`, an hour long.
fn token(user: &str) -> Bearer {
    Bearer::new(&Verifier::hmac_token_for_tests(SECRET, user, &participant_audience(NODE), Some(now_secs() + 3600)))
        .unwrap()
}

fn with<T>(user: &str, message: T) -> tonic::Request<T> { Bearer::request(Some(&token(user)), message) }

fn right(kind: R) -> um::Right { um::Right { kind: Some(kind) } }
fn act_as(p: &str) -> um::Right { right(R::CanActAs(um::right::CanActAs { party: p.into() })) }
fn read_as(p: &str) -> um::Right { right(R::CanReadAs(um::right::CanReadAs { party: p.into() })) }
fn execute_as(p: &str) -> um::Right { right(R::CanExecuteAs(um::right::CanExecuteAs { party: p.into() })) }
fn admin() -> um::Right { right(R::ParticipantAdmin(um::right::ParticipantAdmin {})) }

/// Create `id` with `rights`, as the administrator.
async fn user(n: &mut Node, id: &str, rights: Vec<um::Right>) {
    n.users.create_user(with(ADMIN, um::CreateUserRequest {
        user: Some(um::User { id: id.into(), primary_party: String::new(), is_deactivated: false }), rights,
    })).await.unwrap();
}

fn counter(owner: &str) -> Command {
    let fields = [("owner", altcanton_model::Value::Party(owner.into())), ("count", altcanton_model::Value::Int64(0))];
    Command { kind: Some(Kind::Create(CreateCommand {
        code_ref: Some(altcanton_proto::transaction::CodeRef { module: "counter".into(), name: "Counter".into() }),
        arguments: Some(Arguments { fields: fields.into_iter().map(|(k, v)| altcanton_proto::transaction::FieldEntry {
            key: k.into(), value: Some(altcanton_proto::codec::value_to_proto(&v)) }).collect() }),
    })) }
}

fn request(party: &str, user_id: &str, seed: u8) -> SubmitCommandsRequest {
    SubmitCommandsRequest { disclosed_contracts: vec![], command_id: altcanton_participant::dedup::fresh_command_id(), domain: None,
        act_as: vec![party.into()], seed: vec![seed; 32], commands: vec![counter(party)], user_id: user_id.into() }
}

async fn submit(n: &mut Node, user: &str, party: &str, user_id: &str, seed: u8) -> Result<Outcome, tonic::Status> {
    let r = n.submit.submit_commands(with(user, request(party, user_id, seed))).await?.into_inner();
    Ok(Outcome::try_from(r.outcome).unwrap())
}

fn code(r: Result<impl std::fmt::Debug, tonic::Status>) -> Code {
    r.expect_err("the call must be refused").code()
}

/// A call with no token, a token that is not one, a token for another participant, an
/// expired token and a token for no user on this node are all refused before any right is
/// read, on a submission and on a read. The control: the admin's token reads the ledger end.
#[tokio::test(flavor = "multi_thread")]
async fn a_call_without_a_valid_token_is_unauthenticated() {
    let mut n = start(Duration::from_secs(5)).await;
    let aud = participant_audience(NODE);
    let tokens = [
        None,
        Some(Bearer::new("not.a.token").unwrap()),
        Some(Bearer::new(&Verifier::hmac_token_for_tests(b"another secret", ADMIN, &aud, None)).unwrap()),
        Some(Bearer::new(&Verifier::hmac_token_for_tests(SECRET, ADMIN, &participant_audience("p2"), None)).unwrap()),
        Some(Bearer::new(&Verifier::hmac_token_for_tests(SECRET, ADMIN, &aud, Some(now_secs() - 1))).unwrap()),
        Some(Bearer::new(&Verifier::hmac_token_for_tests(SECRET, "nobody", &aud, None)).unwrap()),
    ];
    for (i, t) in tokens.iter().enumerate() {
        let r = n.state.get_ledger_end(Bearer::request(t.as_ref(), pb::GetLedgerEndRequest {})).await;
        assert_eq!(code(r), Code::Unauthenticated, "token {i}, ledger end");
        let r = n.submit.submit_commands(Bearer::request(t.as_ref(), request("alice", "", 1))).await;
        assert_eq!(code(r), Code::Unauthenticated, "token {i}, submission");
    }
    n.state.get_ledger_end(with(ADMIN, pb::GetLedgerEndRequest {})).await.expect("the admin reads the ledger end");
}

/// Acceptance: bob's user, holding `CanActAs(bob)`, cannot submit as alice nor read alice's
/// contracts, and can do both for bob.
#[tokio::test(flavor = "multi_thread")]
async fn bobs_user_cannot_act_or_read_as_alice() {
    let mut n = start(Duration::from_secs(5)).await;
    user(&mut n, "bob-user", vec![act_as("bob")]).await;
    let refused = submit(&mut n, "bob-user", "alice", "", 1).await.unwrap_err();
    assert_eq!(refused.code(), Code::PermissionDenied, "{refused}");
    assert!(refused.message().contains("alice"), "{refused}");
    assert_eq!(submit(&mut n, "bob-user", "bob", "", 2).await.unwrap(), Outcome::Applied);

    let end = n.state.get_ledger_end(with("bob-user", pb::GetLedgerEndRequest {})).await.unwrap().into_inner().offset;
    let acs = |p: &str| pb::GetActiveContractsRequest { active_at_offset: end, event_format: Some(wildcard_for([p])),
        include_incomplete_reassignments: false };
    let r = n.state.get_active_contracts(with("bob-user", acs("alice"))).await;
    assert_eq!(code(r.map(|_| ())), Code::PermissionDenied);
    let mut s = n.state.get_active_contracts(with("bob-user", acs("bob"))).await.unwrap().into_inner();
    let mut seen = 0;
    while let Some(m) = s.next().await {
        m.unwrap();
        seen += 1;
    }
    assert_eq!(seen, 1, "bob's one counter");
}

/// D7: a request naming another user is refused, as Canton's MatchUserId does; naming the
/// caller's own user, or none, runs.
#[tokio::test(flavor = "multi_thread")]
async fn a_user_id_naming_another_user_is_refused() {
    let mut n = start(Duration::from_secs(5)).await;
    user(&mut n, "bob-user", vec![act_as("bob")]).await;
    user(&mut n, "alice-user", vec![act_as("alice")]).await;
    assert_eq!(code(submit(&mut n, "bob-user", "bob", "alice-user", 1).await), Code::PermissionDenied);
    assert_eq!(submit(&mut n, "bob-user", "bob", "bob-user", 2).await.unwrap(), Outcome::Applied);
}

/// A deactivated user's token is refused, and so is a deleted user's, as Canton's
/// UserBasedClaimResolver refuses them: UNAUTHENTICATED. Reactivated, the token works again.
#[tokio::test(flavor = "multi_thread")]
async fn a_deactivated_or_deleted_users_token_is_refused() {
    let mut n = start(Duration::from_secs(5)).await;
    user(&mut n, "bob-user", vec![act_as("bob")]).await;
    let set = |off: bool| with(ADMIN, um::UpdateUserRequest {
        user: Some(um::User { id: "bob-user".into(), primary_party: String::new(), is_deactivated: off }),
        update_mask: Some(um::FieldMask { paths: vec!["is_deactivated".into()] }) });
    n.users.update_user(set(true)).await.unwrap();
    assert_eq!(code(submit(&mut n, "bob-user", "bob", "", 1).await), Code::Unauthenticated);
    n.users.update_user(set(false)).await.unwrap();
    assert_eq!(submit(&mut n, "bob-user", "bob", "", 2).await.unwrap(), Outcome::Applied);
    n.users.delete_user(with(ADMIN, um::DeleteUserRequest { user_id: "bob-user".into() })).await.unwrap();
    assert_eq!(code(submit(&mut n, "bob-user", "bob", "", 3).await), Code::Unauthenticated);
}

/// D9: a running `GetUpdates` ends once its user loses the right it reads under, here within
/// 2 s at a 200 ms re-check, with PERMISSION_DENIED; and a stream whose token expires ends
/// with UNAUTHENTICATED.
#[tokio::test(flavor = "multi_thread")]
async fn a_running_stream_ends_when_its_right_is_revoked_or_its_token_expires() {
    let mut n = start(Duration::from_millis(200)).await;
    user(&mut n, "bob-user", vec![act_as("bob")]).await;
    let live = || pb::GetUpdatesRequest { begin_exclusive: 0, end_inclusive: None, update_format: Some(
        pb::UpdateFormat { include_transactions: Some(acs_delta_for(["bob"])), include_reassignments: None }) };
    let mut s = n.updates.get_updates(with("bob-user", live())).await.unwrap().into_inner();
    assert_eq!(submit(&mut n, "bob-user", "bob", "", 1).await.unwrap(), Outcome::Applied);
    let first = tokio::time::timeout(Duration::from_secs(10), s.next()).await.unwrap().unwrap();
    assert!(first.is_ok(), "the stream delivers while the right holds: {first:?}");

    n.users.revoke_user_rights(with(ADMIN, um::RevokeUserRightsRequest { user_id: "bob-user".into(),
        rights: vec![act_as("bob")] })).await.unwrap();
    let revoked = Instant::now();
    let end = tokio::time::timeout(Duration::from_secs(2), s.next()).await
        .expect("the stream ends within 2 s of the revocation").expect("with an error, not a clean end");
    assert_eq!(end.unwrap_err().code(), Code::PermissionDenied, "after {:?}", revoked.elapsed());

    // Expiry: a token with 2 s left, on a stream bob may read.
    n.users.grant_user_rights(with(ADMIN, um::GrantUserRightsRequest { user_id: "bob-user".into(),
        rights: vec![read_as("bob")] })).await.unwrap();
    let short = Bearer::new(&Verifier::hmac_token_for_tests(SECRET, "bob-user", &participant_audience(NODE),
        Some(now_secs() + 2))).unwrap();
    let mut s = n.updates.get_updates(Bearer::request(Some(&short), live())).await.unwrap().into_inner();
    let end = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match s.next().await {
                Some(Ok(_)) => continue,
                other => return other,
            }
        }
    }).await.expect("the stream ends once the token expires").expect("with an error");
    assert_eq!(end.unwrap_err().code(), Code::Unauthenticated);
}

/// Canton's three self-protection guards: the requesting user cannot deactivate itself,
/// delete itself, or revoke its own admin right. Each is INVALID_ARGUMENT, and the admin is
/// unchanged after.
#[tokio::test(flavor = "multi_thread")]
async fn an_admin_cannot_lock_itself_out() {
    let mut n = start(Duration::from_secs(5)).await;
    let r = n.users.update_user(with(ADMIN, um::UpdateUserRequest {
        user: Some(um::User { id: ADMIN.into(), primary_party: String::new(), is_deactivated: true }),
        update_mask: Some(um::FieldMask { paths: vec!["is_deactivated".into()] }) })).await;
    assert_eq!(code(r), Code::InvalidArgument);
    let r = n.users.delete_user(with(ADMIN, um::DeleteUserRequest { user_id: ADMIN.into() })).await;
    assert_eq!(code(r), Code::InvalidArgument);
    let r = n.users.revoke_user_rights(with(ADMIN, um::RevokeUserRightsRequest { user_id: ADMIN.into(),
        rights: vec![admin()] })).await;
    assert_eq!(code(r), Code::InvalidArgument);
    let rights = n.users.list_user_rights(with(ADMIN, um::ListUserRightsRequest { user_id: ADMIN.into() }))
        .await.unwrap().into_inner().rights;
    assert_eq!(rights, vec![admin()]);
    // The control: another admin may do all three to it.
    user(&mut n, "second-admin", vec![admin()]).await;
    n.users.revoke_user_rights(with("second-admin", um::RevokeUserRightsRequest { user_id: ADMIN.into(),
        rights: vec![admin()] })).await.unwrap();
}

/// D6: only an administrator manages users; a user reads its own record and rights, and no
/// one else's.
#[tokio::test(flavor = "multi_thread")]
async fn only_an_admin_manages_users_and_a_user_reads_only_itself() {
    let mut n = start(Duration::from_secs(5)).await;
    user(&mut n, "bob-user", vec![act_as("bob")]).await;
    let r = n.users.create_user(with("bob-user", um::CreateUserRequest {
        user: Some(um::User { id: "eve".into(), primary_party: String::new(), is_deactivated: false }),
        rights: vec![admin()] })).await;
    assert_eq!(code(r), Code::PermissionDenied);
    let r = n.users.grant_user_rights(with("bob-user", um::GrantUserRightsRequest { user_id: "bob-user".into(),
        rights: vec![act_as("alice")] })).await;
    assert_eq!(code(r), Code::PermissionDenied);
    let me = n.users.get_user(with("bob-user", um::GetUserRequest { user_id: String::new() }))
        .await.unwrap().into_inner().user.unwrap();
    assert_eq!(me.id, "bob-user");
    let mine = n.users.list_user_rights(with("bob-user", um::ListUserRightsRequest { user_id: "bob-user".into() }))
        .await.unwrap().into_inner().rights;
    assert_eq!(mine, vec![act_as("bob")]);
    let r = n.users.get_user(with("bob-user", um::GetUserRequest { user_id: ADMIN.into() })).await;
    assert_eq!(code(r), Code::PermissionDenied);
    let r = n.users.list_users(with("bob-user", um::ListUsersRequest { page_token: String::new(), page_size: 0 })).await;
    assert_eq!(code(r), Code::PermissionDenied);
}

/// D6 and Q7: `Execute` for a local submitter needs `CanActAs`, not `CanExecuteAs` alone; a
/// user other than the one that prepared is refused; and neither refusal discards the
/// prepared request, which its own user executes once it holds the right.
#[tokio::test(flavor = "multi_thread")]
async fn execute_needs_the_preparing_user_and_act_as_for_a_local_party() {
    let mut n = start(Duration::from_secs(5)).await;
    user(&mut n, "preparer", vec![read_as("alice"), execute_as("alice")]).await;
    user(&mut n, "other", vec![act_as("alice")]).await;
    let prepared = n.submit.prepare(with("preparer", request("alice", "", 1))).await.unwrap().into_inner();
    let execute = || ExecuteRequest { root_hash: prepared.root_hash.clone(), domain: prepared.domain.clone(),
        party_signatures: vec![], user_id: String::new() };

    let r = n.submit.execute(with("preparer", execute())).await;
    let e = r.unwrap_err();
    assert_eq!(e.code(), Code::PermissionDenied, "{e}");
    assert!(e.message().contains("CanActAs(alice)"), "{e}");
    let r = n.submit.execute(with("other", execute())).await;
    let e = r.unwrap_err();
    assert_eq!(e.code(), Code::PermissionDenied, "{e}");
    assert!(e.message().contains("prepared by another user"), "{e}");

    n.users.grant_user_rights(with(ADMIN, um::GrantUserRightsRequest { user_id: "preparer".into(),
        rights: vec![act_as("alice")] })).await.unwrap();
    let r = n.submit.execute(with("preparer", execute())).await.expect("the request is still prepared").into_inner();
    assert_eq!(Outcome::try_from(r.outcome).unwrap(), Outcome::Applied, "{}", r.reason);
}

/// D6's single reads and the any-party filter: `GetUpdateByOffset` and `GetUpdateById` need
/// `CanReadAs` for every party the format names, and `filters_for_any_party` needs
/// `CanReadAsAnyParty`, which `CanActAs` of one party does not give.
#[tokio::test(flavor = "multi_thread")]
async fn single_reads_and_the_any_party_filter_need_their_rights() {
    let mut n = start(Duration::from_secs(5)).await;
    user(&mut n, "bob-user", vec![act_as("bob")]).await;
    user(&mut n, "auditor", vec![right(R::CanReadAsAnyParty(um::right::CanReadAsAnyParty {}))]).await;
    assert_eq!(submit(&mut n, "bob-user", "bob", "", 1).await.unwrap(), Outcome::Applied);
    let end = n.state.get_ledger_end(with("bob-user", pb::GetLedgerEndRequest {})).await.unwrap().into_inner().offset;
    let of = |p: &str| Some(pb::UpdateFormat { include_transactions: Some(acs_delta_for([p])), include_reassignments: None });
    let at = |p: &str| pb::GetUpdateByOffsetRequest { offset: end, update_format: of(p) };
    let u = n.updates.get_update_by_offset(with("bob-user", at("bob"))).await.unwrap().into_inner();
    let Some(pb::get_update_response::Update::Transaction(tx)) = u.update else { panic!("bob's transaction") };
    assert_eq!(code(n.updates.get_update_by_offset(with("bob-user", at("alice"))).await), Code::PermissionDenied);
    let by_id = |p: &str| pb::GetUpdateByIdRequest { update_id: tx.update_id.clone(), update_format: of(p) };
    n.updates.get_update_by_id(with("bob-user", by_id("bob"))).await.unwrap();
    assert_eq!(code(n.updates.get_update_by_id(with("bob-user", by_id("alice"))).await), Code::PermissionDenied);

    let any = pb::GetActiveContractsRequest { active_at_offset: end, include_incomplete_reassignments: false,
        event_format: Some(pb::EventFormat { filters_by_party: Default::default(),
            filters_for_any_party: Some(pb::Filters::default()), verbose: false }) };
    assert_eq!(code(n.state.get_active_contracts(with("bob-user", any.clone())).await.map(|_| ())),
        Code::PermissionDenied);
    let mut s = n.state.get_active_contracts(with("auditor", any)).await.unwrap().into_inner();
    while let Some(m) = s.next().await { m.unwrap(); }
}

/// The rights cache's expiry, alone: a revocation written straight to the store, as another
/// process sharing it would, reaches the node within the cache's expiry, with no `forget`.
/// Here a running stream ends within 2 s at a 200 ms expiry and re-check.
#[tokio::test(flavor = "multi_thread")]
async fn a_revocation_written_elsewhere_takes_effect_within_the_cache_expiry() {
    let mut n = start(Duration::from_millis(200)).await;
    user(&mut n, "bob-user", vec![act_as("bob")]).await;
    let mut s = n.updates.get_updates(with("bob-user", pb::GetUpdatesRequest { begin_exclusive: 0,
        end_inclusive: None, update_format: Some(pb::UpdateFormat {
            include_transactions: Some(acs_delta_for(["bob"])), include_reassignments: None }) }))
        .await.unwrap().into_inner();
    // Warm the cache with a call, so the next read must come from its expiry.
    assert_eq!(submit(&mut n, "bob-user", "bob", "", 1).await.unwrap(), Outcome::Applied);
    altcanton_view::users::revoke(&n.store.inner, "bob-user", &[("can_act_as".into(), "bob".into())]).await.unwrap();
    let end = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            match s.next().await {
                Some(Ok(_)) => continue,
                other => return other,
            }
        }
    }).await.expect("the stream ends within 2 s").expect("with an error");
    assert_eq!(end.unwrap_err().code(), Code::PermissionDenied);
}

/// Issue #415: every party management call needs `ParticipantAdmin`. A call without a token is
/// `UNAUTHENTICATED`; a user holding every party right but not `ParticipantAdmin` is
/// `PERMISSION_DENIED`, naming the right, the external-party calls of #315 P4 included; the
/// administrator allocates, lists, reads and names the participant.
#[tokio::test(flavor = "multi_thread")]
async fn only_an_admin_manages_parties() {
    let mut n = start(Duration::from_secs(5)).await;
    user(&mut n, "operator", vec![act_as("alice"), right(R::CanReadAsAnyParty(um::right::CanReadAsAnyParty {})),
        right(R::CanExecuteAsAnyParty(um::right::CanExecuteAsAnyParty {}))]).await;
    let allocate = || adm::AllocatePartyRequest { party_id_hint: "carol".into(), domain: String::new() };
    let get = || adm::GetPartiesRequest { parties: vec!["alice".into()] };
    let list = || adm::ListKnownPartiesRequest { page_token: String::new(), page_size: 0, filter_party: String::new() };
    let id = || adm::GetParticipantIdRequest {};
    // The external-party calls (#315 P4) are refused before their request is read, so an empty
    // one is enough.
    let generate = || adm::GenerateExternalPartyTopologyRequest { domain: String::new(), party_hint: "dave".into(), public_key: None };
    let external = || adm::AllocateExternalPartyRequest { domain: String::new(), onboarding_transactions: vec![] };
    for (who, want) in [(None, Code::Unauthenticated), (Some("operator"), Code::PermissionDenied)] {
        let req = |m| Bearer::request(who.map(token).as_ref(), m);
        let p = &mut n.parties;
        let r = [
            ("allocate", p.allocate_party(req(allocate())).await.map(|_| ())),
            ("get", p.get_parties(Bearer::request(who.map(token).as_ref(), get())).await.map(|_| ())),
            ("list", p.list_known_parties(Bearer::request(who.map(token).as_ref(), list())).await.map(|_| ())),
            ("id", p.get_participant_id(Bearer::request(who.map(token).as_ref(), id())).await.map(|_| ())),
            ("generate", p.generate_external_party_topology(Bearer::request(who.map(token).as_ref(), generate())).await.map(|_| ())),
            ("allocate external", p.allocate_external_party(Bearer::request(who.map(token).as_ref(), external())).await.map(|_| ())),
        ];
        for (call, r) in r {
            let e = r.expect_err(call);
            assert_eq!(e.code(), want, "{who:?} {call}: {e}");
            if want == Code::PermissionDenied { assert!(e.message().contains("ParticipantAdmin"), "{call}: {e}"); }
        }
    }
    // Nothing was allocated by the refused calls.
    let known = n.parties.list_known_parties(with(ADMIN, list())).await.unwrap().into_inner().party_details;
    assert!(known.iter().all(|d| !d.party.starts_with("carol::")), "{known:?}");

    let carol = n.parties.allocate_party(with(ADMIN, allocate())).await.expect("the admin allocates")
        .into_inner().party_details.unwrap().party;
    assert!(carol.starts_with("carol::"), "{carol}");
    let known = n.parties.list_known_parties(with(ADMIN, list())).await.unwrap().into_inner().party_details;
    assert!(known.iter().any(|d| d.party == carol), "{known:?}");
    n.parties.get_parties(with(ADMIN, get())).await.expect("the admin reads parties");
    let me = n.parties.get_participant_id(with(ADMIN, id())).await.unwrap().into_inner().participant_id;
    assert_eq!(me, NODE);
}

/// Issue #415: every pruning call needs `ParticipantAdmin`, the gate and the no-wait list as
/// well as `Prune`. A refused `SetNoWaitCommitmentsFrom` writes nothing.
#[tokio::test(flavor = "multi_thread")]
async fn only_an_admin_prunes_or_changes_the_no_wait_list() {
    let mut n = start(Duration::from_secs(5)).await;
    user(&mut n, "operator", vec![act_as("alice"), right(R::CanReadAsAnyParty(um::right::CanReadAsAnyParty {})),
        right(R::CanExecuteAsAnyParty(um::right::CanExecuteAsAnyParty {}))]).await;
    let peers = || (vec!["a".to_string()], vec!["p2".to_string()]);
    let set = || { let (d, p) = peers(); pr::SetNoWaitCommitmentsFromRequest { synchronizer_ids: d, counter_participant_ids: p } };
    let reset = || { let (d, p) = peers(); pr::ResetNoWaitCommitmentsFromRequest { synchronizer_ids: d, counter_participant_ids: p } };
    let get = || pr::GetNoWaitCommitmentsFromRequest { synchronizer_ids: vec![], participant_uids: vec![] };
    let safe = || pr::GetSafePruningOffsetRequest { before_or_at: i64::MAX, ledger_end: 1,
        counter_participants_commitments_state: None };
    let prune = || pr::PruneRequest { prune_up_to: 1, counter_participants_commitments_state: None };
    for (who, want) in [(None, Code::Unauthenticated), (Some("operator"), Code::PermissionDenied)] {
        let t = who.map(token);
        let p = &mut n.pruning;
        let r = [
            ("prune", p.prune(Bearer::request(t.as_ref(), prune())).await.map(|_| ())),
            ("safe offset", p.get_safe_pruning_offset(Bearer::request(t.as_ref(), safe())).await.map(|_| ())),
            ("set", p.set_no_wait_commitments_from(Bearer::request(t.as_ref(), set())).await.map(|_| ())),
            ("reset", p.reset_no_wait_commitments_from(Bearer::request(t.as_ref(), reset())).await.map(|_| ())),
            ("get", p.get_no_wait_commitments_from(Bearer::request(t.as_ref(), get())).await.map(|_| ())),
        ];
        for (call, r) in r {
            let e = r.expect_err(call);
            assert_eq!(e.code(), want, "{who:?} {call}: {e}");
            if want == Code::PermissionDenied { assert!(e.message().contains("ParticipantAdmin"), "{call}: {e}"); }
        }
    }
    let ignored = n.pruning.get_no_wait_commitments_from(with(ADMIN, get())).await.unwrap().into_inner().ignored_participants;
    assert!(ignored.is_empty(), "a refused call wrote {ignored:?}");

    n.pruning.set_no_wait_commitments_from(with(ADMIN, set())).await.expect("the admin sets");
    let ignored = n.pruning.get_no_wait_commitments_from(with(ADMIN, get())).await.unwrap().into_inner().ignored_participants;
    assert_eq!(ignored.len(), 1, "{ignored:?}");
    n.pruning.reset_no_wait_commitments_from(with(ADMIN, reset())).await.expect("the admin resets");
    n.pruning.get_safe_pruning_offset(with(ADMIN, safe())).await.expect("the admin reads the safe offset");
    // The admin passes the right check; what answers is the gate (or P1's UNIMPLEMENTED), never
    // a refusal of the caller.
    let r = n.pruning.prune(with(ADMIN, prune())).await;
    if let Err(e) = r {
        assert!(!matches!(e.code(), Code::PermissionDenied | Code::Unauthenticated), "{e}");
    }
}

/// Issue #415, for #315 P3's package service on the same address: every call needs
/// `ParticipantAdmin`. A refused upload stores nothing, because the check runs before the
/// request is read; the administrator lists the loaded packages.
#[tokio::test(flavor = "multi_thread")]
async fn only_an_admin_manages_packages() {
    let mut n = start(Duration::from_secs(5)).await;
    user(&mut n, "operator", vec![act_as("alice"), right(R::CanReadAsAnyParty(um::right::CanReadAsAnyParty {})),
        right(R::CanExecuteAsAnyParty(um::right::CanExecuteAsAnyParty {}))]).await;
    let component = std::fs::read(altcanton_execution::testing::fixture_path("token")).unwrap();
    let upload = || adm::UploadPackageRequest { component: component.clone(), source: vec![7; 32],
        domain: String::new(), vetting_change: 0 };
    let validate = || adm::ValidatePackageRequest { component: component.clone(), domain: String::new() };
    let list = || adm::ListKnownPackagesRequest {};
    let vet = || adm::UpdateVettedPackagesRequest { domain: String::new(), changes: vec![] };
    for (who, want) in [(None, Code::Unauthenticated), (Some("operator"), Code::PermissionDenied)] {
        let t = who.map(token);
        let p = &mut n.packages;
        let r = [
            ("upload", p.upload_package(Bearer::request(t.as_ref(), upload())).await.map(|_| ())),
            ("validate", p.validate_package(Bearer::request(t.as_ref(), validate())).await.map(|_| ())),
            ("list", p.list_known_packages(Bearer::request(t.as_ref(), list())).await.map(|_| ())),
            ("vet", p.update_vetted_packages(Bearer::request(t.as_ref(), vet())).await.map(|_| ())),
        ];
        for (call, r) in r {
            let e = r.expect_err(call);
            assert_eq!(e.code(), want, "{who:?} {call}: {e}");
            if want == Code::PermissionDenied { assert!(e.message().contains("ParticipantAdmin"), "{call}: {e}"); }
        }
    }
    // Nothing the refused upload carried was stored: only the counter, loaded at start, is known.
    let known = n.packages.list_known_packages(with(ADMIN, list())).await.expect("the admin lists")
        .into_inner().package_details;
    assert_eq!(known.len(), 1, "{known:?}");
    n.packages.validate_package(with(ADMIN, validate())).await.expect("the admin validates");
}
